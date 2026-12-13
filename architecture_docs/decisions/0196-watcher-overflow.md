# ADR-0196: Watcher Overflow

- Status: Accepted
- Date: 2026-12-13

## Decision

`fs.watch` takes a positive queue `capacity` that defaults to 65,536.
When a full queue receives a new event, it evicts the oldest entry.
Both reads return one `WatchEventKind.Overflow` before the retained entries.
Its `dropped` field counts evictions since the last report. Its paths are
empty. A backend rescan request also yields `Overflow`, with zero for
the unknown count.

## Rationale

A directory mirror must know when to rescan. Keeping a count under the
queue lock places the signal at the gap even at capacity one. It leaves
all slots available for recent changes. A burst of evictions needs one
rescan, and the callback never waits for a reader to free a slot.

## Consequences

Exhaustive matches must handle `Overflow`. Existing calls keep their queue
limit. A reader can rescan with the watcher open, then continue processing
events. A rescan can overlap later changes, so consumers should check the
current state before applying a queued change.
