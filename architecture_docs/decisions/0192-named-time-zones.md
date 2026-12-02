# ADR-0192: Named IANA Time Zones

- Status: Accepted
- Date: 2026-12-02
- Builds on: ADR-0079 (Dates and times)
- Design checkpoint: [Named Time Zones](../57-named-time-zones-design-checkpoint.md)

## Context

ADR-0079 kept `time.DateTime` lightweight by storing only an instant and a fixed UTC offset in whole minutes, deferring named IANA time zones because embedding a zone database in every binary would bloat programs that never use named zones.

Real services, schedulers, and CLI tools still need named IANA time zones (`Europe/London`, `America/New_York`, `Asia/Tokyo`, `UTC`), daylight saving time transition rules, zone abbreviations (`GMT`, `BST`, `EST`, `EDT`), and explicit disambiguation when converting local wall-clock times into instants.

## Decision

### 1. Separate `tz` Module With Zero Unimported Binary Cost

Named time zones live in a dedicated builtin module `tz` (`crates/aura-compiler/std/tz.au`, `crates/aura-runtime/src/tz_host.rs`) rather than inside `time`.

- `std/tz.au` imports `time` and interoperates directly with `time.DateTime`.
- `std/time.au` and `time_host.rs` do not reference `tz` or `tz_host.rs`.
- `builtin_sources::builtin_registry` merges the `time` source part whenever a program imports `tz`, even if the program does not explicitly write `import time`.
- Each `tz::__aura_*` host function has its own exported entry in `host_builtin_entries!`, so native builds that do not import `tz` link zero bytes of the time zone database or `jiff`.

### 2. System Zoneinfo With Bundled Pure-Rust Fallback

`tz_host.rs` uses `jiff` 1.1 (`Unlicense OR MIT`) with features `std`, `tz-system`, `tz-fat`, `tzdb-zoneinfo`, `tzdb-concatenated`, and `tzdb-bundle-always`.

- On Linux and macOS, `jiff` reads `$TZDIR` and system zoneinfo first so OS `tzdata` updates apply without rebuilding executables.
- On Windows (which has no `/usr/share/zoneinfo`) and minimal Linux containers without `tzdata`, `jiff` falls back to its bundled 207 KiB `jiff-tzdb` data.
- `tz.local()` uses `jiff::tz::TimeZone::try_system()` (with `/etc/timezone` fallback on Unix when `/etc/localtime` is not a symlink into `zoneinfo`) and returns `tz.Error.UnknownZone` if no IANA zone identifier can be resolved.
- No C dependencies or non-system dynamic libraries are introduced on Linux, macOS, or Windows.

### 3. Explicit DST Disambiguation Defaulting To `Strict`

Converting local civil date and time fields into an instant (`TimeZone.resolve` and `TimeZone.parse`) takes a `tz.Disambiguation` enum with four modes:

- `Strict` (default): fails with `Error.Ambiguous` on fall-back repeated times and `Error.Skipped` on spring-forward gap times.
- `Earlier`: picks the earlier instant in a fold; shifts backward across a gap using the pre-transition offset.
- `Later`: picks the later instant in a fold; shifts forward across a gap using the post-transition offset.
- `Compatible`: RFC 5545 and TC39 Temporal behavior, picking the earlier instant in a fold and shifting forward across a gap.

Defaulting to `Strict` prevents silent mis-scheduling at DST boundaries while giving callers a single parameter to select `Earlier`, `Later`, or `Compatible`.

### 4. Lightweight `copy class TimeZone` And Stateless Host Calls

- `TimeZone` is a `copy class` storing an interned `int64` handle (`0` is permanently `"UTC"`). Repeated zone operations index an internal vector without repeating IANA name lookups or copying strings.
- Host resolution and parse calls return self-contained tuples `(status, unix_seconds, nanos, offset_seconds, is_dst, text)` rather than storing error state in thread-local slots, keeping host calls reentrant and task-safe.

## Consequences

- Programs importing nothing (`hello_world`) or only `time` (`examples/time/timestamps.au`) experience zero binary size growth from named time zones.
- Programs importing `tz` work consistently across Linux, macOS, and Windows without requiring external `tzdata` packages.
- MIR and direct native backends share one `tz_host.rs` implementation and produce identical results.

## Not Decided Here

- Calendar duration arithmetic (months, years) on `ZonedDateTime`.
- Locale-dependent weekday and month names.
- Parsing RFC 9557 strings with embedded `[Region/City]` zone selectors.
