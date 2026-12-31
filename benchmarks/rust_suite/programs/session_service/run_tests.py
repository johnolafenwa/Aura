"""Check the desk over HTTP, inspect persisted events, restart and replay."""

from pathlib import Path
import re
import subprocess
import sys
import tempfile


def workload(n):
    """Independent arithmetic model of the fixed benchmark, without a store."""
    entries = 0
    byte_count = 0
    code_sum = 0
    digest = 0
    count = 0
    expected_events = []

    def send(query, answer, status=200):
        nonlocal byte_count, code_sum, digest, count
        if status == 200 and query.startswith("POST "):
            expected_events.append(f"{query}\t{status} {answer}\n")
        count += 1
        code_sum += status
        byte_count += len(answer)
        for b in f"{status} {answer}\n".encode():
            digest = (131 * digest + b) % 1000000007

    money = [0] * 4
    points = [0] * 4
    for user in range(1, 4):
        send(f"POST /login - user={user}", f"sid={user} until=7")
    send("POST /promo/add 1 code=bulk&percent=20&days=5&uses=1000000", "promo=1")
    reviews = paid = refunds = 0
    for i in range(1, n+1):
        seed = 73 * pow(48271, i, 2147483647) % 2147483647
        u, a, q, d, p = 2 + seed % 2, 10 + seed % 91, 1 + seed % 3, 1 + seed % 7, i % 2
        cost = q * a * d
        rent = cost - cost // 5 if p else cost
        bond = 40 * q
        total = rent + bond
        extra = a * q
        refund = bond - 20
        earned = (rent + extra) // 10
        paid += total + extra
        refunds += refund
        entries += 4
        money[u] += 5000
        send(f"POST /credit 1 user={u}&amount=5000", f"balance={money[u]}")
        money[u] -= total + extra - refund
        points[u] += earned
        send(f"POST /item/add 1 name=tool{i}&rate={a}&bond=40", f"item={i}")
        send(f"POST /stock/add 1 item={i}&depot=1&qty=10", "free=10")
        terms = f"user={u}&item={i}&depot=1&qty={q}&days={d}&promo={p}"
        send(f"GET /quote {u} {terms}", f"rent={rent} bond={bond} total={total}")
        send(f"POST /book {u} {terms}", f"rental={i} total={total}")
        send(f"GET /rental {u} rental={i}", f"{i}:{u}:{i}:1:{q}:held:{rent}:{bond}:0:1")
        send(f"POST /collect 1 rental={i}&rev=1", f"due={d}")
        send(f"POST /cancel {u} rental={i}&rev=2", "state", 409)
        send(f"POST /extend {u} rental={i}&rev=2&days=1", f"due={d+1} charge={extra}")
        send(f"POST /return 1 rental={i}&rev=3&damaged=1&lost=0", f"refund={refund} fee=20")
        send(f"POST /repair/fix 1 ticket={i}&rev=1", "ok")
        send(f"POST /transfer 1 item={i}&depot=1&to=2&qty=2", f"transfer={i}")
        send(f"POST /receive 1 transfer={i}", "ok")
        review = f"POST /review {u} rental={i}&score={d}&note=good"
        if d > 5:
            send(review, "range", 422)
        else:
            reviews += 1
            send(review, f"review={reviews}")
        send(f"GET /stock {u} item={i}", "1:8:0:0:0:0;2:2:0:0:0:0;3:0:0:0:0:0")
        send(f"GET /receipt {u} rental={i}",
             f"paid={total+extra} refund={refund} retained={total+extra-refund} points={earned}")
    send("GET /audit 1 -", f"items={n} accounts=3 rentals={n} entries={entries}")
    send("GET /inventory 1 -", f"free={10*n} held=0 out=0 repair=0 transit=0")
    send("GET /sales 1 from=0&until=1", f"booked={paid} returned={refunds} net={paid-refunds}")
    for u, name in ((2, "amy"), (3, "ben")):
        send(f"GET /user {u} user={u}", f"{u}:{name}:1:10:{money[u]}:{points[u]}")
    send("POST /logout 2 -", "ok")
    send("GET /me 2 -", "session", 401)
    return (f"session_service requests={count} statuses={code_sum} bytes={byte_count} "
            f"events={len(expected_events)} checksum={digest}\n", "".join(expected_events))


def call(binary, *args):
    run = subprocess.run([binary, *args], capture_output=True, text=True, timeout=180)
    assert run.returncode == 0, (binary, run.stdout, run.stderr)
    latency = re.search(r"^latency_us p50=(\d+) p99=(\d+) max=(\d+)$", run.stderr, re.M)
    assert latency, run.stderr
    median, high, worst = map(int, latency.groups())
    assert 0 <= median <= high <= worst
    return run.stdout


def suite(binary):
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        log = folder / "events.log"
        for n in (1, 8, 24):
            line, data = workload(n)
            actual = call(binary, str(n), folder)
            assert actual == line, (actual, line)
            assert log.read_text() == data
    for case in sorted((Path(__file__).parent / "tests").glob("*.txt")):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            script = folder / "requests"
            log = folder / "events.log"
            events = ""
            for group in case.read_text().strip().split("\n\n"):
                commands = []
                expected = []
                for pair in group.splitlines():
                    request, reply = pair.split(" -> ")
                    commands.append(request)
                    expected.append(reply)
                    if request.startswith("POST ") and reply.startswith("200 "):
                        events += request + "\t" + reply + "\n"
                script.write_text("\n".join(commands) + "\n")
                actual = call(binary, "script", script, folder).splitlines()
                assert len(actual) == len(expected), (case, actual)
                for q, a, e in zip(commands, actual, expected):
                    assert a == e, (case, q, a, e)
                assert log.read_text() == events, case
                # Exercise torn-tail repair on each process restart.
                with log.open("a") as out:
                    out.write("POST /user/add 1 name=lost")
            log.write_text("POST /login - user=1\t200 sid=9 until=7\n")
            run = subprocess.run([binary, "script", script, folder],
                                 capture_output=True, timeout=60)
            assert run.returncode, "accepted corrupt journal"
        print(f"pass {binary} {case.name}")


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit("usage: run_tests.py <binary> [<binary> ...]")
    for exe in sys.argv[1:]:
        suite(exe)
