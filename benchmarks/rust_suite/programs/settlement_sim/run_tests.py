"""Compare one or more executables with fixed answers and sequential scenarios."""
from pathlib import Path
import subprocess
import sys
import tempfile
from textwrap import dedent

sys.dont_write_bytecode = True

from reference import BUILDINGS, GOODS, TECH, Session, Stream, benchmark


SCENARIOS = {
    "initial": """
        # No simulation tick has elapsed.
        status
        score
        map
        stock water
        cell 78
        services
        sites
        labor
        goals
        tech
        history 1
        trend 1
        digest
        restore
        buy water 1
        stock water
        sell water 1
        stock water
    """,
    "construction": """
        new 911
        terrain 51 plain
        quote 51 house
        build 51 house
        cell 51
        route 51
        improve 51
        improve 51
        improve 51
        priority 51 0
        toggle 51
        cell 51
        ignite 51
        damage 51 93
        cell 51
        repair 51
        repair 51
        toggle 51
        remove 51
        site house
        zone house 8
        build 51 road
        terrain 52 hill
        build 52 pit
        route 52
        bridges
        toggle 51
        route 52
        services
        repair 52
        book
        digest
    """,
    "trading": """
        fund 30000
        sell bread 80
        order bread 50 2
        order stone 3 1
        prices
        step 2
        cancel
        order glass 3 1
        step 1
        order iron 50 6
        cancel
        buy wood 10
        stock wood
        sell wood 99
        port 57
        offer 57 35
        save
        export 57 35
        digest
        restore
        export 57 35
        digest
        stock iron
        prices
        book
        goals
        history 2
    """,
    "research": """
        study 5000
        fund 5000
        learn steam
        plan steam
        learn mining
        learn mining
        learn masonry
        plan steam
        learn steam
        learn optics
        learn navigation
        tech
        zone pump 10
        plan academy
        supply arms 45
        supply tonic 99
        supply coal 900
        supply books 10000
        supply spice 33
        digest
    """,
    "combat": """
        battle 97 12
        battle 1 0
        battle 53 18
        drill 1 20
        raid 97
        step 12
        raid 23
        status
        history 3
        digest
        policy defense
        drill 1 20
        digest
    """,
    "weather": """
        new 710
        weather dry
        ignite 15
        step 1
        weather fog
        step 2
        cell 15
        risk 16
        weather rain
        step 1
        weather frost
        step 1
        weather storm
        step 1
        storm 78 6
        cell 78
        damage 30 100
        path 30 78
        path 78 78
        route 29
        path 0 143
        district 0 2
        district 77 22
        risk 17
        status
        digest
    """,
    "checkpoint": """
        new 17
        auto on
        save
        begin
        begin
        commit
        rollback
        step 10
        begin
        save
        new 97
        restore
        step 12
        grant stone 400
        auto off
        digest
        rollback
        digest
        preview 12
        digest
        step 12
        digest
        restore
        step 22
        digest
        save
        begin
        step 3
        commit
        digest
        restore
        digest
        history 3
        trend 10
        prospect 3
        digest
    """,
    "syntax": """
        nothing
        buy water
        buy bad 2
        policy ?
        new 0
        cell 144
        repair 78
        remove 0
        site empty
        quote 78 road
        study -5
        step 500
        step 0
        step 1x
        stock ?
        learn guard
        supply iron 0
        offer 1 121
        sell wood 999999
        buy bread 1000000
        save bad
        restore
        weather hail
        priority 40 10
        planet a b c d
        digest
    """,
}
FIXED = {
    1: "settlement_sim days=1 people=43 score=700 coins=878 buildings=19 checksum=634026747",
    12: "settlement_sim days=12 people=582 score=11903 coins=21098 buildings=264 checksum=31664086",
    121: "settlement_sim days=121 people=16789 score=385801 coins=599572 buildings=5698 checksum=289792129",
}


def scenarios():
    yield from SCENARIOS.items()
    yield "catalog", "\n".join(
        [f"inspect {b}" for b in BUILDINGS] + [f"site {b}" for b in BUILDINGS] +
        [f"plan {topic}" for topic in TECH] + [f"supply {item} 500" for item in GOODS]
    )
    stream = Stream(8291)
    random_commands = ["new 327", "auto on"]
    for _ in range(90):
        tile = stream.draw() % 144
        n = stream.draw() % 10
        random_commands.append([
            f"toggle {tile}", f"damage {tile} 50", f"storm {tile} 2",
            f"cell {tile}", f"path {tile} 78", f"route {tile}",
            f"order {GOODS[tile % 20]} 10 5", f"district {tile} 3",
            "step 7", "step 11",
        ][n])
        random_commands.append("digest")
    yield "mixed", "\n".join(random_commands)
    yield "seasons", "new 521\nauto on\n" + "step 15\nhistory 1\ntech\nlabor\ngoals\n" * 8


def run(binary, args, expected, label):
    output = subprocess.run([binary, *args], capture_output=True, timeout=240)
    if output.returncode or output.stdout != expected.encode():
        got = output.stdout.decode(errors="replace").splitlines()
        want = expected.splitlines()
        for i, (a, b) in enumerate(zip(got + [None], want + [None])):
            if a != b:
                print(f"{label} line {i + 1}: expected {b!r}, got {a!r}")
                break
        print(output.stderr.decode(errors="replace")[-2000:])
        raise SystemExit(f"FAIL {binary} {label} status {output.returncode}")
    print("pass", binary, label)


def main():
    if not sys.argv[1:]:
        raise SystemExit("usage: run_tests.py binary ...")
    # Hand checks exercise the rules before consulting any executable.
    game = Session()
    assert game.command("score") == "563"
    assert game.command("stock water") == "170,2,0"
    assert game.command("route 78") == "78"
    assert game.command("buy water 1") == "ok"
    assert game.command("stock water") == "171,2,1"
    assert game.command("sell water 1") == "ok"
    assert game.command("stock water") == "170,2,0"
    assert game.town.money == 198 and game.town.sold == 1
    for n, value in FIXED.items():
        assert benchmark(n) == value
        for binary in sys.argv[1:]:
            run(binary, [str(n)], value + "\n", f"{n} days")
    with tempfile.TemporaryDirectory() as scratch:
        for label, script in scenarios():
            path = Path(scratch) / (label + ".town")
            path.write_text(dedent(script))
            commands = (line.strip() for line in script.splitlines())
            town = Session()
            expected = "".join(town.command(c) + "\n" for c in commands
                               if c and not c.startswith("#"))
            for binary in sys.argv[1:]:
                run(binary, ["script", str(path)], expected, label)


if __name__ == "__main__":
    main()
