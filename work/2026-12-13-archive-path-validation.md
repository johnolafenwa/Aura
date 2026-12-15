# Archive Path Validation

## Goal

Check zip and tar destinations against the target directory on disk when
the caller enables links.

## Changes

- Resolve paths one component at a time, including links created earlier in
  this extraction. Reject pre-existing symlinks and check the source of each
  tar hard link.
- Preserve the default link policy, stream limits and Unix `O_NOFOLLOW`.
  Report the archive entry in `UnsafePath` or `UnsafeLink`.
- Document the rule in the [manual](../docs/manual/archives.md),
  [checkpoint 56](../architecture_docs/56-archives-design-checkpoint.md)
  and [ADR-0195](../architecture_docs/decisions/0195-archive-path-validation.md).

## Verification

Four regression tests failed on the original implementation. All 13 archive
tests passed on Linux in a focused Rust test harness using the runtime module.
The binary size script's eight unit tests passed. Windows tests skip only
symlink creation cases when the operating system denies that privilege.

The full runtime suite passed on tmpfs. All 3,130 compiler tests passed
across the initial run and serial retries of four timing-sensitive tests.
Clippy, formatting, documentation examples and release binary checks passed.
The Linux x86-64 hello-world executable measured 1,224,216 bytes.
The dependency audit passed after the integration update from PR #400.
