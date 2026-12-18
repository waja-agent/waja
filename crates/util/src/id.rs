const ALPHABET: &[u8; 36] = b"abcdefghijklmnopqrstuvwxyz0123456789";

fn fill(buf: &mut [u8]) {
    getrandom::fill(buf).expect("system randomness is available");
}

/// `len` random characters from `[a-z0-9]`.
pub fn random_id(len: usize) -> String {
    let mut out = String::with_capacity(len);
    let mut buf = [0u8; 32];
    while out.len() < len {
        fill(&mut buf);
        for &b in &buf {
            // 252 = 7 * 36: reject the tail so every letter is equally likely.
            if b < 252 && out.len() < len {
                out.push(ALPHABET[usize::from(b) % 36] as char);
            }
        }
    }
    out
}

/// `bytes` random bytes as lowercase hex.
pub fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    fill(&mut buf);
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

/// A random number in `[0, 1)`, every one of 2^53 steps equally likely.
pub fn random_fraction() -> f64 {
    let mut buf = [0u8; 8];
    fill(&mut buf);
    (u64::from_le_bytes(buf) >> 11) as f64 / (1u64 << 53) as f64
}
