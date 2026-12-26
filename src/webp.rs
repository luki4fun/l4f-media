//! What the lossy pictures inside a WebP say of their own size, read before one is decoded: the
//! decoder makes room for that size, and only then compares it with the file's.

use crate::{Error, Result};

/// Refuse a file whose inner pictures do not fit its `w` × `h` canvas, or whose frame with alpha
/// is another size than its picture (the decoder reads past the alpha then).
///
/// It looks for the headers wherever they stand instead of following the file's structure, so no
/// file can lead it past one the decoder finds. Pixels that look like such a header by chance have
/// to hit seven fixed bytes in place, once in 2^56 tries: they do not happen.
pub fn check_inner_sizes(b: &[u8], w: u32, h: u32) -> Result<()> {
    for at in 0..b.len() {
        let rest = &b[at..];
        if let Some((iw, ih)) = lossy_size(rest).filter(|_| rest.starts_with(b"VP8 ")) {
            if iw > w || ih > h {
                return Err(lies());
            }
        } else if let Some((frame, picture)) = alpha_frame_sizes(rest) {
            if frame != picture {
                return Err(lies());
            }
        }
    }
    Ok(())
}

fn lies() -> Error {
    Error::Corrupt("a picture inside is another size than the file says".into())
}

/// The size a lossy picture's chunk at the start of `b` gives itself, whatever its name.
fn lossy_size(b: &[u8]) -> Option<(u32, u32)> {
    // Its name, its length, the frame's tag (3), the start code, then 14 bits a side; the two
    // above them are how to stretch it
    if b.get(11..14)? != [0x9d, 0x01, 0x2a] {
        return None;
    }
    let side = |at: usize| {
        Some(u32::from(u16::from_le_bytes([
            *b.get(at)?,
            *b.get(at + 1)?,
        ])))
    };
    Some((side(14)? & 0x3FFF, side(16)? & 0x3FFF))
}

/// The size of the animation's frame at the start of `b`, and of the lossy picture behind its
/// alpha. The decoder never looks at that picture's name, so neither does this.
fn alpha_frame_sizes(b: &[u8]) -> Option<((u32, u32), (u32, u32))> {
    // Its name, its length, its place (6), its size less one (6), its time and flags (4)
    if !b.starts_with(b"ANMF") || b.get(24..28)? != b"ALPH" {
        return None;
    }
    let side = |at: usize| {
        let s = b.get(at..at + 3)?;
        Some(u32::from_le_bytes([s[0], s[1], s[2], 0]) + 1)
    };
    let alpha = u32::from_le_bytes(b.get(28..32)?.try_into().ok()?) as usize;
    let picture = b.get(32usize.checked_add(alpha)?.checked_add(alpha % 2)?..)?;
    Some(((side(14)?, side(17)?), lossy_size(picture)?))
}
