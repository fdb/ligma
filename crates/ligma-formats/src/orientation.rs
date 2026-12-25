//! Which way up a photo goes. Cameras store the sensor's pixels as they are
//! and note the turn in the file, which browsers follow and PDF ignores.

/// The Exif orientation of a JPEG, 1 to 8, where 1 is upright.
pub fn exif_orientation(jpeg: &[u8]) -> u8 {
    find(jpeg).filter(|o| (1..=8).contains(o)).unwrap_or(1) as u8
}

fn find(jpeg: &[u8]) -> Option<u16> {
    let mut at = 2; // past the start marker
    loop {
        let head = jpeg.get(at..at + 4)?;
        if head[0] != 0xFF || head[1] == 0xDA {
            return None; // the picture itself starts here
        }
        let len = usize::from(u16::from_be_bytes([head[2], head[3]]));
        let body = jpeg.get(at + 4..at + 2 + len)?;
        if let (0xE1, Some(tiff)) = (head[1], body.strip_prefix(b"Exif\0\0")) {
            return in_tiff(tiff);
        }
        at += 2 + len;
    }
}

fn in_tiff(tiff: &[u8]) -> Option<u16> {
    let big = match tiff.get(..2)? {
        b"MM" => true,
        b"II" => false,
        _ => return None,
    };
    let short = |at: usize| {
        let b: [u8; 2] = tiff.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if big { u16::from_be_bytes(b) } else { u16::from_le_bytes(b) })
    };
    let long = |at: usize| {
        let b: [u8; 4] = tiff.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if big { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) })
    };
    let dir = long(4)? as usize;
    let count = usize::from(short(dir)?);
    (0..count).map(|i| dir + 2 + i * 12).find(|&e| short(e) == Some(0x0112)).and_then(|e| short(e + 8))
}

/// Maps the stored picture's unit square onto the upright one's.
pub fn upright(orientation: u8) -> [f64; 6] {
    match orientation {
        2 => [-1.0, 0.0, 0.0, 1.0, 1.0, 0.0],
        3 => [-1.0, 0.0, 0.0, -1.0, 1.0, 1.0],
        4 => [1.0, 0.0, 0.0, -1.0, 0.0, 1.0],
        5 => [0.0, 1.0, 1.0, 0.0, 0.0, 0.0],
        6 => [0.0, 1.0, -1.0, 0.0, 1.0, 0.0],
        7 => [0.0, -1.0, -1.0, 0.0, 1.0, 1.0],
        8 => [0.0, -1.0, 1.0, 0.0, 0.0, 1.0],
        _ => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
    }
}

/// A one-entry Exif block, for tests.
#[doc(hidden)]
pub fn with_orientation(jpeg: &[u8], orientation: u8) -> Vec<u8> {
    let mut out = jpeg[..2].to_vec();
    out.extend([0xFF, 0xE1, 0, 34]);
    out.extend(b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0");
    out.extend([orientation, 0, 0, 0, 0, 0, 0]);
    out.extend(&jpeg[2..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_turn_a_camera_noted() {
        let plain = [0xFF, 0xD8, 0xFF, 0xDA, 0, 2];
        assert_eq!(exif_orientation(&plain), 1);
        for o in 1..=8 {
            assert_eq!(exif_orientation(&with_orientation(&plain, o)), o);
        }
        assert_eq!(exif_orientation(&with_orientation(&plain, 9)), 1);
    }

    #[test]
    fn a_cut_off_file_counts_as_upright() {
        let whole = with_orientation(&[0xFF, 0xD8], 6);
        for end in 0..whole.len() - 6 {
            assert_eq!(exif_orientation(&whole[..end]), 1, "{end} bytes");
        }
    }
}
