# image-webp 0.2.5 and two fixes

`image-webp/` is the crate as crates.io has it (0.2.5, 2026-12-02) plus two changes proposed there
and unmerged so far. Nothing else in it is ours.

- https://github.com/image-rs/image-webp/pull/213: the Huffman tables of a lossless picture count
  against `set_memory_limit`. Without it a WebP of 4 MB that shows 1 x 1 pixels makes the decoder
  hold 650 MB (issue #197). Test: `tests/memory.rs`.
- https://github.com/image-rs/image-webp/pull/242: a cleared frame takes only its own area along.
  0.2.5 cleared the whole canvas when the next frame was a full one, so the background of many
  animations was gone (issue #225). Test: `a_cleared_webp_frame_takes_only_its_own_area_along`.

Take the next release in which both tests pass and delete this folder. Until then nobody is told
about advisories for it: cargo-deny knows crates by their registry. VoIPC's nightly job
`image-webp-copy` says when a newer release is out.
