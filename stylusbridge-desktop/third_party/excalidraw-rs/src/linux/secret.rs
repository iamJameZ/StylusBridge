//! Secrets that only this user can read back, on this computer: encrypted with a key that
//! the desktop's keyring keeps, or a Mac's keychain.

use aws_lc_rs::aead::{AES_256_GCM, Aad, NONCE_LEN, Nonce, RandomizedNonceKey};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use std::sync::Mutex;

type Key = [u8; 32];

static KNOWN: Mutex<Option<Key>> = Mutex::new(None);

/// Has tests go without the keychain, which would ask the user about each new build of them.
#[cfg(target_os = "macos")]
pub fn without_keychain() {
    KNOWN.lock().expect("not poisoned").get_or_insert_with(rand::random);
}

/// The key in the keyring. `make` puts one there if there's none yet.
fn key(make: bool) -> Option<Key> {
    let mut known = KNOWN.lock().ok()?;
    if known.is_none() {
        *known = ask_keyring(make).ok().flatten();
    }
    *known
}

#[cfg(target_os = "macos")]
fn ask_keyring(make: bool) -> Result<Option<Key>, security_framework::base::Error> {
    ask_keychain("Excalidraw RS", make)
}

#[cfg(target_os = "macos")]
fn ask_keychain(name: &str, make: bool) -> Result<Option<Key>, security_framework::base::Error> {
    use security_framework::passwords::{get_generic_password, set_generic_password};
    const NOT_FOUND: i32 = -25300;
    match get_generic_password(name, "saved keys") {
        Ok(k) => Ok(k.try_into().ok()),
        // not when the user said no: what's encrypted with the old one would be lost
        Err(e) if make && e.code() == NOT_FOUND => {
            let new: Key = rand::random();
            set_generic_password(name, "saved keys", &new)?;
            Ok(Some(new))
        }
        Err(e) => Err(e),
    }
}

#[cfg(target_os = "linux")]
fn ask_keyring(make: bool) -> Result<Option<Key>, secret_service::Error> {
    use secret_service::{EncryptionType, blocking::SecretService};
    use std::collections::HashMap;
    let about = HashMap::from([("application", "excalidraw-rs"), ("use", "saved keys")]);
    let service = SecretService::connect(EncryptionType::Dh)?;
    let found = service.search_items(about.clone())?;
    let item = match (found.unlocked.into_iter().next(), found.locked.into_iter().next()) {
        (Some(i), _) => Some(i),
        (None, Some(i)) => {
            // the desktop asks for the password
            i.unlock()?;
            Some(i)
        }
        _ => None,
    };
    if let Some(i) = item {
        return Ok(i.get_secret()?.try_into().ok());
    }
    if !make {
        return Ok(None);
    }
    let new: Key = rand::random();
    let place = service.get_default_collection()?;
    if place.is_locked()? {
        place.unlock()?;
    }
    place.create_item("Excalidraw RS", about, &new, true, "application/octet-stream")?;
    Ok(Some(new))
}

fn encrypt(key: &Key, s: &str) -> Option<String> {
    let key = RandomizedNonceKey::new(&AES_256_GCM, key).ok()?;
    let mut data = s.as_bytes().to_vec();
    let nonce = key.seal_in_place_append_tag(Aad::empty(), &mut data).ok()?;
    Some(STANDARD.encode([&nonce.as_ref()[..], &data].concat()))
}

fn decrypt(key: &Key, s: &str) -> Option<String> {
    let all = STANDARD.decode(s).ok()?;
    let (nonce, data) = all.split_at_checked(NONCE_LEN)?;
    let key = RandomizedNonceKey::new(&AES_256_GCM, key).ok()?;
    let mut data = data.to_vec();
    let plain = key.open_in_place(Nonce::try_assume_unique_for_key(nonce).ok()?, Aad::empty(), &mut data).ok()?;
    String::from_utf8(plain.to_vec()).ok()
}

pub fn lock(s: &str) -> Option<String> {
    encrypt(&key(true)?, s)
}

pub fn unlock(s: &str) -> Option<String> {
    decrypt(&key(false)?, s)
}

/// Uses the real one, under another name. Only when asked to.
#[cfg(target_os = "macos")]
#[test]
#[ignore]
fn the_keychain_keeps_the_key() {
    let name = "Excalidraw RS test";
    let _ = security_framework::passwords::delete_generic_password(name, "saved keys");
    assert!(ask_keychain(name, false).is_err());
    let key = ask_keychain(name, true).unwrap();
    assert!(key.is_some());
    assert_eq!(ask_keychain(name, false).unwrap(), key);
    assert_eq!(ask_keychain(name, true).unwrap(), key);
    security_framework::passwords::delete_generic_password(name, "saved keys").unwrap();
}

#[test]
fn secrets_come_back() {
    let key = rand::random();
    let locked = encrypt(&key, "sk-test").unwrap();
    assert!(!locked.contains("sk-test") && !STANDARD.decode(&locked).unwrap().windows(7).any(|w| w == b"sk-test"));
    assert_eq!(decrypt(&key, &locked).as_deref(), Some("sk-test"));
    assert_ne!(encrypt(&key, "sk-test"), Some(locked.clone()));
    assert_eq!(decrypt(&rand::random(), &locked), None);
    for s in ["bm9uc2Vuc2U=", "", "?"] {
        assert_eq!(decrypt(&key, s), None);
    }
}
