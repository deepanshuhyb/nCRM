//! Authenticated encryption for per-studio external credentials (AI API
//! keys, payment gateway secrets, webhook secrets).
//!
//! Uses AES-256-GCM (`ring::aead`) with a key derived via HMAC-SHA256 from
//! the deployment secret, and binds `(org_id, purpose)` into the AEAD
//! associated data so a ciphertext can never be transplanted across studios
//! or credential fields.

use hmac::{Hmac, KeyInit, Mac};
use rand::RngExt;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
use sha2::Sha256;
use uuid::Uuid;

use crate::{Error, Result};

type HmacSha256 = Hmac<Sha256>;

const VERSION: u8 = 1;

fn derive_key(secret: &[u8]) -> Result<LessSafeKey> {
    if secret.len() < 16 {
        return Err(Error::Invalid(
            "Server encryption secret is too short.".into(),
        ));
    }
    let mut mac = HmacSha256::new_from_slice(secret)
        .map_err(|_| Error::Invalid("Bad encryption key".into()))?;
    mac.update(b"ncrm.aead.v1");
    let raw = mac.finalize().into_bytes();
    let unbound = UnboundKey::new(&AES_256_GCM, &raw)
        .map_err(|_| Error::Invalid("Failed to initialize cipher key".into()))?;
    Ok(LessSafeKey::new(unbound))
}

fn aad_bytes(org_id: Uuid, purpose: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(17 + purpose.len());
    out.extend_from_slice(org_id.as_bytes());
    out.push(b':');
    out.extend_from_slice(purpose.as_bytes());
    out
}

/// Encrypt `plaintext`, bound to `(org_id, purpose)`.
pub fn seal(secret: &[u8], org_id: Uuid, purpose: &str, plaintext: &str) -> Result<Vec<u8>> {
    let key = derive_key(secret)?;
    let mut nonce_bytes = [0u8; NONCE_LEN];
    rand::rng().fill(&mut nonce_bytes);
    let mut buf = plaintext.as_bytes().to_vec();
    let aad = Aad::from(aad_bytes(org_id, purpose));
    key.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce_bytes), aad, &mut buf)
        .map_err(|_| Error::Invalid("Encryption failed".into()))?;
    let mut out = Vec::with_capacity(1 + NONCE_LEN + buf.len());
    out.push(VERSION);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&buf);
    Ok(out)
}

/// Decrypt and authenticate a blob encrypted with [`seal`].
pub fn open(secret: &[u8], org_id: Uuid, purpose: &str, blob: &[u8]) -> Result<String> {
    let tag_len = AES_256_GCM.tag_len();
    if blob.len() < 1 + NONCE_LEN + tag_len || blob[0] != VERSION {
        return Err(Error::Invalid("Stored secret is unreadable.".into()));
    }
    let key = derive_key(secret)?;
    let nonce_bytes: [u8; NONCE_LEN] = blob[1..1 + NONCE_LEN]
        .try_into()
        .map_err(|_| Error::Invalid("Stored secret has invalid nonce.".into()))?;
    let mut buf = blob[1 + NONCE_LEN..].to_vec();
    let aad = Aad::from(aad_bytes(org_id, purpose));
    let plain = key
        .open_in_place(Nonce::assume_unique_for_key(nonce_bytes), aad, &mut buf)
        .map_err(|_| Error::Invalid("Stored secret failed authentication.".into()))?;
    String::from_utf8(plain.to_vec())
        .map_err(|_| Error::Invalid("Stored secret is not valid UTF-8.".into()))
}

/// Compute lowercase hex-encoded HMAC-SHA256 for webhook signing & verification.
pub fn hmac_sha256_hex(secret: &[u8], body: &[u8]) -> String {
    let mut mac = HmacSha256::new_from_slice(secret).expect("HMAC accepts any key length");
    mac.update(body);
    mac.finalize()
        .into_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Constant-time verification of a hex-encoded HMAC-SHA256 signature.
pub fn verify_hmac_sha256_hex(secret: &[u8], body: &[u8], hex: &str) -> bool {
    let hex = hex.trim();
    if hex.len() != 64 || !hex.is_ascii() {
        return false;
    }
    let Some(given) = (0..64)
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect::<Option<Vec<u8>>>()
    else {
        return false;
    };
    let mut mac = HmacSha256::new_from_slice(secret).expect("HMAC accepts any key length");
    mac.update(body);
    mac.verify_slice(&given).is_ok()
}

/// Constant-time comparison of two secret strings (e.g. webhook bearer tokens).
pub fn verify_secret_constant_time(expected: &str, provided: &str) -> bool {
    if expected.is_empty() {
        return false;
    }
    let mut mac_exp = HmacSha256::new_from_slice(b"ncrm.token.cmp").expect("HMAC key");
    mac_exp.update(expected.as_bytes());
    let expected_digest = mac_exp.finalize().into_bytes();

    let mut mac_prov = HmacSha256::new_from_slice(b"ncrm.token.cmp").expect("HMAC key");
    mac_prov.update(provided.as_bytes());
    mac_prov.verify_slice(&expected_digest).is_ok()
}
