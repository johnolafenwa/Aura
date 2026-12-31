# Sensor Ingestion

A sensor sends a comma-separated TCP line with its ID and eight
readings between zero and 1008. The service keeps a sliding total
over the last four batches for each of 20 sensors. New sensors start
with an empty window.

The response is the total plus one. The service negates it when the
total is at most 16000. The result counts positive responses, each
representing an alarm. The independent model keeps the last 32
individual readings per sensor and sums them after every batch.

## Check

Each binary takes a positive request count. A local generator starts at
97 and advances with `r = r * 48271 % 2147483647` before each request.
One response arrives before the next request. The total sums absolute
responses. Starting at zero, the checksum multiplies by 131, adds the
signed response and takes the residue modulo 1000000007.

Run `python3 run_tests.py <binary> ...` to compare results against
known answers and check the latency report. Add `--all` before the
binary names to include the medium and large inputs.
