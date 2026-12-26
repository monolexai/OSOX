# Bounded native WebP decoder

Upstream: `image-webp 0.2.4`, <https://github.com/image-rs/image-webp>.
Downloaded crate SHA-256:
`525e9ff3e1a4be2fbea1fdf0e98686a6d98b4d8f937e1bf7402245af1909e8c3`.
The original MIT and Apache-2.0 licenses and `Cargo.toml.orig` are retained.
`UPSTREAM-SHA256.json` records the original source file hashes. The native Rust
implementation is used directly by `ox-ai`; a workspace-only Cargo patch is
insufficient because downstream Git consumers must inherit the bounded codec.

## Changes

- `budget.rs`, `lib.rs`: shared cumulative allocation budget, charged before
  fallible exact reservations. No refunds during one decode: this accounts for
  overlapping buffers and repeated allocation work conservatively.
- `decoder.rs`: pass one budget through still-image and first-animation-frame
  decoding, RGBA/RGB scratch, alpha and canvas. Metadata reads have separate
  limits. Header chunk bookkeeping reserves its maximum thirteen entries
  fallibly. Fix legal16384-pixel VP8L dimension parsing and reject ANMF alpha
  frames whose opaque bitstream kind/dimensions do not match.
- `extended.rs`: account alpha-decompression RGBA and green-channel buffers.
- `lossless.rs`: account caches, transforms, metadata image/map, code lengths
  and full Huffman group storage before parsing groups. A one-pixel entropy
  image can select65536 groups; input-byte or pixel limits alone are insufficient.
- `huffman.rs`: account decoding trees/tables, reject growth beyond reserved
  nodes, validate code lengths before indexing the histogram.
- `lossless_transform.rs`: replace palette/expanded-lookup/row allocations with
  bounded stack arrays (at most32KiB row scratch plus8KiB lookup).
- `vp8.rs`: budget planes, borders, macroblocks and all partitions; bounded
  reads for the final partition, including each replacement buffer; reuse
  borders and keep fixed probability tables inline.
- `vp8_arithmetic_decoder.rs`: retain accounted vectors instead of an
  unaccounted `into_boxed_slice` shrink-copy allocation.

## Admission and limits

The caller validates the complete RIFF chunk hierarchy before decoding:
4MiB source bytes,32768 maximum axis,32M pixels, matching canvas/bitstream/frame
dimensions and bounded chunk lengths. EXIF orientation is parsed from a
borrowed chunk with no metadata allocation. Only a transform invokes decoding;
fitting images retain their exact original bytes. Animated transforms select
the composited first frame.

One decode receives128MiB of cumulative requested vector storage. Its
caller-owned output raster is independently limited to128MiB. Fixed decoder
state, the small header map, stack scratch, allocator bookkeeping, original
compressed bytes, normalization/encoding buffers and the rest of the runtime
are separate. This is not a128MiB total-process or total-heap claim. The budget
does not refund freed vectors and may reject an image whose peak live storage
would be lower. Native codec stages remain finite under the source/pixel limits;
cancellation is observed between stages by the existing owned worker.

## Regression coverage

Synthetic entropy group amplification and tiny implicit/simple Huffman table
budgets, VP8 large-canvas and declared-partition allocations, infinite/fragmented
last partitions, actual lossy/lossless/alpha/animated-first-frame transforms,
EXIF identity/rotation and geometry, malformed chunks/bitstreams, cancellation
followed by successful retry. Root task receipts record actual Cargo results.
