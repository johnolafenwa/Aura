"""Known answers from an independent Python reference using fnmatch.fnmatchcase."""
import subprocess
import sys


CASES = {
    0: "backup_filter records=0 selected=0",
    1: "backup_filter records=1 selected=1",
    2: "backup_filter records=2 selected=1",
    31: "backup_filter records=31 selected=178",
    257: "backup_filter records=257 selected=14347",
    1024: "backup_filter records=1024 selected=220736",
    16384: "backup_filter records=16384 selected=58976908",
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
