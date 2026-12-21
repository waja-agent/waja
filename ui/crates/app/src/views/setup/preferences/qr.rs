//! Model 2, version 5-L, byte mode. One block and one fixed mask keep the
//! encoder small. Invitation links are ASCII and never leave the desktop to render.
use rune::{Color, El, Shape, canvas};

const SIZE: usize = 37;
const DATA: usize = 108;
const ECC: usize = 26;

fn multiply(mut x: u8, mut y: u8) -> u8 {
    let mut product = 0;
    while y != 0 {
        if y & 1 != 0 {
            product ^= x;
        }
        x = (x << 1) ^ if x & 128 != 0 { 0x1d } else { 0 };
        y >>= 1;
    }
    product
}

fn block(link: &[u8]) -> [u8; DATA + ECC] {
    // Four mode bits, eight length bits, bytes, four terminator bits.
    let mut words = [0; DATA + ECC];
    words[0] = 0x40 | (link.len() >> 4) as u8;
    words[1] = (link.len() as u8) << 4;
    for (i, byte) in link.iter().enumerate() {
        words[i + 1] |= byte >> 4;
        words[i + 2] = byte << 4;
    }
    for (i, slot) in words[link.len() + 2..DATA].iter_mut().enumerate() {
        *slot = [0xec, 0x11][i % 2];
    }
    // Reed–Solomon generator and remainder in the QR field.
    let mut generator = [0; ECC + 1];
    generator[0] = 1;
    let mut root = 1;
    for i in 1..=ECC {
        for j in (1..=i).rev() {
            generator[j] ^= multiply(generator[j - 1], root);
        }
        root = multiply(root, 2);
    }
    for i in 0..DATA {
        let factor = words[i] ^ words[DATA];
        words[DATA..].rotate_left(1);
        words[DATA + ECC - 1] = 0;
        for j in 0..ECC {
            words[DATA + j] ^= multiply(generator[j + 1], factor);
        }
    }
    words
}

fn matrix(link: &str) -> Option<[[bool; SIZE]; SIZE]> {
    if link.len() > DATA - 2 || !link.is_ascii() {
        return None;
    }
    let words = block(link.as_bytes());
    let mut cells = [[false; SIZE]; SIZE];
    let mut fixed = cells;
    let mut set = |x: usize, y: usize, dark: bool| {
        cells[y][x] = dark;
        fixed[y][x] = true;
    };
    for i in 0..SIZE {
        set(6, i, i % 2 == 0);
        set(i, 6, i % 2 == 0);
    }
    for (cx, cy) in [(3, 3), (33, 3), (3, 33), (30, 30)] {
        let alignment = cx == 30;
        for y in 0..SIZE {
            for x in 0..SIZE {
                let d = x.abs_diff(cx).max(y.abs_diff(cy));
                if alignment && d <= 2 {
                    set(x, y, d != 1);
                } else if !alignment && d <= 4 {
                    set(x, y, d != 2 && d != 4);
                }
            }
        }
    }
    // Two copies of the level L / mask 0 format bits.
    for i in 0..15 {
        let dark = 0x77c4 & (1 << i) != 0;
        if i < 8 {
            set(8, i + usize::from(i >= 6), dark);
            set(SIZE - 1 - i, 8, dark);
        } else {
            set(if i == 8 { 7 } else { 14 - i }, 8, dark);
            set(8, SIZE - 15 + i, dark);
        }
    }
    set(8, SIZE - 8, true);
    let mut bit = 0;
    let mut right = SIZE - 1;
    let mut up = true;
    while right > 0 {
        if right == 6 {
            right -= 1;
        }
        for i in 0..SIZE {
            let y = if up { SIZE - 1 - i } else { i };
            for x in [right, right - 1] {
                if !fixed[y][x] {
                    let byte = words.get(bit / 8).copied().unwrap_or(0);
                    cells[y][x] = (byte & (128 >> (bit % 8)) != 0) ^ ((x + y) % 2 == 0);
                    bit += 1;
                }
            }
        }
        up = !up;
        right = right.saturating_sub(2);
    }
    debug_assert_eq!(bit, words.len() * 8 + 7);
    Some(cells)
}

pub(super) fn code(link: &str, scale: f32) -> Option<El> {
    let side = (SIZE + 8) as f32 * scale;
    let mut shape = Shape::new().rounded_rect([0., 0., side, side], 10., Color::srgb(0xffffff));
    for (y, row) in matrix(link)?.iter().enumerate() {
        let mut x = 0;
        while x < SIZE {
            let start = x;
            while x < SIZE && row[x] {
                x += 1;
            }
            if x > start {
                shape = shape.rect(
                    [
                        (start + 4) as f32 * scale,
                        (y + 4) as f32 * scale,
                        (x - start) as f32 * scale,
                        scale,
                    ],
                    Color::srgb(0x090d1c),
                );
            }
            x += 1;
        }
    }
    Some(canvas(shape).size(side, side).key("pair-qr").a11y_hidden())
}

#[cfg(test)]
mod tests {
    use super::matrix;

    #[test]
    fn matches_the_invitation_decoded_from_light_and_dark_screens() {
        // Each row of the symbol verified by Core Image, most significant module first.
        let rows = matrix("http://192.0.2.10:52460/#0123456789abcdef0123456789abcdef")
            .unwrap()
            .map(|row| row.into_iter().fold(0u64, |bits, dark| (bits << 1) | u64::from(dark)));
        assert_eq!(
            rows,
            [
                0x1fc444b37f,
                0x104888a641,
                0x175222125d,
                0x174999535d,
                0x1749997b5d,
                0x104777bb41,
                0x1fd555557f,
                0x1222db00,
                0x1df1118cc4,
                0x1ba3bb8467,
                0x3d777d5c9,
                0x1105dd9f3b,
                0x47a668860,
                0x1d86668865,
                0xff088c459,
                0x111a22fcea,
                0x144d118869,
                0x1003bb8869,
                0xce3771dff,
                0x163dddb8aa,
                0x1dde66886b,
                0x1b9a66886d,
                0x1858880ccf,
                0x1e8622ceda,
                0x84d11884b,
                0x18bbb8869,
                0x11e7779143,
                0x82ddd8aaa,
                0x154e6649f0,
                0x1a660917,
                0x1fdc888353,
                0x1052222f18,
                0x175d1109f8,
                0x1747bb8999,
                0x1757775915,
                0x1059ddeb7a,
                0x1fd2664da3,
            ]
        );
        assert!(matrix(&"x".repeat(106)).is_some());
        assert!(matrix(&"x".repeat(107)).is_none());
    }
}
