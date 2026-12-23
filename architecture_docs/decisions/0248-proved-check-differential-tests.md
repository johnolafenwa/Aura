# ADR-0248: Compare Proved Check Removal With Checked Runs

Status: Accepted.

## Decision

Compare the checked native executable with the executable built with
`--remove-proved-checks` and with the MIR interpreter. Compare standard
output, exit status and runtime trap code. A difference in any one fails
the comparison. The checked build passes `--keep-proved-checks`, since
[ADR-0306](0306-release-builds-remove-proved-checks.md) made removal the
default.

Use a fixed sample on pull requests and the full corpus each week. Include
fixtures with at least one proved check even when other checks stay at run
time. The single-file verifier can return 1 in that case. Read function
statuses to identify failed contracts that stop the default build.

## Consequences

The report distinguishes a program that passed the comparison from a file
that could not take part. Keep the number of checks actually removed in
the report. A run that removes none cannot test removal and must fail.
