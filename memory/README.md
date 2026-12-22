# Managed resource core

Std-only library; no AI state, daemon, TUI, provider, storage or auth dependencies.
Quota counts a Resources vector (bytes/buffers) for each grant across its
domains. Grant is move-only with private fields. Drop
returns capacity to the issuing quota, never logical execution custody.

## Owned backing and safety contract

OwnedBuffer reserves its maximum bytes and one buffer slot before use, allocates
lazily, and exposes only initialized immutable bytes. It has no Clone, mutable
slice, raw-pointer escape, uncharged extraction or infallible growth operation.

```text
New(maximum) -> Reserve(maximum bytes, one slot) -> Empty backing
Append      -> Checked length <= maximum
            -> Existing capacity? -> Copy appended bytes
            -> Need growth?
                 Reserve(max(0, old + new - maximum) bytes, one slot)
                 -> Allocate new -> Copy initialized prefix -> Free old
                 -> Install new -> Release overlap -> Append
Drop        -> Free exact backing layout -> Release primary grant

Quota/allocator refusal -> Keep old pointer, capacity, length, bytes and grant
```

Every allocation uses a validated nonzero Layout::array::<u8>. Every deallocation
uses the exact successful pointer/layout pair once. The empty pointer is non-null
and aligned; only a zero-length slice/copy uses it. Length never exceeds capacity;
uninitialized capacity is not exposed. Safe borrowing excludes overlap between
append input and its exclusively borrowed destination. Send/Sync rely on exclusive
ownership, immutable shared byte access, and synchronized quota state; no callback
or public raw access can mutate the backing concurrently.

The only allocation seam is private; a cfg(test) thread-local one-shot refusal
exercises allocation-error unwind without real process OOM. This is not evidence
of allocator/RSS behavior under OS pressure. No allocator-internal usable-size
measurement is claimed: the contract bounds requested backing layouts plus growth
overlap. Arc/control metadata, error strings, OS allocator overhead and unrelated
allocations are outside this contract.

Reservation acquisition uses try_lock, never waits for another grant, and may
return Contended even below capacity. Drop and snapshot take a short internal
mutex; no IO, allocation, or user callback executes while holding it. Poisoning
fails new acquisition closed while allowing existing grants to return credits.
Peak dimensions are independent high-water marks, not a jointly occurring vector.
Quota denials count reservation failures; invalid buffer layouts, append length
errors and allocator refusals are returned errors, not all quota-denial events.

Tests: cargo test --manifest-path oxv1-memory/Cargo.toml
Lint: cargo clippy --manifest-path oxv1-memory/Cargo.toml --all-targets -- -D warnings

ChargedText now supplies immutable shared UTF-8 ranges and explicit fallible COW.
OwnedList<T> owns an exactly allocated fixed-capacity array; element drop glue
is separated from backing/grant release so a destructor panic cannot return
credits before its allocation is freed. Zero-sized types and empty lists retain
bounded ownership without allocating a zero-sized layout. The JSON arena consumer
lives in sibling oxv1-json, not in the pure quota crate.

This is not finished resource-vector host admission, hierarchical quotas, a fair
waiter scheduler, global memory measurement or persistent execution segments.
