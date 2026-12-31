#!/usr/bin/env python3
"""Check protocol traces and a separately modelled seeded client."""
import pathlib
import re
import subprocess
import sys
import tempfile
from collections import defaultdict
from dataclasses import dataclass, replace

# Each test starts with an empty broker. Plain commands expect OK.
CASES = {
    "routing": """
; wildcard and text matching
MATCH orders.# orders => MATCH 1
MATCH #.a.#.b.# a.x.b.c => MATCH 1
MATCH a.*.b a.b => MATCH 0
MATCH a..b a.b => ERR syntax
FILTER c priority >= 5 AND NOT ( body GLOB bad* OR key != x )
FILTER c priority = 5 => ERR exists
FILTER s topic SUFFIX .one OR body HAS next AND size = 8
FILTER f body PREFIX ab AND body GLOB a?*c
FILTER e priority PREFIX 2 => ERR filter
FILTERS => FILTERS c,f,s
TEST f p x x 4 abbc => MATCH 1
TEST f p x x 5 abcde => MATCH 0
TEST s p a.one y 1 new => MATCH 1
TEST s p a.two y 1 nextnext => MATCH 1
QUEUE b 8 2 0
QUEUE a 8 2 0
BIND b orders.* c
BIND b *.one s
BIND b news.# ALL
BIND a # ALL
BIND b *.one s => ERR exists
WHY b p orders.one x 6 badjob => WHY F,Y,P
WHY b p orders.one x 6 task => WHY Y,Y,P
ROUTE p orders.two y 6 task => ROUTE a
ROUTE p orders.one x 6 task => ROUTE a,b
PUB p 1 orders.one x 6 0 0 0 task => PUB 1 2 0
UNFILTER c => ERR busy
UNBIND b orders.* c
UNFILTER c
BINDINGS b => BINDINGS *.one:s,news.#:ALL
AUDIT
""",
    "leases": """
QUEUE q 4 2 2
BIND q # ALL
PUB p 1 a low 1 0 0 0 first => PUB 1 1 0
PUB p 2 a high 9 0 0 0 second => PUB 2 1 0
PUB p 3 a later 9 1 2 0 third => PUB 3 1 0
PAUSE q
FETCH q me 1 1 => DATA -
RESUME q
FETCH q me 3 1 => DATA 1:2:1:a:high:second,2:1:1:a:low:first
ACK q you 1 => ERR owner
EXTEND q me 2 4
LEASES me => LEASES 1:q:2:1,2:q:1:5
TICK 1 => TIME 1 0 1
ACK q me 1 => ERR receipt
FETCH q you 1 1 => DATA 3:3:1:a:later:third
INSPECT q 3 => ITEM 3 a later 9 third leased 1 you 3 2 2
TICK 1 => TIME 2 1 0
ACKTO q me 3 => ACKED 1
INFO q => INFO q running 4 2 2 0 1 0 0
TICK 1 => TIME 3 0 0
FETCH q you 2 3 => DATA 4:2:2:a:high:second
DISCONNECT you => RELEASED 1
INSPECT q 2 => ITEM 2 a high 9 second dead 2 - 0 0 0
RETRY q 2 0
RETRY q 2 0 => ERR state
FETCH q you 1 4 => DATA 5:2:1:a:high:second
NACK q you 5
TICK 2 => TIME 5 0 0
FETCH q me 1 5 => DATA 6:2:2:a:high:second
REJECT q me 6
PURGE q dead => PURGED 1
STATS => STATS 5 3 3 6 1 1 2 0 0
AUDIT
""",
    "policies": """
RULE joe DENY #
RULE joe ALLOW west.#
RULES joe => RULES DENY:#,ALLOW:west.#
QUOTA joe 1 1
PUB joe 1 east y 2 0 0 0 hi => ERR denied
PUB joe 2 west y 2 0 0 1 hi => PUB 1 0 0
PUB joe 1 east y 2 0 0 0 hi => DUP 2 1
PUB joe 3 west y 2 0 0 1 ho => ERR limited
BALANCE joe => BALANCE 0
TICK 4 => TIME 4 0 0
BALANCE joe => BALANCE 1
CLEAR joe
PUB joe 3 east y 2 0 1 1 ho => PUB 2 0 0
PRODUCER joe => PRODUCER 3 2
UNLIMIT joe
BALANCE joe => BALANCE -
PUB joe 4 west y 7 1 0 1 oh => PUB 3 0 0
RETAINED # => RETAINED east:2,west:3
QUEUE replay 1 1 0
BIND replay # ALL
REPLAY replay => REPLAY 1 0 1
REPLAY replay => REPLAY 0 1 1
TICK 1 => TIME 5 1 0
REPLAY replay => REPLAY 1 0 0
FORGET # => FORGOT 1
STATS => STATS 5 3 2 0 0 1 0 2 0
AUDIT
""",
    "transfer": """
QUEUE a 2 3 1
QUEUE b 1 3 1
BIND a * ALL
PUB p 1 one x 1 0 0 0 ace => PUB 1 1 0
PUB p 2 two x 2 3 0 0 egg => PUB 2 1 0
PUB p 3 three x 3 1 0 0 tag => PUB 3 0 1
CONFIG a 1 4 0 => ERR full
REMOVE a => ERR busy
PRIORITY a 2 8
COPY a b 2
COPY a b 1 => ERR full
INSPECT b 2 => ITEM 2 two x 8 egg ready 0 - 0 0 0
CANCEL b 2
MOVE a b 1
FETCH b tom 1 1 => DATA 1:1:1:one:x:ace
CANCEL b 1 => ERR busy
PURGE b any => PURGED 0
ACK b tom 1
REMOVE b
CONFIG a 1 4 0
INFO a => INFO a running 1 4 0 0 1 0 0
STATS => STATS 0 3 4 1 1 0 0 1 0
QUEUES => QUEUES a
AUDIT
""",
    "reports": """
QUEUE jobs 10 3 1
BIND jobs # ALL
FILTER old age >= 2 AND id <= 2
PUB p 1 a k 2 0 0 0 abc => PUB 1 1 0
TICK 2 => TIME 2 0 0
PUB p 2 a z 4 0 0 0 xx => PUB 2 1 0
TICK 2 => TIME 4 0 0
PUB p 3 b k 4 1 0 0 defg => PUB 3 1 0
FETCH jobs bob 1 2 => DATA 1:2:1:a:z:xx
GROUP jobs ALL key => GROUP k:2:7:6,z:1:2:4
GROUP jobs old worker => GROUP -:1:3:2,bob:1:2:4
SCAN jobs any ALL priority 2 => ROWS 2:leased:4:1,3:waiting:4:0
SCAN jobs any old age 10 => ROWS 1:ready:2:0,2:leased:4:1
REPORT jobs ALL => REPORT 3 9 0 4 2 4 1
REPORT jobs old => REPORT 2 5 2 4 4 4 1
PURGE jobs any => PURGED 2
SCAN jobs ready ALL id 100 => ROWS -
AUDIT
""",
    "history": """
QUEUE a 2 1 1
BIND a # ALL
PUB p 1 x k 3 0 0 1 data => PUB 1 1 0
SNAP first
BEGIN
FETCH a c 1 2 => DATA 1:1:1:x:k:data
SNAP second => ERR transaction
BEGIN => ERR transaction
TICK 2 => TIME 2 0 1
ABORT
STATS => STATS 0 1 1 0 0 0 0 0 1
BEGIN
FETCH a c 1 2 => DATA 1:1:1:x:k:data
ACK a c 1
COMMIT
SNAP second
RESTORE first
PUB p 1 z k 3 0 0 0 data => DUP 1 1
SNAPS => SNAPS first,second
INFO a => INFO a running 2 1 1 1 0 0 0
RESTORE second
UNSNAP second
SNAPS => SNAPS first
ABORT => ERR transaction
INFO a => INFO a running 2 1 1 0 0 0 0
STATS => STATS 0 1 1 1 1 0 0 0 1
AUDIT
""",
    "forks": """
SNAP empty
QUEUE q 8 2 1
BIND q # ALL
PUB east 1 x a 2 0 10 1 one => PUB 1 1 0
SNAP fork
SNAP other
TICK 2 => TIME 2 0 0
FETCH q alice 1 6 => DATA 1:1:1:x:a:one
SNAP leased
RESTORE fork
UNSNAP fork
PUB east 3 y b 3 0 0 1 two => PUB 2 1 0
SNAP added
RESTORE leased
UNSNAP other
BEGIN
ACK q alice 1
PUB west 2 w b 4 0 0 0 three => PUB 2 1 0
AUDIT
ABORT
LEASES alice => LEASES 1:q:1:8
UNSNAP leased
SNAPS => SNAPS added,empty
ACK q alice 1
SNAP settled
RESTORE added
PRODUCER east => PRODUCER 3 2
RETAINED # => RETAINED x:1,y:2
FETCH q me 2 2 => DATA 1:2:1:y:b:two,2:1:1:x:a:one
SNAP both
RESTORE settled
UNSNAP settled
UNSNAP added
AUDIT
STATS => STATS 2 1 1 1 1 0 0 0 1
RESTORE both
UNSNAP both
BEGIN
ACKTO q me 2 => ACKED 2
COMMIT
SNAP final
RESTORE empty
QUEUES => QUEUES -
UNSNAP empty
RESTORE final
STATS => STATS 0 2 2 2 2 0 0 0 2
AUDIT
""",
    "errors": """
UNKNOWN => ERR syntax
QUEUE q 0 1 0 => ERR syntax
QUEUE q 1 1 0
QUEUE q 1 1 0 => ERR exists
QUEUE u 2 33 0 => ERR syntax
FILTER e id < -1 => ERR filter
FILTER a ( age = 2 => ERR filter
FILTER b seq = 1 AND => ERR filter
BIND q a..b ALL => ERR syntax
BIND q # unknown => ERR missing
PUB p 0 a x 1 0 0 0 hi => ERR syntax
PUB p 1 a x 10 0 0 0 hi => ERR syntax
FETCH q a 0 3 => ERR syntax
INFO absent => ERR missing
RESTORE missing => ERR missing
STATS => STATS 0 0 0 0 0 0 0 0 0
AUDIT
""",
}


@dataclass
class Msg:
    ident: int
    topic: str
    key: str
    priority: int
    due: int
    expires: int
    body: str
    birth: int
    attempts: int = 0
    deadline: int = 0
    dead: bool = False


def benchmark(n):
    # Only the workload, independently of the command parser or filter evaluator.
    now = accepted = copies = delivered = acked = expired = buried = 0
    requests = checksum = 0
    retained = {}
    queues = {q: {} for q in ("work", "alerts", "archive")}
    credit = 6

    def reply(line):
        nonlocal checksum, requests
        requests += 1
        for byte in (line + "\n").encode():
            checksum = (checksum * 131 + byte) % 1000000007

    def fail(q, m):
        nonlocal buried
        m.dead = m.attempts >= (3 if q == "work" else 2)
        buried += m.dead
        m.deadline = 0
        m.due = now + m.attempts * {"work": 1, "alerts": 2, "archive": 0}[q]

    def advance(t):
        nonlocal now, expired, retained, credit
        now += t
        credit = min(6, credit + 2 * t)
        retained = {k: m for k, m in retained.items() if m.expires > now}
        lost = timeout = 0
        for q, records in queues.items():
            for k, msg in list(records.items()):
                if msg.expires <= now:
                    lost += 1
                    del records[k]
                elif 0 < msg.deadline <= now:
                    fail(q, msg)
                    timeout += 1
        expired += lost
        reply(f"TIME {now} {lost} {timeout}")

    for _ in range(10):
        reply("OK")
    r = 97
    for i in range(n):
        r = r * 48271 % 2147483647
        if i % 4 == 0:
            advance(1)
        region = r // 2 % 6
        producer = "west" if r % 2 else "east"
        if producer == "west" and region == 0:
            result = duplicate = "ERR denied"
        elif producer == "east" and credit == 0:
            result = duplicate = "ERR limited"
        else:
            credit -= producer == "east"
            accepted += 1
            topic = f"orders.r{region}.s{r // 12 % 4}"
            body = ("red" if r % 7 == 0 else "blue") + str(r % 10000)
            msg = Msg(accepted, topic, f"k{r // 48 % 8}", r // 384 % 10,
                      now + r // 3840 % 4, now + 8 + r // 15360 % 20, body, now)
            if i % 5 == 0:
                retained[topic] = msg
            targets = ["work"]
            if msg.priority >= 6 or body.startswith("red"):
                targets.append("alerts")
            if msg.key != "k0":
                targets.append("archive")
            for q in targets:
                queues[q][accepted] = replace(msg)
            copies += len(targets)
            result = f"PUB {accepted} {len(targets)} 0"
            duplicate = f"DUP {i + 1} {accepted}"
        reply(result)
        if i % 19 == 0:
            reply(duplicate)
        for q, period, count, lease in [("work", 2, 2, 3), ("alerts", 3, 2, 4), ("archive", 4, 3, 2)]:
            if i % period:
                continue
            ordered = sorted((m for m in queues[q].values()
                              if not m.dead and not m.deadline and m.due <= now),
                             key=lambda m: (-m.priority, m.ident))[:count]
            rows = []
            for m in ordered:
                delivered += 1
                m.attempts += 1
                m.deadline = now + lease
                rows.append(f"{delivered}:{m.ident}:{m.attempts}:{m.topic}:{m.key}:{m.body}")
            reply("DATA " + (",".join(rows) or "-"))
            for t, m in enumerate(ordered, delivered - len(ordered) + 1):
                if t % 11 == 0:
                    continue
                if t % 7 == 0:
                    fail(q, m)
                else:
                    del queues[q][m.ident]
                    acked += 1
                reply("OK")
        if i % 31 == 0:
            count = 0
            for m in retained.values():
                if m.ident not in queues["work"]:
                    queues["work"][m.ident] = replace(m)
                    copies += 1
                    count += 1
            reply(f"REPLAY {count} {len(retained)-count} 0")
        if i % 47 == 0:
            rows = list(queues["alerts"].values())
            if rows:
                ages = sorted(now - m.birth for m in rows)
                k = len(ages)
                size = sum(len(m.body) for m in rows)
                tries = sum(m.attempts for m in rows)
                reply(f"REPORT {k} {size} {ages[0]} {ages[-1]} {ages[k//2]} {ages[k*99//100]} {tries}")
            else:
                reply("REPORT 0 0 0 0 0 0 0")
        if i % 59 == 0:
            groups = defaultdict(list)
            for m in queues["archive"].values():
                groups[m.key].append(m)
            fields = [f"{k}:{len(v)}:{sum(len(m.body) for m in v)}:{sum(m.priority for m in v)}"
                      for k, v in sorted(groups.items())]
            reply("GROUP " + (",".join(fields) or "-"))
        # Fixed tests never encounter the full-queue branch, covered in transfer.
        for q, records in queues.items():
            assert len(records) <= (64 if q == "alerts" else 96)
    advance(3)
    remaining = [m for m in queues["work"].values() if m.deadline]
    for m in remaining:
        fail("work", m)
    reply(f"RELEASED {len(remaining)}")
    for q, settings in [("work", "96 3 1"), ("alerts", "64 2 2"), ("archive", "96 2 0")]:
        rows = list(queues[q].values())
        dead = sum(m.dead for m in rows)
        leased = sum(m.deadline > 0 for m in rows)
        waiting = sum(m.due > now and not m.dead and not m.deadline for m in rows)
        ready = len(rows) - dead - leased - waiting
        reply(f"INFO {q} running {settings} {ready} {waiting} {leased} {dead}")
    reply("OK")
    reply(f"STATS {now} {accepted} {copies} {delivered} {acked} {expired} {buried} 0 {len(retained)}")
    return (f"message_broker events={n} requests={requests} accepted={accepted} "
            f"deliveries={delivered} acked={acked} checksum={checksum}")


def test(binary):
    for name, trace in CASES.items():
        lines = []
        expected = []
        for raw in trace.strip().splitlines():
            command, _, answer = raw.partition(" => ")
            lines.append(command)
            if command.strip() and not command.lstrip().startswith(";"):
                expected.append(answer or "OK")
        with tempfile.TemporaryDirectory() as tmp:
            path = pathlib.Path(tmp, "commands.txt")
            path.write_text("\n".join(lines) + "\n", encoding="utf-8")
            run = subprocess.run([binary, "script", path], capture_output=True, text=True, timeout=120)
        if run.returncode or run.stdout.splitlines() != expected:
            print(f"{binary}: {name} failed", run.stderr)
            actual = run.stdout.splitlines()
            for index in range(max(len(actual), len(expected))):
                if actual[index:index+1] != expected[index:index+1]:
                    print(f"reply {index+1}: {actual[index:index+1]} vs {expected[index:index+1]}")
            raise SystemExit(1)
    for n in (1, 17, 128, 513):
        run = subprocess.run([binary, str(n)], capture_output=True, text=True, timeout=180)
        want = benchmark(n) + "\n"
        if run.returncode or run.stdout != want:
            raise SystemExit(f"{binary} {n} got {run.stdout!r}, expected {want!r}\n{run.stderr}")
        found = re.fullmatch(r"latency_us p50=(\d+) p99=(\d+) max=(\d+)\n", run.stderr)
        if not found or list(map(int, found.groups())) != sorted(map(int, found.groups())):
            raise SystemExit(f"{binary} bad latency report: {run.stderr!r}")
    print(f"{binary}: {len(CASES)} command scripts and four seeded runs passed")


if __name__ == "__main__":
    if len(sys.argv) < 2:
        raise SystemExit("usage: run_tests.py <binary> ...")
    for executable in sys.argv[1:]:
        test(executable)
