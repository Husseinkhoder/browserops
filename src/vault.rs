use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use rand::rngs::OsRng;
use rand::RngCore;
use std::path::Path;

const MAGIC: &[u8; 4] = b"BOV1";
const KEY_AAD: &[u8] = b"BOV1/key";

/// Local recipe vault: AES-256-GCM envelope encryption.
///
/// Hierarchy:
/// - master key (32 bytes): from `BROWSEROPS_MASTER_KEY` env (hex) or a
///   generated, 0600-permission `master.key` file inside the data directory.
/// - per-version data key (32 bytes): random, wrapped (encrypted) with the
///   master key; every sealed package carries its own wrapped key.
/// - payload: sealed with the data key, AAD binds the ciphertext to
///   `recipe:{id}:v{version}` so blobs cannot be transplanted between
///   recipes or versions.
///
/// Honest boundary (also stated in docs/SECURITY.md): this protects against
/// casual file inspection, backups and grep. It is not DRM — a local
/// administrator with the running process can extract material from memory.
pub struct Vault {
    master: [u8; 32],
}

impl Vault {
    pub fn load(data_dir: &Path) -> Self {
        if let Ok(hexkey) = std::env::var("BROWSEROPS_MASTER_KEY") {
            if let Ok(k) = hex::decode(hexkey.trim()) {
                if k.len() == 32 {
                    let mut master = [0u8; 32];
                    master.copy_from_slice(&k);
                    return Self { master };
                }
            }
            tracing::warn!("BROWSEROPS_MASTER_KEY ignored: expected 64 hex chars");
        }

        let path = data_dir.join("master.key");
        if path.exists() {
            if let Ok(hexkey) = std::fs::read_to_string(&path) {
                if let Ok(k) = hex::decode(hexkey.trim()) {
                    if k.len() == 32 {
                        let mut master = [0u8; 32];
                        master.copy_from_slice(&k);
                        return Self { master };
                    }
                }
            }
            panic!(
                "Invalid master key file at {} — expected 64 hex characters",
                path.display()
            );
        }

        let mut master = [0u8; 32];
        OsRng.fill_bytes(&mut master);
        if let Some(dir) = data_dir.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::create_dir_all(data_dir);
        // Best-effort restrictive permissions on unix; on Windows the user
        // profile directory already restricts access to the account.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::write(&path, hex::encode(master));
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        #[cfg(not(unix))]
        {
            let _ = std::fs::write(&path, hex::encode(master));
        }
        tracing::info!("generated new vault master key at {}", path.display());
        Self { master }
    }

    fn master_cipher(&self) -> Aes256Gcm {
        Aes256Gcm::new_from_slice(&self.master).expect("master key length")
    }

    /// Seals `plaintext`, returning the BOV1 envelope:
    /// magic(4) | key_nonce(12) | wrapped_key(48) | data_nonce(12) | ciphertext(n+16)
    pub fn seal(&self, plaintext: &[u8], aad: &[u8]) -> Vec<u8> {
        let mut dk = [0u8; 32];
        OsRng.fill_bytes(&mut dk);
        let mc = self.master_cipher();
        let mut knonce = [0u8; 12];
        OsRng.fill_bytes(&mut knonce);
        let wrapped = mc
            .encrypt(
                Nonce::from_slice(&knonce),
                Payload {
                    msg: &dk,
                    aad: KEY_AAD,
                },
            )
            .expect("wrap data key");

        let dc = Aes256Gcm::new_from_slice(&dk).expect("data key length");
        let mut dnonce = [0u8; 12];
        OsRng.fill_bytes(&mut dnonce);
        let ct = dc
            .encrypt(
                Nonce::from_slice(&dnonce),
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .expect("seal payload");

        let mut out = Vec::with_capacity(4 + 12 + wrapped.len() + 12 + ct.len());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&knonce);
        out.extend_from_slice(&wrapped);
        out.extend_from_slice(&dnonce);
        out.extend_from_slice(&ct);
        out
    }

    /// Opens a sealed envelope. Any structural or authentication failure maps
    /// to `VAULT_TAMPERED` — there is no silent fallback.
    pub fn open(&self, envelope: &[u8], aad: &[u8]) -> Result<Vec<u8>, &'static str> {
        if envelope.len() < 4 + 12 + 48 + 12 + 16 || &envelope[0..4] != MAGIC {
            return Err("VAULT_TAMPERED");
        }
        let knonce = Nonce::from_slice(&envelope[4..16]);
        let wrapped = &envelope[16..64];
        let dnonce = Nonce::from_slice(&envelope[64..76]);
        let ct = &envelope[76..];

        let mc = self.master_cipher();
        let dk = mc
            .decrypt(
                knonce,
                Payload {
                    msg: wrapped,
                    aad: KEY_AAD,
                },
            )
            .map_err(|_| "VAULT_TAMPERED")?;
        if dk.len() != 32 {
            return Err("VAULT_TAMPERED");
        }
        let dc = Aes256Gcm::new_from_slice(&dk).map_err(|_| "VAULT_TAMPERED")?;
        dc.decrypt(dnonce, Payload { msg: ct, aad })
            .map_err(|_| "VAULT_TAMPERED")
    }

    pub fn aad_for(recipe_id: i64, version: i64) -> String {
        format!("recipe:{recipe_id}:v{version}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_open_roundtrip_and_tamper() {
        let dir = std::env::temp_dir().join(format!("bo-vault-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let vault = Vault::load(&dir);

        let aad = Vault::aad_for(7, 2);
        let sealed = vault.seal(b"{\"steps\":[1,2,3]}", aad.as_bytes());
        assert_eq!(
            vault.open(&sealed, aad.as_bytes()).unwrap(),
            b"{\"steps\":[1,2,3]}"
        );

        // Wrong AAD (transplanted blob) must fail.
        assert!(vault.open(&sealed, b"recipe:8:v1").is_err());

        // Bit-flipped ciphertext must fail.
        let mut tampered = sealed.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0x01;
        assert_eq!(vault.open(&tampered, aad.as_bytes()), Err("VAULT_TAMPERED"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
