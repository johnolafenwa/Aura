# Revision Store

Store versioned text trees with branches, an index, two-parent merges,
history queries, line diffs and a persistent object pack. The store
operates on virtual paths. A path never denotes a host file. Source,
fixtures and generated documents are original under MIT.

## Usage

- `revision_store script FILE DIR` opens DIR, executes a command per line
  from FILE and saves on exit. DIR exists and is empty or contains the
  earlier store. A checkpoint saves and reopens it immediately.
- `revision_store N DIR` runs the benchmark in an empty directory.
  N is between 1 and 100000.

The script grammar uses single spaces and ASCII words. Ignore empty
lines and lines beginning with #. Print one line for each command.
A mutation prints `ok` unless stated otherwise. Errors print `error KIND`
without modifying the repository. All tests finish with status zero.
A damaged pack on open prints `error corrupt` and must remain untouched.

## Objects

Blob identities start at 1. Intern identical contents once in the whole
store on write. Contents are nonempty sequences of lines separated by
vertical bars. Each line uses letters, digits, underscores, periods or
hyphens. Files have at most 256 lines. Paths use the same characters
and slashes. Reject empty segments, . or .. segments and absolute paths.
Names of branches and tags start with a letter, then letters, digits,
underscore or hyphen. Commit messages are single words.

A tree maps full paths to blob identities. Commit 0 has an empty tree,
message root and no parents. Other commits get consecutive integer IDs
starting at 1. Their first parent is the current tip. A merge also has
a second parent. Branch main starts at 0. The working tree and staging
index start empty. Keep all commits and blobs even if unreachable.

A revision is HEAD, a branch or tag, or a decimal commit ID. Follow it
with optional ~N to go back N first parents. A missing revision or
ancestor gives error revision. HEAD is reserved. Branches and tags
share a namespace.

## Changes

- `write PATH TEXT` replaces or creates one working file.
- `remove PATH` deletes a working file. `copy FROM TO` and `move FROM TO`
  require FROM and forbid overwriting TO. Report missing or exists.
- `stage PATH` copies a working path to the index, including deletion.
  `unstage PATH` copies HEAD to the index. `restore PATH` copies the
  index into the working tree. If both sides lack the path give missing.
  Use * instead of a path for the entire tree.
- `commit MESSAGE` snapshots the index. Print `commit ID`. Reject an
  unchanged index with empty except for a pending merge. Leave the
  working tree alone. `amend MESSAGE` makes a new commit with HEAD's
  parents, using the index. Allow unchanged contents. Reject root with
  root and pending merges with pending.
- `status` prints `BRANCH@ID staged=S dirty=D conflicts=C`. S counts
  paths differing between HEAD and index. D compares index and work.
- `cat REV PATH` prints contents or error missing. For read-only tree
  commands cat, ls, grep and diff, REV may also be :work or :index.
- `ls REV PREFIX` prints sorted matching paths separated by commas.
  Use * for all. Prefix is literal. `grep REV WORD` prints sorted
  matching paths and one-based line numbers as path:N in path then
  numeric order, comma separated. Match substrings once per line.
  Empty lists in any command print a single hyphen.

## References

- `branch NAME REV` or `tag NAME REV` creates a reference. Report
  exists on collision. `branches` and `tags` print name:ID pairs in
  name order, comma separated.
- `drop NAME` removes a branch or tag. Reject the current branch with
  current and a missing name with missing.
- `switch NAME` checks out a branch, resetting both trees. Require
  clean trees, no pending merge and an existing branch.
- `reset REV` moves the current branch and resets both trees, abandoning
  changes and any merge. `soft REV` moves the branch alone. Reject
  soft during a merge.
- Use error name for malformed names, path for invalid paths, text for
  malformed contents and command for unknown commands or wrong arity.
  Cleanliness failures report pending before dirty.

## Integration

`base REV REV` prints the greatest ID reachable from both revisions
including themselves. `ancestor REV REV` prints true if the first
is reachable from the second, false otherwise. Follow both parents.

`merge REV MESSAGE` requires clean trees. If the incoming commit is
an ancestor, print `unchanged ID` for HEAD. If HEAD is an ancestor,
advance the branch, reset both trees and print `fast ID`. Otherwise
combine the base, HEAD and incoming trees path by path.

- Take either side when equal. If one side equals base, take the other.
  Absence participates in these tests.
- If all three files exist with equal line counts, apply the same rule
  independently to each line. Accept only if every line merges.
- Otherwise mark a conflict. Leave our version for the whole file.
  Intern newly combined blobs in sorted path order.
- With no conflicts, commit with two parents and print `merge ID`.
  With conflicts put the result into both trees, remember the incoming
  parent and print `conflict PATHS` with sorted comma-separated paths.
  Do not advance HEAD.

`conflicts` lists unresolved paths. `resolve PATH SIDE` takes ours,
theirs, base or work, updating both trees and clearing this conflict.
Report missing for a path outside the conflict set. Staging also
clears conflicts for its selected paths. Reject a commit with unresolved
paths using unresolved. After resolution commit finishes the merge using
its own message. `abort` returns to HEAD and cancels a pending merge,
or reports pending if none.

`pick REV MESSAGE` and `revert REV MESSAGE` require clean trees. Apply
changes from the first parent to REV, or vice versa, to HEAD using the
same combination rule. Reject root with root. Fail atomically with
conflict if any path conflicts. Report empty on no change. Otherwise
make an ordinary commit, update both trees and print `commit ID`.

## History

- `log REV N` prints at most N nonroot commits on the first-parent
  chain, newest first, as ID:message separated by commas.
- `history REV PATH` prints comma-separated IDs along the same chain
  where PATH differs from the first parent.
- `between A B` prints the IDs reachable from B but not A, descending.
- `diff A B` reports `files=F added=A removed=R` for differing paths
  and inserted or deleted lines. Align each pair of files by longest
  common subsequence of whole lines. Missing files have zero lines.
- `patch A B PATH` emits one comma-separated token per aligned line.
  Use =, - or + before the text for kept, deleted and inserted lines.
  Walk from the start, keeping equal lines, preferring deletion when
  both edits lead to an equally long remaining subsequence.
- `blame REV PATH` prints comma-separated commit IDs, one per line of
  PATH. Use first-parent history. Kept lines retain their attribution
  under the same alignment as patch. Report missing if absent at REV.

## Persistence

`checkpoint` saves and reloads. `verify` validates the full store and
prints `ok blobs=B commits=C branches=R tags=T` excluding root from C.
`reachable` prints `commits=C blobs=B` for nonroot commits and distinct
blobs reachable through any branch, tag, pending parent or mutable
tree. `digest REV` prints the tree checksum defined below.

Persist all logical state, including mutable trees and an interrupted
merge, in a single file named store.pack. Use an implementation-specific
format with a checksum over the serialized payload, validate references,
IDs and counts on load and reject truncation or corruption. Write to
a temporary file and rename. No interchange between versions required.

## Workload

Use the same operations as script. Start by writing 16 files in order,
doc/0 through doc/15 with contents `titleK|body0|footer0` where K is
the path number. Stage all and commit seed. Start H, A, R and F at 0.

For i from 1 through N in order, use K = i % 16. Let the current
contents of doc/K be X|Y|Z.

1. Create branch topic at HEAD and switch to it. Write X|bodyI|Z,
   stage the path and commit edit. I denotes decimal i.
2. Switch to main. Write X|Y|footerI to that path, stage the path
   and commit revise.
3. Merge topic with message join. This combines both edits. Drop
   topic. Diff HEAD~1 against HEAD and add its three counts to F, A, R.
4. Set H = (131 * H + digest(HEAD) + HEAD_ID) % 1000000007.

After the loop checkpoint once. Validate the reopened store. Add its
HEAD digest to H modulo 1000000007. For a tree digest start at zero
and visit sorted paths. For each ASCII byte of PATH=TEXT followed by
one newline, update D = (D * 31 + byte) % 1000000007. Include the equals,
vertical bars and newline. Print exactly one line.

```text
revision_store rounds=N commits=C blobs=B files=F added=A removed=R checksum=H
```

## Methods

Aura and ordinary Rust intern contents with a hash map, store numbered
commits with full path to blob maps, clone trees for checkouts and
snapshots, walk parent graphs with explicit worklists and visited sets,
and align lines with a dynamic programming table. Use the highest-ID
first strategy for merge base and stop at the first common ancestor
when both histories have been explored down to that ID. No need to
walk the entire history for siblings. Both serialize complete snapshots
as text once at the end and parse them back from disk. The expert may
use other representations. All versions must actually store the complete
history, merge, diff and reload it. No formula shortcuts.

## History Inspection

`inspect REV` describes one commit as
`ID MESSAGE parents=P files=F added=A removed=R` where P lists its
parent IDs in order separated by commas, or - for root. F, A, R are
the diff against its first parent. Root's diff is empty.

`query REV FILTER` walks all ancestors of REV including REV, excluding
root. Print matching IDs in descending order separated by commas.
Reject invalid filters with error filter before walking. A filter is
a case-sensitive Boolean expression without whitespace.

```text
filter = term ("+" term)*
term = factor ("&" factor)*
factor = "!" factor | "(" filter ")" | test
test = "all" | "merge" | "tip" | "tagged"
     | ("id" | "files" | "added" | "removed") ("=" | "<" | ">") DECIMAL
     | ("message" | "path" | "contains") "=" WORD
```

The test merge requires two parents. Tip matches any current branch
target, tagged any current tag target. Compare counts as in inspect.
Message matches a substring of the message. Path takes a virtual path
and matches any change to it since the first parent, including a
deletion. Contains takes a word and matches any line in the snapshot
containing that substring. Use short-circuit evaluation. Ordinary
implementations use recursive descent and a compiled predicate per
command. Cache a commit's diff for the duration of predicate evaluation.

`bisect GOOD BAD PATH` looks for the first revision with the same blob
at PATH as BAD, including absence. GOOD must be a first-parent ancestor
of BAD with a different blob, else error range. The user guarantees a
monotone test. Use binary search over first-parent history and print
the ID. `renames A B` pairs paths removed from A with paths newly
present in B with identical contents. Process source paths in sorted
order and pair with the first unused matching destination in sorted
order. Print old:new pairs separated by commas. Ignore unmatched paths.

`stats REV` prints `commits=C merges=M paths=P blobs=B lines=L`.
Count all distinct nonroot ancestors including REV, two-parent commits,
distinct paths and distinct blobs in all these snapshots, and total
lines in these distinct blobs. Count a shared ancestor only once.
`size REV PREFIX` prints `files=F blobs=B lines=L bytes=N` for the same
files as ls. Count unique blobs but total lines and ASCII bytes across
files, including vertical bars. A virtual tree is allowed for size.

## Shelves and History Editing

Shelves are named snapshots of unfinished work. They persist across
checkpoint and restart. Use the reference name syntax with a separate
namespace. Shelves keep their base commit and trees reachable.

- `shelve NAME` saves the index, work and current commit and cleans
  both trees. Reject a pending merge, a duplicate shelf or clean trees
  with pending, exists or empty. `shelves` lists name:base as for tags.
- `unshelve NAME` requires clean trees. If HEAD equals the stored base,
  restore both trees. Otherwise independently merge the saved index
  and work over HEAD using their base. Report conflict atomically
  if either fails. Keep the shelf in both cases. `discard NAME`
  removes the shelf. Report missing for unknown shelf names.
- `rebase REV` requires clean trees. If REV is already an ancestor
  print unchanged ID. If HEAD is an ancestor, fast forward as in merge.
  Otherwise find the merge base. Walk HEAD's first-parent chain back
  to the base. If the base is not on it or the intervening commits
  include a merge, report nonlinear. Reset to REV and replay those
  commits oldest first as picks with their original messages. Skip
  empty changes. Print `rebased ID applied=A skipped=S` with the new
  HEAD ID. Fail atomically on conflict, including commit and blob counts.
- `squash N MESSAGE` replaces the last N commits on this branch with
  one new snapshot of HEAD and the parent before them. Keep all old
  objects. Require clean trees and at least two nonroot commits to
  combine. Reject too few or too many with range and merges with
  nonlinear. Print commit ID. Allow a net empty change.

## Editing the Index

`hunks PATH` compares index and work by the same alignment as patch.
A hunk is a maximal consecutive group of inserted and deleted lines.
Print one comma-separated item per hunk, in file order, with the form
`N:OLD-REMOVED:NEW+ADDED`. N starts at 1. OLD and NEW count lines
before the change, starting at 0. Report missing if both lack PATH.

`select PATH NUMBERS` stages the hunks specified by a comma-separated
list of distinct valid hunk numbers. Keep index contents elsewhere.
`undo PATH NUMBERS` does the reverse, discarding these changes in work.
Neither command clears a conflict. Report range on an invalid selection
or a result longer than 256 lines. Zero lines means an absent file.

`apply PATH PATCH` applies a patch as printed by patch to the working
file. Require exact full-file context. Inserted and kept lines become
the result. `unapply PATH PATCH` applies in reverse. Use error patch
for malformed patches, error context for mismatched lines or leftover
input. A single hyphen denotes an empty script. Report range on more
than 256 result lines. All errors leave the file unchanged.

## Directory Reports

`churn REV PREFIX N` examines up to N nonroot first-parent commits,
including REV. For each changed path matching the ls prefix rule,
sum the changes against each first parent. Print comma-separated
`path:changes:added:removed` rows, descending by total inserted plus
deleted lines, breaking ties by ascending path. `duplicates REV`
prints each set of identical files as sorted paths joined by =,
omitting single files. Sort groups by first path, separated by commas.

## Offline Transfer

`export REV NAME` writes the ancestors of REV including REV as a
portable bundle to DIR/NAME.bundle. Validate NAME as for references.
A bundle can be copied between directories. `bundle NAME` validates it.
Both commands print `bundle commits=C blobs=B files=F` counting nonroot
commits, distinct blobs and the total path entries in all the snapshots.

`import NAME BRANCH` validates the bundle, appends its history to the
current repository and creates a new branch at the imported tip. Keep
the current branch, index and working tree unchanged. Reject an existing
reference with exists. Intern incoming blobs in bundle ID order. Map
commit 0 to 0. For each remaining source commit in order reuse the
lowest existing ID with the same remapped parents, message and tree,
or append one. Print `import ID commits=C blobs=B` with the local tip
and counts of newly created commits and blobs. Import errors are atomic.
Report missing for an unknown bundle and corrupt for malformed data.

All implementations read and write this ASCII format. One space between
fields and LF after every row, including the last.

```text
REVISION 1
blobs B
blob ID TEXT
...
commits C
commit ID FIRST SECOND MESSAGE F
file PATH BLOB
...
tip ID
check D
```

Write only reachable history. Number commits consecutively from 1 in
ascending original ID order, with implicit root 0. FIRST and SECOND use
bundle IDs. Use -1 for no second parent. A present second parent must
be positive and different from FIRST. Both parents precede their child.
Write one file row per path in ascending path order, with F the count
for that commit. Write distinct blobs in ascending ASCII order by
contents with consecutive IDs from 1. Every blob must be used. All
nonroot commits must be reachable from the tip. D is the same checksum
as digest over the bytes before the check row, starting at zero. Reject
extra rows, invalid names, dangling references and malformed counts.
Reject merge parents where one is an ancestor of the other. A valid
empty bundle has zero commits and blobs and tip 0.

## Path Selection

`find REV RULES` lists matching paths in sorted order, like ls. REV
may also be :work or :index. RULES is a comma-separated list of path
patterns. Start with no matches. For each path the last matching rule
wins. A leading ! removes matches. Match a full path, case sensitively.
Split each pattern at slashes. A segment consisting of ** matches zero
or more whole path segments. Within a segment, * matches any number of
characters and ? matches one. A bracket class like [ab0-9] matches one
character, with inclusive ASCII ranges. A leading ^ complements the
class. Use letters, digits, underscore and period inside classes, with
hyphens only between two endpoints. Outside classes allow the ordinary
path characters including hyphen. Reject empty rules, empty segments,
invalid characters, embedded **, invalid classes or reversed ranges
with error pattern. Validate before scanning, even on empty trees.
Use dynamic programming over segments and characters in the ordinary
version.

`track RULES` stages every matching path in the union of work and index,
including deletions. Clear conflicts on matching paths as for stage.
Print `tracked N` where N counts actual changes to the index.

`tree REV DIR` lists immediate entries of a directory, using * for
the root. Treat DIR as a complete path segment prefix, so dir does not
include dir2. For each file print NAME:BYTES. For each subdirectory
print NAME/:FILES:BYTES counting all descendants. Count text bytes as
for size. A virtual tree can contain both a file and a subdirectory
of the same name. Sort by display name including the slash, then join
with commas. A missing directory returns the empty list.

`conflict PATH` shows the original unresolved triple with
`base=TEXT ours=TEXT theirs=TEXT`, using a colon for an absent version.
`markers PATH` replaces the working copy with conflict markers without
staging or resolving. Its lines in order are OURS, our contents, BASE,
base contents, THEIRS, their contents, END. Omit absent contents.
Reject results above 256 lines with range. Both commands require
an unresolved path and return error missing otherwise.
