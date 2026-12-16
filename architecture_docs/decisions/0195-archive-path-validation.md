# ADR-0195: Archive Path Validation

- Status: Accepted
- Date: 2026-12-13
- Builds on: [ADR-0191](0191-archives-zip-and-tar.md)

## Context

A relative link target depends on the directories and links already on disk.
Zip and tar extraction need the same rule for each entry.

## Decision

Resolve destinations from the canonical target directory. Follow a symlink
only when this extraction created it and its target still matches. Check each
parent component after resolving the preceding links. Limit resolution to
40 links per path. Resolve a tar hard link source from the extraction root
and require a regular file.

Report the archive entry name in `UnsafePath` for a refused destination and
in `UnsafeLink` for a refused target. Keep links disabled by default and
keep the existing byte and entry limits.

## Consequences

Archives can use in-folder links to existing directories. Use a private
target directory during extraction. The filesystem checks do not synchronize
with other processes changing that directory.
