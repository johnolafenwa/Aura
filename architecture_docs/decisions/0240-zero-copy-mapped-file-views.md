# ADR-0240: Zero-Copy Views of Mapped Files

- Status: Accepted
- Date: 2026-12-13

## Context

`fs.Mmap` and `fs.MmapMut` (ADR-0193) read mapped bytes through `get`, which takes one host call a byte, or through `read_slice` and `to_bytes`, which copy and stop at the 256 MiB read cap. `Span[T]` (ADR-0061) is the language's loaned view type, but it covered `list[T]` only. Checkpoint 58 left zero-copy `Span[uint8]` views over a mapping as a compiler-core follow-up, because the view needs a borrow that keeps the mapping open and a span base that reads mapped memory in place.

## Decision

1. **Syntax.** `view part = map[a:b]` over an `fs.Mmap` or `fs.MmapMut` place is a `Span[uint8]` view. A `Span[uint8]` parameter takes `map[a:b]` or `map` itself, as it takes a list. Endpoints, nested views, reborrows and every span operation follow ADR-0061.
2. **Loans.** The view is a shared loan of the mapping place, so the existing loan checker rejects `close()`, `set`, `write_slice`, `flush` and moves while the view is live (`AU3002`). Views of a mapping are shared only: `view mut part = map[a:b]` and a mapping passed to a `mut Span[uint8]` parameter report `AU3004`. A `-> view Span[uint8] from map` result is rejected with `AU2003`, as for any non-list origin.
3. **Representation.** MIR lowers the view's base to a hidden `list[uint8]` made by the host builtin `fs::__aura_mmap_view(handle)`, and the span is a loan of that list with the usual hidden range. Both backends and every `__span_*` member then run unchanged.
4. **External list storage.** The hidden list's elements are a `SharedVec<u8>` that points at the mapped bytes and does not own them. Its holder count lives in an `ExternalStorage` owner, marked by the low bit of the count pointer, which holds an `Arc` of the mapping. The handle always reports itself shared, so generated code reads it in place but every write, growth or `into_vec` copies first, and its drop never frees the bytes. The last handle releases the owner, which may unmap the file.
5. **Close.** `fs::__aura_mmap_close` removes the handle and unmaps at once unless an owner still holds the mapping, which then unmaps when the last view's list is dropped. The checker already keeps a view from outliving `close()`; the owner makes that hold at the memory level too.
6. **Prompt release.** A mapped view gets a MIR loan name of its own, so native ownership releases the hidden list at the view's end rather than at the last use of a later view spelled the same. The interpreter drops the hidden list and its hidden copies at the loan's `EndLoan`, and a hidden list passed straight to a `Span[uint8]` parameter is moved into the call.

## Rationale

Reusing the list base keeps one span implementation across both backends, the verifier and the native fast paths. Making external storage "always shared" reuses the copy-on-write rules every list write already goes through, so no write path can reach read-only pages or reallocate mapped memory. Keeping the mapping alive from the list makes a stray copy of the hidden list memory safe even if a future change let one escape.

## Consequences

- Reading a mapped file of any size costs no copy: a 600 MB file viewed and indexed natively stays at 12 MB resident.
- The interpreter skips scalar lists when it looks for generators to close at function exit, which had walked every byte of such a list.
- Mutable views of an `fs.MmapMut` are not supported; writes go through `set` and `write_slice`.
- The verifier does not model `fs::__aura_mmap_view`, so range checks of mapped views stay runtime checks.
- Checkpoint 75 records the interface.
