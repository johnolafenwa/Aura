"""Known answers from an independent Python reference using math.dist."""
import subprocess
import sys


CASES = {
    0: "route_length records=0 centimeters=0",
    1: "route_length records=1 centimeters=724907",
    2: "route_length records=2 centimeters=1524064",
    31: "route_length records=31 centimeters=18126712",
    257: "route_length records=257 centimeters=126220063",
    1024: "route_length records=1024 centimeters=537847880",
    16384: "route_length records=16384 centimeters=8583518714",
}


def main():
    if not sys.argv[1:]:
        raise SystemExit("usage: run_tests.py <binary> ...")
    for binary in sys.argv[1:]:
        for count, expected in CASES.items():
            output = subprocess.check_output([binary, str(count)], text=True)
            if output != expected + "\n":
                raise SystemExit(f"{binary}: expected {expected!r}, got {output!r}")
        print(f"{binary} passed {len(CASES)} cases")


if __name__ == "__main__":
    main()
