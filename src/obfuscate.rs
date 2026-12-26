use std::time::{SystemTime, UNIX_EPOCH};

const DPAPI_PREFIX: &str = "dpapi:v2:";
const LEGACY_PREFIX: &str = "obf:v1:";
const APP_PEPPER: &[u8] = b"HullCityWatcher-CN-1904-Obfuscate-Salt-v1";
const DPAPI_ENTROPY: &[u8] = b"HullCityWatcher-DPAPI-Entropy-v2";

/// Sentinel returned by `/api/config` for any non-empty secret so plaintext is never exposed to UI/XSS.
pub const API_SECRET_MASK: &str = "********";

#[cfg(target_os = "windows")]
mod dpapi {
    use super::DPAPI_ENTROPY;
    use std::ffi::c_void;
    use std::ptr;

    #[repr(C)]
    struct CryptIntegerBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x01;

    #[link(name = "crypt32")]
    unsafe extern "system" {
        fn CryptProtectData(
            p_data_in: *const CryptIntegerBlob,
            sz_data_descr: *const u16,
            p_optional_entropy: *const CryptIntegerBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *mut c_void,
            dw_flags: u32,
            p_data_out: *mut CryptIntegerBlob,
        ) -> i32;

        fn CryptUnprotectData(
            p_data_in: *const CryptIntegerBlob,
            ppsz_data_descr: *mut *mut u16,
            p_optional_entropy: *const CryptIntegerBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *mut c_void,
            dw_flags: u32,
            p_data_out: *mut CryptIntegerBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(h_mem: *mut c_void) -> *mut c_void;
    }

    pub fn protect(plain: &[u8]) -> Option<Vec<u8>> {
        let mut in_buf = plain.to_vec();
        let mut entropy_buf = DPAPI_ENTROPY.to_vec();
        let in_blob = CryptIntegerBlob {
            cb_data: u32::try_from(in_buf.len()).ok()?,
            pb_data: in_buf.as_mut_ptr(),
        };
        let entropy_blob = CryptIntegerBlob {
            cb_data: u32::try_from(entropy_buf.len()).ok()?,
            pb_data: entropy_buf.as_mut_ptr(),
        };
        let mut out_blob = CryptIntegerBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &in_blob,
                ptr::null(),
                &entropy_blob,
                ptr::null_mut(),
                ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 || out_blob.pb_data.is_null() {
            return None;
        }
        let result = unsafe {
            let slice = std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize);
            let vec = slice.to_vec();
            LocalFree(out_blob.pb_data as *mut c_void);
            vec
        };
        Some(result)
    }

    pub fn unprotect(cipher: &[u8]) -> Option<Vec<u8>> {
        let mut in_buf = cipher.to_vec();
        let mut entropy_buf = DPAPI_ENTROPY.to_vec();
        let in_blob = CryptIntegerBlob {
            cb_data: u32::try_from(in_buf.len()).ok()?,
            pb_data: in_buf.as_mut_ptr(),
        };
        let entropy_blob = CryptIntegerBlob {
            cb_data: u32::try_from(entropy_buf.len()).ok()?,
            pb_data: entropy_buf.as_mut_ptr(),
        };
        let mut out_blob = CryptIntegerBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        let ok = unsafe {
            CryptUnprotectData(
                &in_blob,
                ptr::null_mut(),
                &entropy_blob,
                ptr::null_mut(),
                ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 || out_blob.pb_data.is_null() {
            return None;
        }
        let result = unsafe {
            let slice = std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize);
            let vec = slice.to_vec();
            LocalFree(out_blob.pb_data as *mut c_void);
            vec
        };
        Some(result)
    }
}

fn legacy_machine_seed() -> u64 {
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

fn legacy_splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e3779b97f4a7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}

fn legacy_keystream_xor(data: &[u8], nonce: [u8; 8]) -> Vec<u8> {
    let mut st = legacy_machine_seed() ^ u64::from_le_bytes(nonce);
    let mut out = Vec::with_capacity(data.len());
    let mut block = [0u8; 8];
    for (i, &b) in data.iter().enumerate() {
        if i % 8 == 0 {
            block = legacy_splitmix64(&mut st).to_le_bytes();
        }
        out.push(b ^ block[i % 8]);
    }
    out
}

#[cfg(not(target_os = "windows"))]
fn fallback_nonce() -> [u8; 8] {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x1904_2026);
    let pid = std::process::id() as u64;
    let mut st = nanos ^ (pid << 17) ^ 0xa5a5_5a5a_1904_0001;
    legacy_splitmix64(&mut st).to_le_bytes()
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

/// Protect a non-empty secret string using Windows DPAPI (`dpapi:v2:<base64url>`).
/// Legacy `obf:v1:` inputs are transparently re-encrypted to DPAPI when passed through `deobfuscate_secret` + `obfuscate_secret`.
pub fn obfuscate_secret(plain: &str) -> String {
    if plain.is_empty() || plain.starts_with(DPAPI_PREFIX) {
        return plain.to_string();
    }
    let raw_plain = if plain.starts_with(LEGACY_PREFIX) {
        deobfuscate_secret(plain)
    } else {
        plain.to_string()
    };
    if raw_plain.is_empty() {
        return String::new();
    }

    #[cfg(target_os = "windows")]
    {
        if let Some(protected) = dpapi::protect(raw_plain.as_bytes()) {
            return format!("{}{}", DPAPI_PREFIX, b64url_encode(&protected));
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let nonce = fallback_nonce();
        let masked = legacy_keystream_xor(raw_plain.as_bytes(), nonce);
        let mut combined = Vec::with_capacity(8 + masked.len());
        combined.extend_from_slice(&nonce);
        combined.extend_from_slice(&masked);
        return format!("{}{}", LEGACY_PREFIX, b64url_encode(&combined));
    }

    // Fallback on Windows if DPAPI unexpectedly fails
    #[cfg(target_os = "windows")]
    {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x1904_2026);
        let mut st = nanos ^ ((std::process::id() as u64) << 17) ^ 0xa5a5_5a5a_1904_0001;
        let nonce = legacy_splitmix64(&mut st).to_le_bytes();
        let masked = legacy_keystream_xor(raw_plain.as_bytes(), nonce);
        let mut combined = Vec::with_capacity(8 + masked.len());
        combined.extend_from_slice(&nonce);
        combined.extend_from_slice(&masked);
        format!("{}{}", LEGACY_PREFIX, b64url_encode(&combined))
    }
}

/// Unprotect a stored secret value. Supports `dpapi:v2:` and legacy `obf:v1:`, as well as plaintext migration.
pub fn deobfuscate_secret(stored: &str) -> String {
    if let Some(rest) = stored.strip_prefix(DPAPI_PREFIX) {
        #[cfg(target_os = "windows")]
        {
            let Some(raw) = b64url_decode(rest) else {
                return String::new();
            };
            let Some(plain_bytes) = dpapi::unprotect(&raw) else {
                return String::new();
            };
            return String::from_utf8(plain_bytes).unwrap_or_default();
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = rest;
            return String::new();
        }
    }

    if let Some(rest) = stored.strip_prefix(LEGACY_PREFIX) {
        let Some(raw) = b64url_decode(rest) else {
            return String::new();
        };
        if raw.len() < 8 {
            return String::new();
        }
        let mut nonce = [0u8; 8];
        nonce.copy_from_slice(&raw[..8]);
        let plain_bytes = legacy_keystream_xor(&raw[8..], nonce);
        return String::from_utf8(plain_bytes).unwrap_or_default();
    }

    stored.to_string()
}

/// Returns true only when stored using the current strongest format (`dpapi:v2:` on Windows).
pub fn is_obfuscated(s: &str) -> bool {
    #[cfg(target_os = "windows")]
    {
        s.starts_with(DPAPI_PREFIX)
    }
    #[cfg(not(target_os = "windows"))]
    {
        s.starts_with(LEGACY_PREFIX)
    }
}

/// Mask a secret for safe debug output (e.g. `abcd***wxyz`).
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

/// Return a zero-leak placeholder for API responses when a secret is set.
pub fn mask_for_api(plain: &str) -> String {
    if plain.trim().is_empty() {
        String::new()
    } else {
        API_SECRET_MASK.to_string()
    }
}

/// Check whether a submitted value represents an unchanged masked secret.
pub fn is_masked_unchanged(submitted: &str, existing: &str) -> bool {
    let s = submitted.trim();
    if s.is_empty() || existing.is_empty() {
        return false;
    }
    s == API_SECRET_MASK || s == mask_preview(existing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_secret_protection() {
        let secret = "sk-test-secret-value-1234567890";
        let enc = obfuscate_secret(secret);
        assert_ne!(enc, secret);
        assert!(is_obfuscated(&enc));
        assert_eq!(deobfuscate_secret(&enc), secret);
        assert_eq!(obfuscate_secret(""), "");
    }

    #[test]
    fn legacy_obf_v1_still_decodes() {
        let plain = "legacy-password-check";
        let nonce = [1u8, 2, 3, 4, 5, 6, 7, 8];
        let masked = legacy_keystream_xor(plain.as_bytes(), nonce);
        let mut combined = Vec::new();
        combined.extend_from_slice(&nonce);
        combined.extend_from_slice(&masked);
        let legacy = format!("{}{}", LEGACY_PREFIX, b64url_encode(&combined));
        assert_eq!(deobfuscate_secret(&legacy), plain);
    }

    #[test]
    fn api_mask_roundtrip_detection() {
        let existing = "super-secret-token-value";
        let masked = mask_for_api(existing);
        assert_eq!(masked, API_SECRET_MASK);
        assert!(is_masked_unchanged(&masked, existing));
        assert!(!is_masked_unchanged("brand-new-secret", existing));
        assert!(!is_masked_unchanged("", existing));
    }
}
