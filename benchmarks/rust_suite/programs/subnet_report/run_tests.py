"""Known answers from an independent Python reference using ipaddress."""
import subprocess
import sys


CASES = {
    0: "subnet_report records=0 hosts=0",
    1: "subnet_report records=1 hosts=0",
    2: "subnet_report records=2 hosts=0",
    31: "subnet_report records=31 hosts=192412",
    257: "subnet_report records=257 hosts=1502688",
    1024: "subnet_report records=1024 hosts=7653275",
    16384: "subnet_report records=16384 hosts=134265716",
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
