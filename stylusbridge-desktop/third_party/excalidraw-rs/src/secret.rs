//! Secrets that only this Windows user can read back, on this computer.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};

fn convert(data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    use std::ptr::{null, null_mut};
    let input = CRYPT_INTEGER_BLOB { cbData: data.len().try_into().ok()?, pbData: data.as_ptr().cast_mut() };
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    // SAFETY: the input outlives the call, which only reads it. The output is allocated by Windows,
    // copied, and given back once.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(&input, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        } else {
            CryptUnprotectData(&input, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        };
        if ok == 0 || output.pbData.is_null() {
            return None;
        }
        let out = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Some(out)
    }
}

pub fn lock(s: &str) -> Option<String> {
    convert(s.as_bytes(), true).map(|b| STANDARD.encode(b))
}

pub fn unlock(s: &str) -> Option<String> {
    String::from_utf8(convert(&STANDARD.decode(s).ok()?, false)?).ok()
}

#[test]
fn secrets_come_back() {
    let locked = lock("sk-test").unwrap();
    assert!(!locked.contains("sk-test") && !STANDARD.decode(&locked).unwrap().windows(7).any(|w| w == b"sk-test"));
    assert_eq!(unlock(&locked).as_deref(), Some("sk-test"));
    assert_eq!(unlock("bm9uc2Vuc2U="), None);
}
