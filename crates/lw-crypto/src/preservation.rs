use super::*;
use argon2::{Algorithm, Argon2, Params, Version};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use lw_kernel::{Checkpoint, Hash};
use std::io::{self, Read, Write};
pub trait CheckpointSigner: Send + Sync {
    fn public_key(&self) -> Result<Hash, CryptoError>;
    fn sign(&self, bytes: &[u8]) -> Result<[u8; 64], CryptoError>;
}
pub struct InMemoryEd25519Signer(SigningKey);
impl InMemoryEd25519Signer {
    pub fn new(rng: &dyn RngSource) -> Result<Self, CryptoError> {
        let mut seed = Zeroizing::new([0; 32]);
        rng.fill(&mut *seed)?;
        Ok(Self::from_seed(&seed))
    }
    pub fn from_seed(seed: &Hash) -> Self {
        Self(SigningKey::from_bytes(seed))
    }
}
impl CheckpointSigner for InMemoryEd25519Signer {
    fn public_key(&self) -> Result<Hash, CryptoError> {
        Ok(self.0.verifying_key().to_bytes())
    }
    fn sign(&self, bytes: &[u8]) -> Result<[u8; 64], CryptoError> {
        Ok(self.0.sign(bytes).to_bytes())
    }
}
fn signing_bytes(cp: &Checkpoint) -> Result<Vec<u8>, CryptoError> {
    let mut c = cp.clone();
    c.signature_hex.clear();
    let mut bytes = b"lw.ledger.checkpoint.v1\0".to_vec();
    serde_json::to_writer(&mut bytes, &c).map_err(|_| CryptoError::Invalid)?;
    Ok(bytes)
}
pub fn sign_checkpoint(c: &mut Checkpoint, s: &dyn CheckpointSigner) -> Result<(), CryptoError> {
    c.public_key_hex = hex::encode(s.public_key()?);
    c.signature_hex = hex::encode(s.sign(&signing_bytes(c)?)?);
    verify_checkpoint(c, &s.public_key()?)
}
pub fn verify_checkpoint(c: &Checkpoint, trusted: &Hash) -> Result<(), CryptoError> {
    if c.checkpoint_version != 1
        || !(5..=10).contains(&c.schema_version)
        || c.public_key_hex != hex::encode(trusted)
        || c.seq <= 0
    {
        return Err(CryptoError::Invalid);
    }
    let key = VerifyingKey::from_bytes(trusted).map_err(|_| CryptoError::Invalid)?;
    let sig =
        Signature::from_slice(&hex::decode(&c.signature_hex).map_err(|_| CryptoError::Invalid)?)
            .map_err(|_| CryptoError::Invalid)?;
    key.verify_strict(&signing_bytes(c)?, &sig)
        .map_err(|_| CryptoError::Invalid)
}

// LWBK v1. The random salt also separates files. A fresh 128-bit nonce prefix
// and the monotonically increasing frame number select a unique XNonce.
const N: usize = 65;
const BLOCK: usize = 256 * 1024;
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum KdfProfile {
    Production,
    TestOnly,
}
fn bad() -> io::Error {
    io::Error::from(io::ErrorKind::InvalidData)
}
fn cipher(h: &[u8; N], pass: &[u8], profile: KdfProfile) -> io::Result<XChaCha20Poly1305> {
    let fields = |i| u32::from_be_bytes(h[i..i + 4].try_into().unwrap());
    let args = (fields(37), fields(41), fields(45));
    // Never allocate based on unauthenticated, unrestricted KDF inputs.
    if &h[..5] != b"LWBK\x01" || !(12..=1024).contains(&pass.len()) || args != profile.params() {
        return Err(bad());
    }
    let params = Params::new(args.0, args.1, args.2, Some(32)).map_err(|_| bad())?;
    let mut key = Zeroizing::new([0; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(pass, &h[5..37], &mut *key)
        .map_err(|_| bad())?;
    Ok(XChaCha20Poly1305::new((&*key).into()))
}
impl KdfProfile {
    fn params(self) -> (u32, u32, u32) {
        match self {
            Self::Production => (65536, 3, 4),
            Self::TestOnly => (1024, 1, 1),
        }
    }
}
struct Stream {
    header: [u8; N],
    counter: u64,
    cipher: XChaCha20Poly1305,
}
impl Stream {
    fn frame(&mut self, size: u32) -> io::Result<(XNonce, Vec<u8>)> {
        let idx = self.counter.to_be_bytes();
        self.counter = self.counter.checked_add(1).ok_or_else(bad)?;
        let mut nonce = XNonce::default();
        nonce[..16].copy_from_slice(&self.header[49..]);
        nonce[16..].copy_from_slice(&idx);
        Ok((
            nonce,
            [self.header.as_slice(), &idx, &size.to_be_bytes()].concat(),
        ))
    }
}
pub struct Sealer<W> {
    w: W,
    s: Stream,
}
impl<W: Write> Sealer<W> {
    pub fn start(mut w: W, pass: &[u8], r: &dyn RngSource, p: KdfProfile) -> io::Result<Self> {
        let mut h = [0; N];
        h[..5].copy_from_slice(b"LWBK\x01");
        r.fill(&mut h[5..]).map_err(|_| bad())?;
        let (m, t, l) = p.params();
        for (chunk, n) in h[37..49].as_chunks_mut::<4>().0.iter_mut().zip([m, t, l]) {
            chunk.copy_from_slice(&n.to_be_bytes());
        }
        let cipher = cipher(&h, pass, p)?;
        w.write_all(&h)?;
        Ok(Self {
            w,
            s: Stream {
                header: h,
                counter: 0,
                cipher,
            },
        })
    }
    fn block(&mut self, msg: &[u8]) -> io::Result<()> {
        let size = msg.len() as u32;
        let (nonce, aad) = self.s.frame(size)?;
        let b = self
            .s
            .cipher
            .encrypt(&nonce, Payload { msg, aad: &aad })
            .map_err(|_| bad())?;
        self.w.write_all(&size.to_be_bytes())?;
        self.w.write_all(&b)
    }
    pub fn finish(mut self) -> io::Result<W> {
        self.block(&[])?;
        self.w.flush()?;
        Ok(self.w)
    }
}
impl<W: Write> Write for Sealer<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = buf.len().min(BLOCK);
        if n > 0 {
            self.block(&buf[..n])?
        }
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.w.flush()
    }
}
pub struct Opener<R> {
    r: R,
    s: Stream,
    buf: Zeroizing<Vec<u8>>,
    pos: usize,
    done: bool,
}
impl<R: Read> Opener<R> {
    pub fn start(mut r: R, pass: &[u8], profile: KdfProfile) -> io::Result<Self> {
        let mut h = [0; N];
        r.read_exact(&mut h)?;
        let cipher = cipher(&h, pass, profile)?;
        Ok(Self {
            r,
            s: Stream {
                header: h,
                counter: 0,
                cipher,
            },
            buf: Zeroizing::new(vec![]),
            pos: 0,
            done: false,
        })
    }
    // Callers must require EOF before accepting any extracted files.
    pub fn finish(mut self) -> io::Result<()> {
        if self.read(&mut [0])? != 0 || !self.done {
            return Err(bad());
        }
        Ok(())
    }
}
impl<R: Read> Read for Opener<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.done || out.is_empty() {
            return Ok(0);
        }
        if self.pos == self.buf.len() {
            let mut n = [0; 4];
            self.r.read_exact(&mut n)?;
            let size = u32::from_be_bytes(n);
            if size as usize > BLOCK {
                return Err(bad());
            }
            let mut msg = vec![0; size as usize + 16];
            self.r.read_exact(&mut msg)?;
            let (nonce, aad) = self.s.frame(size)?;
            self.buf = Zeroizing::new(
                self.s
                    .cipher
                    .decrypt(
                        &nonce,
                        Payload {
                            msg: &msg,
                            aad: &aad,
                        },
                    )
                    .map_err(|_| bad())?,
            );
            self.pos = 0;
            if size == 0 {
                if self.r.read(&mut [0])? != 0 {
                    return Err(bad());
                }
                self.done = true;
                return Ok(0);
            }
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    struct Fixed;
    impl RngSource for Fixed {
        fn fill(&self, b: &mut [u8]) -> Result<(), PortError> {
            b.fill(7);
            Ok(())
        }
    }
    #[test]
    fn header_frames_end_and_trailing_bytes_are_authenticated() {
        let p = KdfProfile::TestOnly;
        let pass = b"offline-secret-1";
        let mut w = Sealer::start(vec![], pass, &Fixed, p).unwrap();
        w.write_all(&vec![11; BLOCK + 11]).unwrap();
        let data = w.finish().unwrap();
        let open = |d: &[u8]| -> io::Result<()> {
            let mut r = Opener::start(d, pass, p)?;
            io::copy(&mut r, &mut io::sink())?;
            r.finish()
        };
        open(&data).unwrap();
        for i in [0, 4, 13, 38, 44, 51, 67, 99, data.len() - 1] {
            let mut d = data.clone();
            d[i] ^= 1;
            assert!(open(&d).is_err())
        }
        assert!(open(&data[..data.len() - 20]).is_err());
        let mut d = data;
        d.push(0);
        assert!(open(&d).is_err());
    }
}
