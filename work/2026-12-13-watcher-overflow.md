# Watcher Overflow

## Goal

Tell a directory mirror when a watcher loses events so it can rescan and
keep reading.

## Changes

- Added a positive `capacity` to `fs.watch`, with a default of 65,536.
- Kept the newest entries and counted evictions under the queue lock.
  Both read methods deliver one `Overflow` before retained events. A
  backend rescan request carries zero for the unknown count.
- Updated the filesystem manual, the file operations example, the API
  index, the limits, Checkpoint 58 and ADR-0196.

## Verification

The check and run fixtures first failed with `AU2004` for the missing
parameter. The isolated queue regressions first returned an ordinary
event after loss and `Other` for a backend rescan. Three focused tests
pass for ordering, repeated loss, resumed reads, saturation and rescan.
The standalone Aura decoder and its caller prove with Z3, including
the minimum signed integer. The identity and binary size unit tests pass.

## Follow-Up

Run the crate suites and platform checks. The baseline RustSec audit
reports three advisories for `serde_json` 1.0.149. The watcher change
adds no dependencies.
