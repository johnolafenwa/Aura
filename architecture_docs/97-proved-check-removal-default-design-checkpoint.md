# Removing Proved Checks by Default

The last open decision of the proof-driven plan: release builds leave out
the checks they prove. [ADR-0306](decisions/0306-release-builds-remove-proved-checks.md)
records it.

## Which Build Removes What

| Build | Proved checks |
| --- | --- |
| `aura build`, `--lib`, `--target` | removed, within a bounded effort |
| `--remove-proved-checks` | removed, with the limits of `aura verify` |
| `--keep-proved-checks`, `--debug` | kept |
| `--no-verify`, level `off`, `--freestanding` | kept unless `--remove-proved-checks` |
| `aura run`, `aura test`, `aura bench` | kept |

`crates/aura/src/proved_checks.rs` holds this table as code. The removal
itself is `mir::lower_with_proved_checks`.

## Condition

The plan made the differential tests the condition. They compare three runs
of every fixture, example and generated program. The
[work note](../work/2026-12-23-remove-proved-checks-by-default.md) records
the full runs behind this change.

What goes with a check is in
[checkpoint 108](108-proved-conditions-design-checkpoint.md).

## Gaps Left

- One open erased check keeps every check of the program. Finer tracking,
  by the functions a wrong assumption can reach, would remove more.
- Freestanding builds have no verification step and no differential run.
