# Named Time Zones: Design Checkpoint

Status: **Accepted 2026-12-02 as ADR-0192.**

`time.DateTime` stores an instant and a fixed UTC offset in whole minutes (ADR-0079). Programs that need IANA time zone rules, daylight saving time transitions, zone abbreviations, and local-to-instant disambiguation need a time zone database. This checkpoint defines the `tz` module, its disambiguation model, its database strategy, and its zero-cost isolation from programs that do not import `tz`.

## Starting Point

- `time` provides `DateTime`, fixed-offset conversion via `to_offset`, system local offset via `to_local`, RFC 3339 text, and `strftime`-style formatting and parsing.
- `builtin_sources.rs` compiles every function of an imported Aura-source module into the program output. Adding time zone host calls into `std/time.au` or `time_host.rs` would pull the zone database into every program that imports `time`.
- Native executables link `aura-runtime` as a static library, and each host builtin has its own exported C entry in `host_builtin_entries!`. A program links only the host builtins it calls.

## Module Isolation

Named time zones live in a dedicated builtin module `tz` (`crates/aura-compiler/std/tz.au` and `crates/aura-runtime/src/tz_host.rs`). `std/tz.au` imports `time` and interoperates directly with `time.DateTime`. Neither `std/time.au` nor `time_host.rs` calls into `tz_host.rs`.

This guarantees two invariants:

- Programs that import neither `time` nor `tz`, such as `hello_world`, link zero bytes of the time zone database.
- Programs that import only `time`, such as `examples/time/timestamps.au`, link zero bytes of the time zone database.
- Only programs that import `tz` pay for the zone lookup code and bundled database fallback.

## Public API

### Top-Level Functions

| Function | Signature | Behavior |
| --- | --- | --- |
| `tz.get` | `get(name: str) -> Result[TimeZone, Error]` | Looks up an IANA time zone by name, such as `"Europe/London"`, `"America/New_York"`, `"Asia/Tokyo"`, or `"UTC"`. Returns `Error.UnknownZone` when the name is not in the database. |
| `tz.local` | `local() -> Result[TimeZone, Error]` | Returns the system local IANA time zone. Returns `Error.UnknownZone` when no IANA identifier can be determined for the host. |
| `tz.utc` | `utc() -> TimeZone` | Returns the UTC time zone without failing. |
| `tz.available` | `available() -> list[str]` | Returns a sorted list of all IANA time zone names available in the active database. |

### `tz.Disambiguation`

`tz.Disambiguation` controls how `TimeZone.resolve` and `TimeZone.parse` handle local civil times that fall on a daylight saving time transition.

| Variant | Fall-back repeated time (fold) | Spring-forward missing time (gap) |
| --- | --- | --- |
| `Strict` | Returns `Error.Ambiguous`. | Returns `Error.Skipped`. |
| `Earlier` | Selects the earlier instant, using the pre-transition offset. | Shifts backward across the gap by the transition delta, using the pre-transition offset. |
| `Later` | Selects the later instant, using the post-transition offset. | Shifts forward across the gap by the transition delta, using the post-transition offset. |
| `Compatible` | Selects the earlier instant, using the pre-transition offset. | Shifts forward across the gap by the transition delta, using the post-transition offset. |

`Strict` is the default for both `resolve` and `parse`. Silent disambiguation hides scheduling bugs around daylight saving time transitions, so callers opt into `Earlier`, `Later`, or `Compatible` explicitly. `Compatible` matches RFC 5545 and TC39 Temporal.

### `tz.Error`

| Variant | Meaning |
| --- | --- |
| `UnknownZone(name: str)` | The IANA time zone name does not exist in the database, or the host system time zone has no IANA identifier. |
| `Ambiguous(message: str)` | A local time occurs twice during a fall-back transition and `Disambiguation.Strict` is active. |
| `Skipped(message: str)` | A local time does not exist during a spring-forward gap and `Disambiguation.Strict` is active. |
| `Invalid(message: str)` | A calendar field is out of range, a date does not exist, text does not match a pattern, a pattern contains an unknown directive, a parsed `%Z` abbreviation disagrees with the resolved instant, or the instant falls outside years 1 to 9999. |

### `tz.TimeZone`

`TimeZone` is a `copy class` holding an interned `int64` handle. Handle `0` is permanently reserved for `"UTC"`.

| Method | Signature | Behavior |
| --- | --- | --- |
| `name` | `name(self) -> str` | Returns the canonical IANA time zone name. |
| `to_local` | `to_local(self, instant: time.DateTime) -> ZonedDateTime` | Converts an instant to a `ZonedDateTime` in this zone. |
| `resolve` | `resolve(self, year: int64, month: int64, day: int64, hour: int64 = 0, minute: int64 = 0, second: int64 = 0, nanosecond: int64 = 0, disambiguation: Disambiguation = Disambiguation.Strict) -> Result[ZonedDateTime, Error]` | Resolves local civil fields in this zone to a `ZonedDateTime`. |
| `offset_minutes` | `offset_minutes(self, instant: time.DateTime) -> int64` | Returns whole minutes east of UTC at `instant`, rounded down for sub-minute historical offsets. |
| `offset_seconds` | `offset_seconds(self, instant: time.DateTime) -> int64` | Returns exact seconds east of UTC at `instant`. |
| `abbreviation` | `abbreviation(self, instant: time.DateTime) -> str` | Returns the zone abbreviation at `instant`, such as `"GMT"`, `"BST"`, `"EST"`, or `"EDT"`. |
| `is_dst` | `is_dst(self, instant: time.DateTime) -> bool` | Reports whether daylight saving time is active at `instant`. |
| `format` | `format(self, instant: time.DateTime, pattern: str) -> Result[str, Error]` | Formats `instant` in this zone using all `time.format` directives plus `%Z` for the zone abbreviation. |
| `parse` | `parse(self, text: str, pattern: str, disambiguation: Disambiguation = Disambiguation.Strict) -> Result[ZonedDateTime, Error]` | Parses `text` with `pattern` and resolves the local date and time in this zone using `disambiguation`. |

### `tz.ZonedDateTime`

`ZonedDateTime` pairs an instant as a `time.DateTime` at the zone offset with its `TimeZone`, exact `offset_seconds`, `abbreviation`, and `is_dst` flag.

| Method | Signature | Behavior |
| --- | --- | --- |
| `datetime` | `datetime(self) -> time.DateTime` | Returns the underlying `time.DateTime` at the zone offset. |
| `zone` | `zone(self) -> TimeZone` | Returns the `TimeZone`. |
| `year` `month` `day` | `year(self) -> int64` | Local calendar date fields. |
| `date` | `date(self) -> (int64, int64, int64)` | Local year, month, and day tuple. |
| `hour` `minute` `second` `nanosecond` | `hour(self) -> int64` | Local time-of-day fields. |
| `weekday` `day_of_year` | `weekday(self) -> int64` | ISO weekday (1 to 7) and day of year (1 to 366). |
| `unix` `unix_ms` | `unix(self) -> int64` | Whole Unix seconds and milliseconds. |
| `offset_minutes` `offset_seconds` | `offset_seconds(self) -> int64` | Offset from UTC in minutes or exact seconds. |
| `abbreviation` | `abbreviation(self) -> str` | Zone abbreviation at this instant. |
| `is_dst` | `is_dst(self) -> bool` | Whether daylight saving time is active at this instant. |
| `in_zone` | `in_zone(self, other: TimeZone) -> ZonedDateTime` | Converts the same instant into `other`. |
| `format` | `format(self, pattern: str) -> Result[str, Error]` | Formats this zoned instant with `pattern`, including `%Z`. |
| `to_rfc3339` | `to_rfc3339(self) -> str` | Writes RFC 3339 text for the underlying `DateTime`. |
| `to_iso_string` | `to_iso_string(self) -> str` | Writes RFC 9557 text with explicit numeric offset and bracketed zone name, such as `2026-07-01T12:00:00+01:00[Europe/London]`. |

Both `TimeZone` and `ZonedDateTime` implement `Display`. `TimeZone.display` returns `self.name()`. `ZonedDateTime.display` returns `self.to_iso_string()`.

## Database Strategy

`aura-runtime` uses `jiff` 1.1 (`Unlicense OR MIT`, pure Rust, no non-system dynamic libraries) with features `std`, `tz-system`, `tz-fat`, `tzdb-zoneinfo`, `tzdb-concatenated`, and `tzdb-bundle-always`.

- On Linux and macOS, `jiff` reads `$TZDIR` and system zoneinfo (`/usr/share/zoneinfo` or `/var/db/timezone/zoneinfo`) first so operating system `tzdata` updates apply immediately without recompiling Aura binaries.
- On Windows, where no `/usr/share/zoneinfo` directory exists, and on minimal Linux containers without `tzdata`, `jiff` falls back to its bundled `jiff-tzdb` data (207 KiB concatenated TZif archive).
- Local zone detection reads `TZ` on all platforms, follows `/etc/localtime` on Unix with a fallback read of `/etc/timezone`, and calls `GetDynamicTimeZoneInformation` with Unicode CLDR Windows-to-IANA mapping on Windows.

## Binary Size Cost

Release native binary sizes measured on `linux-x86_64` with `target/release/aura build --backend direct`:

| Program | Imports | Release Size (bytes) | `jiff` / `tz_host` Symbols | Delta |
| --- | --- | --- | --- | --- |
| `examples/basics/hello_world.au` | none | 1,211,336 | 0 | 0 bytes of `tz` or `jiff` linked |
| `examples/time/timestamps.au` | `time` | 1,838,936 | 0 | 0 bytes of `tz` or `jiff` linked |
| `examples/time/time_zones.au` | `time`, `tz` | 2,468,392 | 114 | +629,456 bytes (~615 KiB) vs `timestamps.au` |

The +629,456-byte delta for programs importing `tz` covers the 207 KiB bundled `jiff-tzdb` fallback archive, `jiff`'s TZif/POSIX/system zoneinfo engine, `tz_host.rs`, and `std/tz.au`. Programs importing neither module or only `time` link zero symbols from `tz_host` or `jiff`.

## What Is Left Out

- **Calendar arithmetic on `ZonedDateTime`**: Adding a fixed duration to an instant is explicit via `zdt.zone().to_local(zdt.datetime().add(duration))`. Calendar units such as months and years are left out for the same reason as ADR-0079.
- **Locale-specific names**: `%a`, `%A`, `%b`, and `%B` remain English.
- **Sub-minute offsets in `time.DateTime`**: `time.DateTime` stores offsets in whole minutes. Historical Local Mean Time offsets with non-zero seconds are preserved exactly by `offset_seconds()` and `to_iso_string()`, while `offset_minutes()` and `datetime()` round down to whole minutes as `time.to_local()` does.
- **Custom TZif file loading**: Programs use the system and bundled IANA database rather than arbitrary TZif byte buffers.
- **Parsing RFC 9557 bracketed zone suffixes**: `TimeZone.parse` resolves text within a known `TimeZone` rather than dynamically switching zones from a `[Region/City]` suffix.
