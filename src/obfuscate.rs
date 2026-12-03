use std::time::{SystemTime, UNIX_EPOCH};

const PREFIX: &str = "obf:v1:";
const APP_PEPPER: &[u8] = b"HullCityWatcher-CN-1904-Obfuscate-Salt-v1";

fn machine_seed() -> u64 {
    let comp = std::env::var("COMPUTERNAME").unwrap_or_default();
    let user = std::env::var("USERNAME").unwrap_or_default();
    let mut h: u64 = 0xcbf29ce484222325;
    for b in comp
        .as_bytes()
        .iter()
        .chain(b":")
        .chain(user.as_bytes())
        .chain(b":")
        .chain(APP_PEPPER)
    {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e3779b97f4a7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}

fn make_nonce() -> [u8; 8] {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x1904_2026);
    let pid = std::process::id() as u64;
    let mut st = nanos ^ (pid << 17) ^ 0xa5a5_5a5a_1904_0001;
    splitmix64(&mut st).to_le_bytes()
}

fn keystream_xor(data: &[u8], nonce: [u8; 8]) -> Vec<u8> {
    let mut st = machine_seed() ^ u64::from_le_bytes(nonce);
    let mut out = Vec::with_capacity(data.len());
    let mut block = [0u8; 8];
    for (i, &b) in data.iter().enumerate() {
        if i % 8 == 0 {
            block = splitmix64(&mut st).to_le_bytes();
        }
        out.push(b ^ block[i % 8]);
    }
    out
}

fn b64url_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity((input.len() + 2) / 3 * 4);
    let mut i = 0;
    while i < input.len() {
        let b0 = input[i] as u32;
        let b1 = if i + 1 < input.len() { input[i + 1] as u32 } else { 0 };
        let b2 = if i + 2 < input.len() { input[i + 2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if i + 1 < input.len() {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        }
        if i + 2 < input.len() {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        }
        i += 3;
    }
    out
}

fn b64url_decode(input: &str) -> Option<Vec<u8>> {
    let mut vals = Vec::with_capacity(input.len());
    for ch in input.bytes() {
        let v = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            b'=' => continue,
            _ => return None,
        };
        vals.push(v);
    }
    let mut out = Vec::with_capacity(vals.len() * 3 / 4);
    let mut i = 0;
    while i + 1 < vals.len() {
        let v0 = vals[i] as u32;
        let v1 = vals[i + 1] as u32;
        out.push(((v0 << 2) | (v1 >> 4)) as u8);
        if i + 2 < vals.len() {
            let v2 = vals[i + 2] as u32;
            out.push((((v1 & 0x0f) << 4) | (v2 >> 2)) as u8);
            if i + 3 < vals.len() {
                let v3 = vals[i + 3] as u32;
                out.push((((v2 & 0x03) << 6) | v3) as u8);
            }
        }
        i += 4;
    }
    Some(out)
}

/// Obfuscate a non-empty secret string into `obf:v1:<base64url(nonce || xor_bytes)>`.
pub fn obfuscate_secret(plain: &str) -> String {
    if plain.is_empty() || plain.starts_with(PREFIX) {
        return plain.to_string();
    }
    let nonce = make_nonce();
    let masked = keystream_xor(plain.as_bytes(), nonce);
    let mut combined = Vec::with_capacity(8 + masked.len());
    combined.extend_from_slice(&nonce);
    combined.extend_from_slice(&masked);
    format!("{}{}", PREFIX, b64url_encode(&combined))
}

/// De-obfuscate a stored value. Plaintext legacy values are returned unchanged.
pub fn deobfuscate_secret(stored: &str) -> String {
    let Some(rest) = stored.strip_prefix(PREFIX) else {
        return stored.to_string();
    };
    let Some(raw) = b64url_decode(rest) else {
        return String::new();
    };
    if raw.len() < 8 {
        return String::new();
    }
    let mut nonce = [0u8; 8];
    nonce.copy_from_slice(&raw[..8]);
    let plain_bytes = keystream_xor(&raw[8..], nonce);
    String::from_utf8(plain_bytes).unwrap_or_default()
}

pub fn is_obfuscated(s: &str) -> bool {
    s.starts_with(PREFIX)
}

/// Mask a secret for safe debug output (e.g. `hc_m***8340`).
pub fn mask_preview(plain: &str) -> String {
    let trimmed = plain.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return "****".to_string();
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{}***{}", head, tail)
}
