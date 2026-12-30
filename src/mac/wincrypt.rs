//! Credentials are encrypted at rest with a random per-user key kept in macOS Keychain.
use anyhow::{Result, anyhow, ensure};
use ring::{
    aead, digest,
    rand::{SecureRandom, SystemRandom},
    signature,
};
use std::{
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

pub fn random<const N: usize>() -> [u8; N] {
    let mut out = [0; N];
    SystemRandom::new()
        .fill(&mut out)
        .expect("OS RNG unavailable");
    out
}
pub fn sha256(data: &[u8]) -> [u8; 32] {
    digest::digest(&digest::SHA256, data)
        .as_ref()
        .try_into()
        .unwrap()
}
pub fn rs256(modulus: &[u8], exponent: &[u8], data: &[u8], sig: &[u8]) -> bool {
    signature::RsaPublicKeyComponents {
        n: modulus,
        e: exponent,
    }
    .verify(&signature::RSA_PKCS1_2048_8192_SHA256, data, sig)
    .is_ok()
}

#[cfg(not(test))]
fn load_key(create: bool) -> Result<[u8; 32]> {
    use security_framework::passwords::{get_generic_password, set_generic_password};
    const SERVICE: &str = "app.sayhand.mac.storage.v1";
    const ACCOUNT: &str = "local";
    // Serialize first creation across the GUI and CLI. A locked Keychain must never
    // cause creation of a replacement key.
    let dir = crate::mac::home().ok_or_else(|| anyhow!("HOME unavailable"))?;
    std::fs::create_dir_all(&dir)?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("storage.lock"))?;
    lock.lock()?;
    let data = match get_generic_password(SERVICE, ACCOUNT) {
        Ok(bytes) => bytes,
        Err(e) if e.code() == -25300 && create => {
            let key = random::<32>();
            set_generic_password(SERVICE, ACCOUNT, &key)?;
            get_generic_password(SERVICE, ACCOUNT)?
        }
        Err(e) => return Err(e.into()),
    };
    data.try_into()
        .map_err(|_| anyhow!("Invalid Keychain item"))
}

#[cfg(test)]
fn load_key(_: bool) -> Result<[u8; 32]> {
    Ok(random())
}

// The engine and preferences can request the same item while macOS is
// asking for permission. The file lock in load_key only protects creation
// across processes. Recheck this process's cache before starting another
// Keychain operation, even if the user chose to allow access just once.
#[derive(Default)]
struct StorageKey {
    value: OnceLock<[u8; 32]>,
    loading: Mutex<Option<Instant>>,
}
impl StorageKey {
    fn read(&self, load: impl FnOnce() -> Result<[u8; 32]>) -> Result<&[u8; 32]> {
        if let Some(value) = self.value.get() {
            return Ok(value);
        }
        let mut denied = self
            .loading
            .lock()
            .map_err(|_| anyhow!("Keychain unavailable"))?;
        if let Some(value) = self.value.get() {
            return Ok(value);
        }
        // A single settings refresh also checks the other account slots and
        // preferences. Respect a cancellation instead of prompting for each.
        if denied.is_some_and(|at| at.elapsed() < Duration::from_secs(5)) {
            return Err(anyhow!("Keychain access declined"));
        }
        match load() {
            Ok(value) => Ok(self.value.get_or_init(|| value)),
            Err(err) => {
                if let Some(os) = err.downcast_ref::<security_framework::base::Error>()
                    && matches!(os.code(), -128 | -25293 | -25308)
                {
                    *denied = Some(Instant::now());
                }
                Err(err)
            }
        }
    }
}

fn key(create: bool) -> Result<aead::LessSafeKey> {
    static KEY: StorageKey = StorageKey {
        value: OnceLock::new(),
        loading: Mutex::new(None),
    };
    let value = KEY.read(|| load_key(create))?;
    Ok(aead::LessSafeKey::new(
        aead::UnboundKey::new(&aead::AES_256_GCM, value)
            .map_err(|_| anyhow!("Keychain key unavailable"))?,
    ))
}

// The API-key slot name and the OAuth store are separate protection domains.
// An encrypted file copied to a different slot cannot be used as that account.
const ID: &[u8] = b"SayHand/mac/1";
pub fn seal(plain: &[u8]) -> Result<Vec<u8>> {
    seal_for(ID, plain)
}
pub fn seal_for(slot: &[u8], plain: &[u8]) -> Result<Vec<u8>> {
    let nonce = random::<12>();
    let mut value = plain.to_vec();
    key(true)?
        .seal_in_place_append_tag(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(slot),
            &mut value,
        )
        .map_err(|_| anyhow!("Cannot seal credential"))?;
    Ok([nonce.as_slice(), &value].concat())
}
pub fn unseal(data: &[u8]) -> Result<Vec<u8>> {
    unseal_for(ID, data)
}
pub fn unseal_for(slot: &[u8], data: &[u8]) -> Result<Vec<u8>> {
    ensure!(data.len() >= 28, "Invalid credential");
    let (nonce, body) = data.split_at(12);
    let mut buf = body.to_vec();
    Ok(key(false)?
        .open_in_place(
            aead::Nonce::try_assume_unique_for_key(nonce).unwrap(),
            aead::Aad::from(slot),
            &mut buf,
        )
        .map_err(|_| anyhow!("Cannot read credential"))?
        .to_vec())
}
#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn concurrent_keychain_readers_share_one_prompt() {
        use std::sync::{
            Barrier,
            atomic::{AtomicUsize, Ordering},
        };
        let key = StorageKey::default();
        let start = Barrier::new(6);
        let calls = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..6 {
                s.spawn(|| {
                    start.wait();
                    let loaded = key
                        .read(|| {
                            calls.fetch_add(1, Ordering::Relaxed);
                            std::thread::sleep(Duration::from_millis(35));
                            Ok([42; 32])
                        })
                        .unwrap();
                    assert_eq!(loaded, &[42; 32]);
                });
            }
        });
        assert_eq!(calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn keychain_denial_does_not_reprompt_or_replace_a_key() {
        for status in [-128, -25293, -25308] {
            let key = StorageKey::default();
            assert!(
                key.read(|| Err(security_framework::base::Error::from_code(status).into()))
                    .is_err()
            );
            assert!(key.read(|| panic!("unexpected second prompt")).is_err());
            assert!(key.value.get().is_none());
            *key.loading.lock().unwrap() = Some(Instant::now() - Duration::from_secs(6));
            assert_eq!(key.read(|| Ok([24; 32])).unwrap(), &[24; 32]);
        }
    }

    #[test]
    fn a_missing_item_allows_first_time_creation() {
        let key = StorageKey::default();
        assert!(
            key.read(|| Err(security_framework::base::Error::from_code(-25300).into()))
                .is_err()
        );
        assert!(key.read(|| Ok([1; 32])).is_ok());
    }

    #[test]
    fn known_hash_and_random_numbers_differ() {
        let hex: String = sha256(b"abc").iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_ne!(random::<16>(), random::<16>());
    }

    #[test]
    fn what_is_sealed_can_be_read_again_but_not_in_the_file() {
        let named = seal_for(b"openai", b"sample private value").unwrap();
        assert!(unseal_for(b"deepseek", &named).is_err());
        assert!(unseal(&named).is_err());
        let s = seal(b"a secret token").unwrap();
        assert!(!s.windows(6).any(|w| w == b"secret"));
        assert_eq!(unseal(&s).unwrap(), b"a secret token");
        let mut broken = s.clone();
        let n = broken.len();
        broken[n / 2] ^= 1;
        assert!(unseal(&broken).is_err());
    }
}
