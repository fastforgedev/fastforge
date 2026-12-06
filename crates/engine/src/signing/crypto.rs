use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use fastforge_core::signing::Redacted;
use pbkdf2::pbkdf2_hmac;
use sha2::Sha256;
use std::fmt;

/// Magic header identifying a Fastforge encrypted signing asset.
const MAGIC: &[u8; 4] = b"FFSE";
/// Format version byte.
const VERSION: u8 = 0x01;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const KEY_LEN: usize = 32;
/// PBKDF2-HMAC-SHA256 iteration count (OWASP 2023+ recommendation for SHA-256).
const PBKDF2_ITERATIONS: u32 = 210_000;
const HEADER_LEN: usize = MAGIC.len() + 1 + SALT_LEN + NONCE_LEN;

#[derive(Debug)]
pub enum CryptoError {
    EmptyPassphrase,
    RandomFailed(String),
    InvalidFormat(&'static str),
    UnsupportedVersion(u8),
    EncryptFailed,
    DecryptFailed,
}

impl fmt::Display for CryptoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyPassphrase => write!(f, "signing vault passphrase cannot be empty"),
            Self::RandomFailed(msg) => write!(f, "failed to generate random bytes: {msg}"),
            Self::InvalidFormat(reason) => write!(f, "invalid encrypted asset format: {reason}"),
            Self::UnsupportedVersion(v) => {
                write!(f, "unsupported encrypted asset format version: {v}")
            }
            Self::EncryptFailed => write!(f, "failed to encrypt signing asset"),
            Self::DecryptFailed => {
                write!(
                    f,
                    "failed to decrypt signing asset (wrong passphrase or corrupted data)"
                )
            }
        }
    }
}

impl std::error::Error for CryptoError {}

/// Encrypts `plaintext` with AES-256-GCM using a key derived from `passphrase`
/// via PBKDF2-HMAC-SHA256 with a fresh random 16-byte salt and 12-byte nonce.
///
/// Wire format: `b"FFSE" || 0x01 || salt(16) || nonce(12) || ciphertext+tag`.
pub fn encrypt(plaintext: &[u8], passphrase: &Redacted<String>) -> Result<Vec<u8>, CryptoError> {
    let pass = passphrase.expose();
    if pass.is_empty() {
        return Err(CryptoError::EmptyPassphrase);
    }

    let mut salt = [0u8; SALT_LEN];
    let mut nonce_bytes = [0u8; NONCE_LEN];
    getrandom::getrandom(&mut salt).map_err(|e| CryptoError::RandomFailed(e.to_string()))?;
    getrandom::getrandom(&mut nonce_bytes).map_err(|e| CryptoError::RandomFailed(e.to_string()))?;

    let mut key = [0u8; KEY_LEN];
    pbkdf2_hmac::<Sha256>(pass.as_bytes(), &salt, PBKDF2_ITERATIONS, &mut key);

    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| CryptoError::EncryptFailed)?;
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(nonce, plaintext)
        .map_err(|_| CryptoError::EncryptFailed)?;

    // Best-effort zeroize derived key material.
    key.fill(0);

    let mut out = Vec::with_capacity(HEADER_LEN + ciphertext.len());
    out.extend_from_slice(MAGIC);
    out.push(VERSION);
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Decrypts an asset produced by [`encrypt`]. Fails on wrong passphrase,
/// tampering, or malformed headers.
pub fn decrypt(data: &[u8], passphrase: &Redacted<String>) -> Result<Vec<u8>, CryptoError> {
    let pass = passphrase.expose();
    if pass.is_empty() {
        return Err(CryptoError::EmptyPassphrase);
    }
    if data.len() < HEADER_LEN {
        return Err(CryptoError::InvalidFormat("data shorter than header"));
    }
    if &data[..MAGIC.len()] != MAGIC {
        return Err(CryptoError::InvalidFormat("missing FFSE magic header"));
    }
    let version = data[MAGIC.len()];
    if version != VERSION {
        return Err(CryptoError::UnsupportedVersion(version));
    }

    let salt_start = MAGIC.len() + 1;
    let nonce_start = salt_start + SALT_LEN;
    let body_start = nonce_start + NONCE_LEN;

    let salt = &data[salt_start..nonce_start];
    let nonce_bytes = &data[nonce_start..body_start];
    let ciphertext = &data[body_start..];

    let mut key = [0u8; KEY_LEN];
    pbkdf2_hmac::<Sha256>(pass.as_bytes(), salt, PBKDF2_ITERATIONS, &mut key);

    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| CryptoError::DecryptFailed)?;
    let nonce = Nonce::from_slice(nonce_bytes);
    let plaintext = cipher
        .decrypt(nonce, ciphertext)
        .map_err(|_| CryptoError::DecryptFailed);

    key.fill(0);
    plaintext
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_plaintext_with_random_salt_and_nonce() {
        let pass = Redacted::new("correct-horse-battery-staple".to_string());
        let plain = b"fake-p12-certificate-payload-bytes";

        let enc1 = encrypt(plain, &pass).unwrap();
        let enc2 = encrypt(plain, &pass).unwrap();
        assert_ne!(
            enc1, enc2,
            "fresh salt/nonce must yield distinct ciphertexts"
        );
        assert!(enc1.starts_with(b"FFSE\x01"));

        assert_eq!(decrypt(&enc1, &pass).unwrap(), plain);
        assert_eq!(decrypt(&enc2, &pass).unwrap(), plain);
    }

    #[test]
    fn rejects_wrong_passphrase_and_tampered_ciphertext() {
        let pass = Redacted::new("secret-one".to_string());
        let wrong = Redacted::new("secret-two".to_string());
        let mut enc = encrypt(b"top secret", &pass).unwrap();

        assert!(matches!(
            decrypt(&enc, &wrong),
            Err(CryptoError::DecryptFailed)
        ));

        let last = enc.len() - 1;
        enc[last] ^= 0x01;
        assert!(matches!(
            decrypt(&enc, &pass),
            Err(CryptoError::DecryptFailed)
        ));
    }

    #[test]
    fn rejects_empty_passphrase_and_bad_headers() {
        let empty = Redacted::new(String::new());
        assert!(matches!(
            encrypt(b"x", &empty),
            Err(CryptoError::EmptyPassphrase)
        ));
        let pass = Redacted::new("pw".to_string());
        assert!(matches!(
            decrypt(b"short", &pass),
            Err(CryptoError::InvalidFormat(_))
        ));
        let mut bad_magic = vec![0u8; 64];
        bad_magic[..4].copy_from_slice(b"NOPE");
        assert!(matches!(
            decrypt(&bad_magic, &pass),
            Err(CryptoError::InvalidFormat(_))
        ));
    }
}
