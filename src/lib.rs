#![no_std]
#![forbid(unsafe_code)]
use sha2::{Digest, Sha256};
pub const FULL: usize = 1 << 24;
pub const SIZE: usize = 4096;
pub type Sector = [u8; SIZE];
pub const FACTORY: &str = "cbcb631862195f9b9d1778d37df3aa070efe1b4c1ca9cad82186df2a7c46f1d5";
// Exact full-image fingerprints only. Never infer device identity from these.
const N100_FACTORY: [&str; 4] = [
    FACTORY,
    "a4fbd214c9f05432b84028df5c5abc1997981667b1d405f99af116c5ce6226a2",
    "6da8a5013adace4a91e3519b31a4e8aa6e1a144054f3e09154162302b24ac37c",
    "4d870689cc479f474d1ee0b8ccc1dbd35838452a32bbd6517f31384bca349924",
];
pub fn known_factory(data: &[u8]) -> bool {
    if data.len() != FULL {
        return false;
    }
    let digest = hash(data);
    N100_FACTORY.iter().any(|v| digest == v.as_bytes())
}
pub const A: &str = "1c893a3108aae0d358ff3cd54335dd2fad3e1938d8102ab83ffa8663753ce6b4";
pub const B: &str = "e4e00a310f44712527731c6537bfdc021b84b149bc488a17c74f1f1b24ed7178";
pub const EDITS: [(usize, u8, u8, u8); 3] =
    [(0x128, 3, 0, 3), (0x1fa, 12, 7, 15), (0x1fc, 31, 19, 12)];
pub fn hash(data: &[u8]) -> [u8; 64] {
    let mut out = [0; 64];
    let digits = b"0123456789abcdef";
    for (i, v) in Sha256::digest(data).iter().enumerate() {
        out[2 * i] = digits[(v >> 4) as usize];
        out[2 * i + 1] = digits[(v & 15) as usize];
    }
    out
}
#[derive(Debug, PartialEq, Eq)]
pub enum State {
    Original,
    Corrected,
    Unknown,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Size,
    Unknown,
    Verification,
    Backup,
}
struct Profile<'a> {
    a: &'a [u8],
    b: &'a [u8],
}
const REAL: Profile = Profile {
    a: A.as_bytes(),
    b: B.as_bytes(),
};
fn sector(data: &[u8]) -> Result<&Sector, Error> {
    if !matches!(data.len(), SIZE | FULL) {
        return Err(Error::Size);
    }
    data[..SIZE].try_into().map_err(|_| Error::Size)
}
impl Profile<'_> {
    fn inspect(&self, data: &[u8]) -> Result<State, Error> {
        let s = sector(data)?;
        let h = hash(s);
        Ok(
            if h == self.a && EDITS.iter().all(|&(i, a, _, _)| s[i] == a) {
                State::Original
            } else if h == self.b && EDITS.iter().all(|&(i, _, b, _)| s[i] == b) {
                State::Corrected
            } else {
                State::Unknown
            },
        )
    }
    fn plan(&self, data: &[u8]) -> Result<Option<Sector>, Error> {
        match self.inspect(data)? {
            State::Corrected => return Ok(None),
            State::Unknown => return Err(Error::Unknown),
            _ => (),
        }
        let s = sector(data)?;
        let mut out = *s;
        for (i, _, b, m) in EDITS {
            out[i] = (s[i] & !m) | (b & m);
        }
        if self.inspect(&out)? != State::Corrected
            || out.iter().zip(s).filter(|(x, y)| x != y).count() != 3
        {
            return Err(Error::Verification);
        }
        Ok(Some(out))
    }
    fn rollback(&self, current: &[u8], backup: &[u8]) -> Result<Sector, Error> {
        if current.len() != FULL || backup.len() != FULL {
            return Err(Error::Size);
        }
        if known_factory(backup)
            || current[SIZE..] != backup[SIZE..]
            || self.plan(backup)?.as_ref() != Some(sector(current)?)
        {
            return Err(Error::Backup);
        }
        Ok(*sector(backup)?)
    }
}
pub fn inspect(data: &[u8]) -> Result<State, Error> {
    REAL.inspect(data)
}
pub fn plan(data: &[u8]) -> Result<Option<Sector>, Error> {
    REAL.plan(data)
}
/// File consistency only. Device provenance must be established separately.
pub fn rollback(current: &[u8], backup: &[u8]) -> Result<Sector, Error> {
    REAL.rollback(current, backup)
}
pub fn verify(before: &[u8], expected: &Sector, after: &[u8]) -> Result<(), Error> {
    if before.len() != FULL || after.len() != FULL {
        return Err(Error::Size);
    }
    if after[..SIZE] != *expected || before[SIZE..] != after[SIZE..] {
        return Err(Error::Verification);
    }
    Ok(())
}
pub mod bios;
#[cfg(test)]
mod tests;

extern crate std;
pub mod backup;
pub mod menu_lab;
