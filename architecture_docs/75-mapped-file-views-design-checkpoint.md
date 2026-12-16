# Checkpoint 75: Zero-Copy Views of Mapped Files

## Interface

`view part = map[a:b]`, `map[a:b]` and `map` as `Span[uint8]` arguments,
where `map` is an `fs.Mmap` or `fs.MmapMut` place (ADR-0240).

- Sema: `sema::mapped_file_type` names the two types. The slice-view arm of
  `Stmt::View` gives the view type `Span[uint8]` and rejects `view mut`
  (`AU3004`). `sema/callables.rs` accepts a mapping for a shared
  `Span[uint8]` parameter and rejects it for `mut Span[uint8]` (`AU3004`).
- MIR: `Lowerer::lend_mapped_bytes` (`mir_spans.rs`) emits
  `fs::__aura_mmap_view(map.handle)` into a hidden `list[uint8]` temporary,
  recorded in `Lowerer::mapped_bytes`, and returns it as the span base for
  `begin_span_view` and `lower_span_argument`. The view's loan gets a fresh
  name (`declare_fresh_binding`); an argument base is passed as `MovePlace`.
- Runtime: `collection_index::ExternalStorage` and `SharedVec::<u8>::external`;
  `fs_host::host_fs_mmap_view` boxes a `MappedBytes` owner holding the
  mapping's `Arc`. `host_fs_mmap_close` leaves a mapping an owner holds.
- Interpreter: `EndLoan` of a loan whose source is a hidden list of external
  bytes removes that list and the hidden copies of it.

## Error Cases

| Case | Result |
| --- | --- |
| `close()`, `set`, `write_slice`, `flush`, move while a view is live | `AU3002` |
| `view mut part = map[a:b]`, mapping to a `mut Span[uint8]` parameter | `AU3004` |
| `-> view Span[uint8] from map` | `AU2003` with help |
| writing through the view | `AU3003` |
| invalid range | `AU4003` when the view is created |
| view of a closed mapping | `AU4005` |

## Scope

Shared views only. Mutable views of `fs.MmapMut` would need the external
storage to report unshared while never growing or freeing, and every write
path to respect that; deferred. The verifier treats the hidden list as an
unmodeled host result.

## Tests

- Run-pass: `fs_mmap_span_views.au` (operations, nested views, arguments,
  1,000 views in a loop, unmapping after the views end on Linux, a
  read-write map viewed before and after `set`, an empty file).
- Run-fail: `fs_mmap_span_out_of_range.au`, `fs_mmap_span_after_close.au`.
- Check-fail: `fs_mmap_span_close_while_viewed.au`,
  `fs_mmap_span_mutable_view.au`, `fs_mmap_span_mutable_argument.au`,
  `fs_mmap_span_write_through_view.au`, `fs_mmap_span_returned_view.au`.
- Runtime unit tests: external `SharedVec` reads, clones, copy-on-write and
  release; `host_fs_mmap_view` in place, after close, empty file.
