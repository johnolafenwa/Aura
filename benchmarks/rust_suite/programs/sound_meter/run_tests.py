"""Known answers from an independent Python reference using math.log10."""
import subprocess
import sys


CASES = {
    0: "sound_meter records=0 centibels=0",
    1: "sound_meter records=1 centibels=-452",
    2: "sound_meter records=2 centibels=-622",
    31: "sound_meter records=31 centibels=-19574",
    257: "sound_meter records=257 centibels=-198413",
    1024: "sound_meter records=1024 centibels=-823320",
    16384: "sound_meter records=16384 centibels=-14084720",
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
