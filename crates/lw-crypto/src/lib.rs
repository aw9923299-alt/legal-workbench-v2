//! v1 = version || wrap nonce || wrapped DEK+tag || data nonce || ciphertext+tag.
#![forbid(unsafe_code)]
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
mod preservation;
pub use lw_kernel::KeyProvider;
use lw_kernel::{PortError, Redacted, RngSource, SecretBytes};
pub use preservation::*;
use thiserror::Error;
use zeroize::Zeroizing;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Binding {
    pub identity_id: [u8; 16],
    pub auth_generation: i64,
    pub revocation_fence: i64,
}
impl Binding {
    fn aad(&self, purpose: u8) -> Vec<u8> {
        [
            b"lw.token.v1".as_slice(),
            &[purpose],
            &self.identity_id,
            &self.auth_generation.to_be_bytes(),
            &self.revocation_fence.to_be_bytes(),
        ]
        .concat()
    }
}
#[derive(Debug, Error)]
pub enum CryptoError {
    #[error("credential provider unavailable")]
    Provider(#[from] PortError),
    #[error("invalid envelope or context")]
    Invalid,
}
pub struct TokenCipher<K, R> {
    keys: K,
    rng: R,
}
impl<K: KeyProvider, R: RngSource> TokenCipher<K, R> {
    pub fn new(keys: K, rng: R) -> Self {
        Self { keys, rng }
    }
    pub fn seal(&self, b: Binding, secret: &SecretBytes) -> Result<Vec<u8>, CryptoError> {
        if secret.expose().is_empty() {
            return Err(CryptoError::Invalid);
        }
        let kek = self.keys.kek()?;
        let mut dek = Zeroizing::new([0u8; 32]);
        let mut wrap_nonce = [0; 24];
        let mut data_nonce = [0; 24];
        self.rng.fill(&mut *dek)?;
        self.rng.fill(&mut wrap_nonce)?;
        self.rng.fill(&mut data_nonce)?;
        let wrap = XChaCha20Poly1305::new((&**kek.expose()).into())
            .encrypt(
                XNonce::from_slice(&wrap_nonce),
                Payload {
                    msg: dek.as_ref(),
                    aad: &b.aad(0),
                },
            )
            .map_err(|_| CryptoError::Invalid)?;
        let data = XChaCha20Poly1305::new((&*dek).into())
            .encrypt(
                XNonce::from_slice(&data_nonce),
                Payload {
                    msg: secret.expose(),
                    aad: &b.aad(1),
                },
            )
            .map_err(|_| CryptoError::Invalid)?;
        Ok([&[1u8][..], &wrap_nonce, &wrap, &data_nonce, &data].concat())
    }
    pub fn open(&self, b: Binding, envelope: &[u8]) -> Result<SecretBytes, CryptoError> {
        if envelope.len() <= 113 || envelope[0] != 1 {
            return Err(CryptoError::Invalid);
        }
        let kek = self.keys.kek()?;
        let dek = Zeroizing::new(
            XChaCha20Poly1305::new((&**kek.expose()).into())
                .decrypt(
                    XNonce::from_slice(&envelope[1..25]),
                    Payload {
                        msg: &envelope[25..73],
                        aad: &b.aad(0),
                    },
                )
                .map_err(|_| CryptoError::Invalid)?,
        );
        let data = XChaCha20Poly1305::new_from_slice(&dek)
            .map_err(|_| CryptoError::Invalid)?
            .decrypt(
                XNonce::from_slice(&envelope[73..97]),
                Payload {
                    msg: &envelope[97..],
                    aad: &b.aad(1),
                },
            )
            .map_err(|_| CryptoError::Invalid)?;
        Ok(Redacted::new(Zeroizing::new(data)))
    }
}
