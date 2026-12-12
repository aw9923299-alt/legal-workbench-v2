use lw_crypto::{Binding, TokenCipher};
use lw_kernel::*;
use std::sync::atomic::{AtomicU8, Ordering};
use zeroize::Zeroizing;
struct Memory(u8);
impl KeyProvider for Memory {
    fn kek(&self) -> Result<SecretKey, PortError> {
        Ok(Redacted::new(Zeroizing::new([self.0; 32])))
    }
}
struct Tape(AtomicU8);
impl RngSource for Tape {
    fn fill(&self, d: &mut [u8]) -> Result<(), PortError> {
        d.fill(self.0.fetch_add(1, Ordering::SeqCst));
        Ok(())
    }
}
fn cipher(k: u8) -> TokenCipher<Memory, Tape> {
    TokenCipher::new(Memory(k), Tape(AtomicU8::new(1)))
}
const B: Binding = Binding {
    identity_id: [9; 16],
    auth_generation: 2,
    revocation_fence: 4,
};
fn token() -> SecretBytes {
    Redacted::new(Zeroizing::new(b"synthetic-long-token".to_vec()))
}
#[test]
fn round_trip_rotates_deks_and_authenticates_every_coordinate() {
    let c = cipher(92);
    let first = c.seal(B, &token()).unwrap();
    assert!(!first.windows(9).any(|s| s == b"synthetic"));
    assert_ne!(first, c.seal(B, &token()).unwrap());
    assert_eq!(first, cipher(92).seal(B, &token()).unwrap());
    assert_eq!(c.open(B, &first).unwrap().expose(), token().expose());
    for b in [
        Binding {
            identity_id: [1; 16],
            ..B
        },
        Binding {
            auth_generation: 3,
            ..B
        },
        Binding {
            revocation_fence: 5,
            ..B
        },
    ] {
        assert!(c.open(b, &first).is_err())
    }
    assert!(cipher(91).open(B, &first).is_err());
}
#[test]
fn truncation_bit_flips_and_swapped_payload_fail() {
    let c = cipher(7);
    let mut v = c.seal(B, &token()).unwrap();
    for i in 0..v.len() {
        assert!(c.open(B, &v[..i]).is_err());
        v[i] ^= 1;
        assert!(c.open(B, &v).is_err());
        v[i] ^= 1;
    }
    v[73..].copy_from_slice(&c.seal(B, &token()).unwrap()[73..]);
    assert!(c.open(B, &v).is_err());
}

#[test]
fn unavailable_key_or_entropy_never_falls_back() {
    struct Denied;
    impl KeyProvider for Denied {
        fn kek(&self) -> Result<SecretKey, PortError> {
            Err(PortError::Unavailable)
        }
    }
    impl RngSource for Denied {
        fn fill(&self, _: &mut [u8]) -> Result<(), PortError> {
            Err(PortError::Unavailable)
        }
    }
    let locked = TokenCipher::new(Denied, Tape(AtomicU8::new(1)));
    assert!(locked.seal(B, &token()).is_err());
    assert!(
        locked
            .open(B, &cipher(7).seal(B, &token()).unwrap())
            .is_err()
    );
    assert!(
        TokenCipher::new(Memory(7), Denied)
            .seal(B, &token())
            .is_err()
    );
}
