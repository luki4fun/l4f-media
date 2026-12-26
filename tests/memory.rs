//! What a small file may make the sanitizer hold: a picture's budget is counted from the size
//! its header says, so nothing in the file may cost memory that size does not show.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use l4f_media::{probe, sanitize, Error, Profile};

/// The system's allocator, keeping the most that was held at once.
struct Peak;

static HELD: AtomicUsize = AtomicUsize::new(0);
static MOST: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call goes to `System` as it came; only counters are added.
unsafe impl GlobalAlloc for Peak {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        MOST.fetch_max(HELD.fetch_add(l.size(), Relaxed) + l.size(), Relaxed);
        // SAFETY: the caller's own promise about `l`
        unsafe { System.alloc(l) }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        MOST.fetch_max(HELD.fetch_add(l.size(), Relaxed) + l.size(), Relaxed);
        // SAFETY: the caller's own promise about `l`
        unsafe { System.alloc_zeroed(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        HELD.fetch_sub(l.size(), Relaxed);
        // SAFETY: `p` came from `System` with this layout
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static PEAK: Peak = Peak;

/// The most `f` held at once, in MiB, beside what was held before it.
fn most<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let before = HELD.load(Relaxed);
    MOST.store(before, Relaxed);
    let out = f();
    (out, (MOST.load(Relaxed) - before) >> 20)
}

fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = [kind, &(data.len() as u32).to_le_bytes()[..], data].concat();
    if data.len() % 2 == 1 {
        out.push(0);
    }
    out
}

/// A WebP with a 1 × 1 canvas around `chunks`.
fn webp_1x1(flags: u8, chunks: &[Vec<u8>]) -> Vec<u8> {
    let canvas = [flags, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let body = [b"WEBP".to_vec(), chunk(b"VP8X", &canvas), chunks.concat()].concat();
    chunk(b"RIFF", &body)
}

/// A lossy picture of the largest size its header can say, and next to nothing in it.
fn vp8_16383() -> Vec<u8> {
    let first_part = 200_000u32;
    // A key frame, shown, its first partition `first_part` bytes
    let tag = (1 << 4) | (first_part << 5);
    let mut data = tag.to_le_bytes()[..3].to_vec();
    data.extend([0x9d, 0x01, 0x2a, 0xff, 0x3f, 0xff, 0x3f]);
    data.resize(10 + first_part as usize + 100_000, 0);
    chunk(b"VP8 ", &data)
}

/// An animation's frame of 1 × 1 holding `chunks`.
fn anmf_1x1(chunks: &[Vec<u8>]) -> Vec<u8> {
    let head = [0u8; 16];
    chunk(b"ANMF", &[head.to_vec(), chunks.concat()].concat())
}

fn png_1x1_with_profile(inflated: usize) -> Vec<u8> {
    let mut plain = Vec::new();
    let mut e = png::Encoder::new(&mut plain, 1, 1);
    e.set_color(png::ColorType::Rgb);
    e.write_header()
        .unwrap()
        .write_image_data(&[1, 2, 3])
        .unwrap();
    let mut body = b"iCCPp\0\0".to_vec();
    body.extend(miniz_oxide::deflate::compress_to_vec_zlib(
        &vec![0; inflated],
        9,
    ));
    let crc = crc32(&body);
    let len = (body.len() - 4) as u32;
    // The signature (8) and IHDR (4 + 4 + 13 + 4), then the profile
    [
        &plain[..33],
        &len.to_be_bytes(),
        &body,
        &crc.to_be_bytes(),
        &plain[33..],
    ]
    .concat()
}

fn crc32(b: &[u8]) -> u32 {
    !b.iter().fold(!0u32, |mut c, &x| {
        c ^= u32::from(x);
        for _ in 0..8 {
            c = (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg());
        }
        c
    })
}

/// Writes bits least significant first, as the VP8L bitstream reads them.
#[derive(Default)]
struct BitWriter {
    bytes: Vec<u8>,
    len: usize,
}

impl BitWriter {
    fn push(&mut self, value: u32, count: u32) {
        for bit in 0..count {
            if self.len.is_multiple_of(8) {
                self.bytes.push(0);
            }
            if (value >> bit) & 1 == 1 {
                *self.bytes.last_mut().unwrap() |= 1 << (self.len % 8);
            }
            self.len += 1;
        }
    }

    /// Writes a Huffman code, most significant bit first.
    fn push_code(&mut self, code: u32, length: u32) {
        for bit in (0..length).rev() {
            self.push((code >> bit) & 1, 1);
        }
    }
}

/// A 1x1 lossless image whose entropy image names group `groups - 1`, so the decoder reads
/// `groups` groups of five Huffman codes. Each code has the lengths 1 to 10 and 10 again: about
/// 12 bytes in the file and a 1024-entry table in memory.
fn lossless_image_with_huffman_groups(groups: u32) -> Vec<u8> {
    let mut bits = BitWriter::default();
    bits.push(0x2F, 8); // signature
    bits.push(0, 14); // width - 1
    bits.push(0, 14); // height - 1
    bits.push(0, 1); // alpha_is_used
    bits.push(0, 3); // version
    bits.push(0, 1); // no transform
    bits.push(0, 1); // no color cache
    bits.push(1, 1); // meta Huffman codes
    bits.push(0, 3); // 4x4 blocks
                     // The entropy image, one pixel: no color cache, then single-symbol simple codes for green
                     // and red (the group index) and for blue, alpha and distance.
    bits.push(0, 1);
    for symbol in [(groups - 1) & 0xFF, (groups - 1) >> 8] {
        bits.push(1, 1); // simple
        bits.push(0, 1); // one symbol
        bits.push(1, 1); // 8 bits
        bits.push(symbol, 8);
    }
    for _ in 0..3 {
        bits.push(0b0001, 4); // simple, one symbol, 1-bit symbol 0
    }
    // The code length code: lengths 1 to 6 coded in 3 bits, 7 to 10 in 4 (a complete code),
    // given in `CODE_LENGTH_CODE_ORDER` up to symbol 10.
    let order = [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10];
    let code_length = |symbol: u32| match symbol {
        1..=6 => 3,
        7..=10 => 4,
        _ => 0,
    };
    // Canonical codes: lengths 1 to 6 are 0b000 to 0b101, 7 to 10 are 0b1100 to 0b1111.
    let code = |length: u32| {
        if length <= 6 {
            (length - 1, 3)
        } else {
            (0b1100 + length - 7, 4)
        }
    };
    let lengths = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 10];
    for _ in 0..groups * 5 {
        bits.push(0, 1); // normal code
        bits.push(order.len() as u32 - 4, 4);
        for symbol in order {
            bits.push(code_length(symbol), 3);
        }
        bits.push(1, 1); // max_symbol follows
        bits.push(1, 3); // in 4 bits
        bits.push(lengths.len() as u32 - 2, 4);
        for length in lengths {
            let (value, length) = code(length);
            bits.push_code(value, length);
        }
    }
    bits.push(0, 8); // the pixel: symbol 0 in each code

    let vp8l = bits.bytes;
    let mut bytes = b"RIFF".to_vec();
    let riff_size = 4 + 8 + vp8l.len() + vp8l.len() % 2;
    bytes.extend((riff_size as u32).to_le_bytes());
    bytes.extend(b"WEBPVP8L");
    bytes.extend((vp8l.len() as u32).to_le_bytes());
    bytes.extend(&vp8l);
    if vp8l.len() % 2 == 1 {
        bytes.push(0);
    }
    bytes
}

/// One test, so nothing else allocates while it counts.
#[test]
fn a_small_file_holds_no_more_than_its_header_says() {
    let alpha = chunk(b"ALPH", &[0, 0]);
    let hidden = [
        ("a still", webp_1x1(0, &[vp8_16383()])),
        (
            "a still with alpha",
            webp_1x1(0x10, &[alpha.clone(), vp8_16383()]),
        ),
        (
            "a frame",
            webp_1x1(0x02, &[chunk(b"ANIM", &[0; 6]), anmf_1x1(&[vp8_16383()])]),
        ),
        (
            "a frame with alpha",
            webp_1x1(
                0x12,
                &[chunk(b"ANIM", &[0; 6]), anmf_1x1(&[alpha, vp8_16383()])],
            ),
        ),
    ];
    for (what, file) in &hidden {
        assert_eq!(probe(file), Some((1, 1)), "{what}: what its header says");
        let (out, mib) = most(|| sanitize(file, Profile::Photo));
        assert!(mib < 8, "{what} of 16383 x 16383 held {mib} MiB");
        assert!(matches!(out, Err(Error::Corrupt(_))), "{what}");
    }

    // 1 x 1, and 65536 groups of tables to read it with (image-webp issue #197): they come one by
    // one, so what holds is a limit on them, far over what a real picture has
    let file = lossless_image_with_huffman_groups(65536);
    assert!(file.len() < 4 << 20, "the file itself is small");
    let (out, mib) = most(|| sanitize(&file, Profile::Photo));
    assert!(mib < 72, "the tables of 1 x 1 held {mib} MiB");
    assert!(matches!(out, Err(Error::Corrupt(_))));
    let file = lossless_image_with_huffman_groups(16);
    assert_eq!(
        sanitize(&file, Profile::Photo).map(|c| (c.w, c.h)),
        Ok((1, 1))
    );

    let png = png_1x1_with_profile(60 << 20);
    assert!(png.len() < 100_000, "the file itself is small");
    let (size, mib) = most(|| probe(&png));
    assert_eq!(size, Some((1, 1)));
    assert!(mib < 8, "a header's probe held {mib} MiB");
    let (out, mib) = most(|| sanitize(&png, Profile::Photo));
    assert_eq!(out.map(|c| (c.w, c.h)), Ok((1, 1)));
    assert!(mib < 8, "a colour profile held {mib} MiB");
}
