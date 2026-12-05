# Time Zones Module

The `tz` module provides named IANA time zones, daylight saving time rules,
zone abbreviations, and explicit disambiguation for local wall-clock times.
It lives in its own module so programs that import only `time` link no time
zone database.

```aura
import tz
```

## Public API

### Top-Level Functions

| API | Signature | Result |
| --- | --- | --- |
| `tz.get` | `get(name: str) -> Result[tz.TimeZone, tz.Error]` | Looks up an IANA time zone by name, such as `"Europe/London"`, `"America/New_York"`, `"Asia/Tokyo"`, or `"UTC"`. |
| `tz.local` | `local() -> Result[tz.TimeZone, tz.Error]` | Returns the system local IANA time zone. |
| `tz.utc` | `utc() -> tz.TimeZone` | Returns the UTC time zone. |
| `tz.available` | `available() -> list[str]` | Returns a sorted list of available IANA time zone names. |

### `tz.TimeZone` Methods

`tz.TimeZone` is a `copy class` that identifies an IANA time zone.

| Method | Signature | Result |
| --- | --- | --- |
| `name` | `name(self) -> str` | Canonical IANA zone name. |
| `to_local` | `to_local(self, instant: time.DateTime) -> tz.ZonedDateTime` | Converts `instant` to local date and time in this zone. |
| `resolve` | `resolve(self, year: int64, month: int64, day: int64, hour: int64 = 0, minute: int64 = 0, second: int64 = 0, nanosecond: int64 = 0, disambiguation: tz.Disambiguation = tz.Disambiguation.Strict) -> Result[tz.ZonedDateTime, tz.Error]` | Converts local calendar fields in this zone into a `ZonedDateTime`. |
| `offset_minutes` | `offset_minutes(self, instant: time.DateTime) -> int64` | Whole minutes east of UTC at `instant`, rounded down. |
| `offset_seconds` | `offset_seconds(self, instant: time.DateTime) -> int64` | Exact seconds east of UTC at `instant`. |
| `abbreviation` | `abbreviation(self, instant: time.DateTime) -> str` | Zone abbreviation at `instant`, such as `"GMT"`, `"BST"`, `"EST"`, or `"EDT"`. |
| `is_dst` | `is_dst(self, instant: time.DateTime) -> bool` | Whether daylight saving time is active at `instant`. |
| `format` | `format(self, instant: time.DateTime, pattern: str) -> Result[str, tz.Error]` | Formats `instant` in this zone using all `time.format` directives plus `%Z`. |
| `parse` | `parse(self, text: str, pattern: str, disambiguation: tz.Disambiguation = tz.Disambiguation.Strict) -> Result[tz.ZonedDateTime, tz.Error]` | Parses local date and time from `text` and resolves it in this zone. |

### `tz.ZonedDateTime` Methods

`tz.ZonedDateTime` pairs an instant as a `time.DateTime` with its `tz.TimeZone`,
offset, abbreviation, and daylight saving status.

| Method | Signature | Result |
| --- | --- | --- |
| `datetime` | `datetime(self) -> time.DateTime` | Underlying `time.DateTime` read at the zone offset. |
| `zone` | `zone(self) -> tz.TimeZone` | Named time zone. |
| `year` `month` `day` | `year(self) -> int64` | Local calendar date fields. `month` runs from 1 to 12 and `day` from 1 to 31. |
| `date` | `date(self) -> (int64, int64, int64)` | Local year, month, and day together. |
| `hour` `minute` `second` | `hour(self) -> int64` | Local time of day. |
| `nanosecond` | `nanosecond(self) -> int64` | Nanoseconds past the whole second, from 0 to 999,999,999. |
| `weekday` | `weekday(self) -> int64` | Local weekday, from 1 for Monday to 7 for Sunday. |
| `day_of_year` | `day_of_year(self) -> int64` | Local day of the year, from 1 to 366. |
| `unix` `unix_ms` | `unix(self) -> int64` | Whole Unix seconds or milliseconds since 1970-01-01T00:00:00Z, rounded down. |
| `offset_minutes` `offset_seconds` | `offset_seconds(self) -> int64` | Offset east of UTC in minutes or exact seconds. |
| `abbreviation` | `abbreviation(self) -> str` | Zone abbreviation at this instant. |
| `is_dst` | `is_dst(self) -> bool` | Whether daylight saving time is active at this instant. |
| `in_zone` | `in_zone(self, other: tz.TimeZone) -> tz.ZonedDateTime` | Same instant read in `other`. |
| `format` | `format(self, pattern: str) -> Result[str, tz.Error]` | Formats this zoned instant with `pattern`, including `%Z`. |
| `to_rfc3339` | `to_rfc3339(self) -> str` | RFC 3339 text for the underlying `DateTime`. |
| `to_iso_string` | `to_iso_string(self) -> str` | RFC 9557 text with explicit numeric offset and bracketed IANA zone name, such as `2026-07-01T12:00:00+01:00[Europe/London]`. |

Both `tz.TimeZone` and `tz.ZonedDateTime` implement `Display`. `TimeZone`
formats as its IANA name and `ZonedDateTime` formats with `to_iso_string`.

## Example

<<< ../../examples/time/time_zones.au{aura}

It prints:

```text
2026-07-01T12:00:00+01:00[Europe/London]
2026-07-01T07:00:00-04:00[America/New_York]
2026-07-01T20:00:00+09:00[Asia/Tokyo]
2026-07-01 12:00 BST (+01:00)
skipped: 2026-03-29T01:30:00 does not exist in Europe/London
2026-03-29T00:30:00+00:00[Europe/London] (GMT, dst=false)
2026-03-29T02:30:00+01:00[Europe/London] (BST, dst=true)
2026-03-29T02:30:00+01:00[Europe/London] (BST, dst=true)
ambiguous: 2026-11-01T01:30:00 occurs twice in America/New_York
2026-11-01T01:30:00-04:00[America/New_York] (EDT, dst=true)
2026-11-01T01:30:00-05:00[America/New_York] (EST, dst=false)
2026-11-01T01:30:00-04:00[America/New_York] (EDT, dst=true)
2026-03-08T03:30:00-04:00[America/New_York] (EDT, dst=true)
2026-07-01T12:00:00+01:00[Europe/London] (BST, dst=true)
unknown zone: Mars/Olympus
true
true
```

## Daylight Saving Time Disambiguation

A local civil date and time does not always map to one instant. When clocks
spring forward, local times in the gap do not exist. When clocks fall back,
local times in the fold occur twice.

`tz.Disambiguation` tells `resolve` and `parse` how to handle transitions:

| Variant | Fall-back repeated time | Spring-forward skipped time |
| --- | --- | --- |
| `Disambiguation.Strict` | Returns `tz.Error.Ambiguous`. | Returns `tz.Error.Skipped`. |
| `Disambiguation.Earlier` | Picks the earlier instant at the pre-transition offset. | Shifts backward across the gap using the pre-transition offset. |
| `Disambiguation.Later` | Picks the later instant at the post-transition offset. | Shifts forward across the gap using the post-transition offset. |
| `Disambiguation.Compatible` | Picks the earlier instant at the pre-transition offset. | Shifts forward across the gap using the post-transition offset. |

Both `resolve` and `parse` default to `Disambiguation.Strict`. `Compatible`
matches RFC 5545 and TC39 Temporal.

## Formatting And Parsing

`TimeZone.format` and `ZonedDateTime.format` accept every directive documented
in [Time Module](/manual/time#patterns) plus `%Z` for the zone abbreviation at
that instant.

`TimeZone.parse` accepts the same directives, including `%Z`:

- Without `%z` or `%:z`, `parse` resolves the parsed civil date and time in the
  receiver `TimeZone` using `disambiguation`.
- With `%z` or `%:z`, the offset in the input fixes the exact instant, and the
  result is read in the receiver `TimeZone`.
- With `%Z`, `parse` reads an ASCII abbreviation token and returns
  `tz.Error.Invalid` if it disagrees with the resolved instant's abbreviation.

## Time Zone Database

On Linux and macOS, `tz` reads `$TZDIR` and the system zoneinfo directory
first so operating system `tzdata` updates take effect without recompiling.
On Windows and on minimal containers without system zoneinfo, `tz` falls back
to a bundled IANA database inside the runtime.

`tz.local()` honors the `TZ` environment variable on every platform. When `TZ`
is unset, it reads `/etc/localtime` and `/etc/timezone` on Unix and queries the
Windows system time zone with CLDR IANA mapping on Windows.

## Error Model

| Variant | Meaning |
| --- | --- |
| `UnknownZone(name: str)` | The IANA zone name is not in the database, or the host local zone has no IANA identifier. |
| `Ambiguous(message: str)` | A local time occurs twice during a fall-back transition under `Disambiguation.Strict`. |
| `Skipped(message: str)` | A local time does not exist during a spring-forward gap under `Disambiguation.Strict`. |
| `Invalid(message: str)` | A calendar field is out of range, text does not match a pattern, a pattern has an unknown directive, `%Z` disagrees with the resolved instant, or the instant leaves years 1 to 9999. |

## Backend Support And Limits

- The MIR interpreter and the direct native backend share one host
  implementation and produce identical results.
- Programs that do not import `tz`, including programs that import only `time`,
  link zero bytes of the time zone database.
- `time.DateTime` stores offsets in whole minutes. Historical Local Mean Time
  offsets with non-zero seconds are preserved by `offset_seconds()` and
  `to_iso_string()`, while `offset_minutes()` and `datetime()` round down to
  whole minutes.
- Month and weekday names are English.
- Calendar durations such as months are not provided. Add a `Duration` to
  `zdt.datetime()` and call `zdt.zone().to_local(...)` to re-evaluate the zone
  offset at the new instant.

Design record: [ADR-0192: Named IANA Time Zones](https://github.com/johnolafenwa/Aura/blob/main/architecture_docs/decisions/0192-named-time-zones.md).
