"""Known answers from an independent Python reference using zlib.crc32."""
import subprocess
import sys


CASES = {
    0: "packet_crc records=0 crc=0",
    1: "packet_crc records=1 crc=1651713063",
    2: "packet_crc records=2 crc=2691569764",
    31: "packet_crc records=31 crc=3557329217",
    257: "packet_crc records=257 crc=1845231724",
    1024: "packet_crc records=1024 crc=881976354",
    16384: "packet_crc records=16384 crc=2079099860",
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
