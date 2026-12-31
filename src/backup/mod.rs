//! Host-side capture. No erase, program, restore or reboot interface.
use crate::{hash, inspect, known_factory, State, EDITS, FULL, SIZE};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::Path,
    vec::Vec,
};
pub mod inventory;

pub type Fingerprint = [u8; 32];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Origin {
    Files = 1,
    LiveFlashrom = 4,
    Legacy = 6,
    LiveDummy = 7,
    DummyLegacy = 8,
    DiagnosticN150 = 9,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Identity,
    Permissions,
    Destination,
    Changed,
    Tool,
    Read(u8),
    Length,
    Mismatch,
    Unknown,
    Factory,
    Blank,
    Exists,
    Create,
    Write,
    Sync,
    Reopen,
    Corrupt,
    Foreign,
    Unqualified,
}
pub type Result<T> = core::result::Result<T, Error>;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Context {
    pub device: Fingerprint,
    pub origin: Origin,
}
#[derive(Debug, PartialEq, Eq)]
pub struct Receipt {
    pub context: Context,
    pub full_sha256: [u8; 64],
    pub descriptor_sha256: [u8; 64],
    pub state: State,
}
pub trait Reader {
    /// Recheck the live device and destination before each phase.
    fn check(&mut self, parent: &Path) -> Result<Context>;
    /// Each call must initiate a fresh, unrestricted full-chip read.
    fn read_full(&mut self, pass: u8) -> Result<Vec<u8>>;
}
// Diagnostic copies cannot be opened with a LiveFlashrom (repair) context.
fn validate_copy(data: &[u8], c: Context) -> Result<State> {
    if c.origin != Origin::DiagnosticN150 {
        return validate(data);
    }
    if data.len() != FULL {
        return Err(Error::Length);
    }
    if data[0x10..0x14] != [0x5a, 0xa5, 0xf0, 0x0f] {
        return Err(Error::Unknown);
    }
    if data[SIZE..].iter().all(|&v| v == 0xff) || data[SIZE..].iter().all(|&v| v == 0) {
        return Err(Error::Blank);
    }
    Ok(State::Unknown)
}
fn validate(data: &[u8]) -> Result<State> {
    if data.len() != FULL {
        return Err(Error::Length);
    }
    let state = inspect(data).map_err(|_| Error::Unknown)?;
    if state == State::Unknown {
        return Err(Error::Unknown);
    }
    if data[SIZE..].iter().all(|&v| v == 0xff) || data[SIZE..].iter().all(|&v| v == 0) {
        return Err(Error::Blank);
    }
    // Reject a public reference even if its descriptor has already been changed to B.
    if state == State::Corrected {
        let mut original = data.to_vec();
        for (i, a, _, _) in EDITS {
            original[i] = a
        }
        if known_factory(&original) {
            return Err(Error::Factory);
        }
    } else if known_factory(data) {
        return Err(Error::Factory);
    }
    Ok(state)
}
fn identity(c: Context) -> Result<()> {
    if c.device == [0; 32] || c.device == [255; 32] {
        return Err(Error::Identity);
    }
    Ok(())
}
fn same(r: &mut impl Reader, p: &Path, c: Context) -> Result<()> {
    if r.check(p)? != c {
        return Err(Error::Changed);
    }
    Ok(())
}
fn read_exact_file(path: &Path, n: usize) -> Result<Vec<u8>> {
    let meta = fs::symlink_metadata(path).map_err(|_| Error::Reopen)?;
    if !meta.is_file() || meta.len() != n as u64 {
        return Err(Error::Length);
    }
    let f = File::open(path).map_err(|_| Error::Reopen)?;
    if !f.metadata().map_err(|_| Error::Reopen)?.is_file() {
        return Err(Error::Reopen);
    }
    let mut data = Vec::with_capacity(n + 1);
    f.take(n as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| Error::Reopen)?;
    if data.len() != n {
        return Err(Error::Length);
    }
    Ok(data)
}
// One exclusive file. A partial or invalid container is never a backup.
const MAGIC: &[u8; 8] = b"NSR10001";
const HEADER: usize = 8 + 1 + 32;
const TOTAL: usize = HEADER + FULL + 64;
fn package(c: Context, data: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(TOTAL);
    v.extend_from_slice(MAGIC);
    v.push(c.origin as u8);
    v.extend_from_slice(&c.device);
    v.extend_from_slice(data);
    let sum = hash(&v);
    v.extend_from_slice(&sum);
    v
}
fn decode(v: &[u8], c: Context) -> Result<Receipt> {
    identity(c)?;
    if v.len() != TOTAL || &v[..8] != MAGIC || hash(&v[..HEADER + FULL]) != v[HEADER + FULL..] {
        return Err(Error::Corrupt);
    }
    if v[8] != c.origin as u8 || v[9..HEADER] != c.device {
        return Err(Error::Foreign);
    }
    let data = &v[HEADER..HEADER + FULL];
    Ok(Receipt {
        context: c,
        state: validate_copy(data, c)?,
        full_sha256: hash(data),
        descriptor_sha256: hash(&data[..SIZE]),
    })
}
/// Expected identity must be independently supplied, never read from the container itself.
pub fn verify(path: &Path, c: Context) -> Result<Receipt> {
    decode(&read_exact_file(path, TOTAL)?, c)
}
trait Store {
    fn persist(&mut self, bytes: &[u8]) -> Result<()>;
    fn reopen(&self) -> Result<Vec<u8>>;
}
struct Disk<'a> {
    path: &'a Path,
    #[cfg(unix)]
    parent: &'a Path,
}
impl Store for Disk<'_> {
    fn persist(&mut self, bytes: &[u8]) -> Result<()> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(self.path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                Error::Exists
            } else {
                Error::Create
            }
        })?;
        f.write_all(bytes).map_err(|_| Error::Write)?;
        f.sync_all().map_err(|_| Error::Sync)?;
        drop(f);
        #[cfg(unix)]
        File::open(self.parent)
            .and_then(|dir| dir.sync_all())
            .map_err(|_| Error::Sync)?;
        Ok(())
    }
    fn reopen(&self) -> Result<Vec<u8>> {
        read_exact_file(self.path, TOTAL)
    }
}
fn run(r: &mut impl Reader, parent: &Path, store: &mut impl Store) -> Result<Receipt> {
    let c = r.check(parent)?;
    identity(c)?;
    let first = r.read_full(1)?;
    validate_copy(&first, c)?;
    same(r, parent, c)?;
    let second = r.read_full(2)?;
    if second.len() != FULL {
        return Err(Error::Length);
    }
    if first != second {
        return Err(Error::Mismatch);
    }
    drop(second);
    same(r, parent, c)?;
    let bytes = package(c, &first);
    drop(first);
    store.persist(&bytes)?;
    let disk = store.reopen()?;
    if disk != bytes {
        return Err(Error::Corrupt);
    }
    let receipt = decode(&disk, c)?;
    same(r, parent, c)?;
    Ok(receipt)
}
pub fn capture(r: &mut impl Reader, path: &Path) -> Result<Receipt> {
    capture_with(r, path, |staging, target| {
        fs::hard_link(staging, target).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                Error::Exists
            } else {
                Error::Create
            }
        })?;
        fs::remove_file(staging).map_err(|_| Error::Write)
    })
}

/// Publish a verified file in the same directory without replacing any previous copy.
pub fn capture_with(
    r: &mut impl Reader,
    path: &Path,
    publish: impl FnOnce(&Path, &Path) -> Result<()>,
) -> Result<Receipt> {
    if path.extension() != Some(std::ffi::OsStr::new("nsr")) {
        return Err(Error::Destination);
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()
        .map_err(|_| Error::Destination)?;
    if !parent.is_dir() {
        return Err(Error::Destination);
    }
    let path = parent.join(path.file_name().ok_or(Error::Destination)?);
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        _ => return Err(Error::Exists),
    }
    let staging = path.with_extension("nsr.partial");
    let receipt = run(
        r,
        &parent,
        &mut Disk {
            path: &staging,
            #[cfg(unix)]
            parent: &parent,
        },
    )?;
    publish(&staging, &path)?;
    #[cfg(unix)]
    File::open(&parent)
        .and_then(|dir| dir.sync_all())
        .map_err(|_| Error::Sync)?;
    if verify(&path, receipt.context)? != receipt {
        return Err(Error::Corrupt);
    }
    same(r, &parent, receipt.context)?;
    Ok(receipt)
}
#[cfg(test)]
mod tests;
/// Return the verified payload from the same read used to check its header.
pub fn payload(path: &Path, c: Context) -> Result<Vec<u8>> {
    let mut bytes = read_exact_file(path, TOTAL)?;
    decode(&bytes, c)?;
    bytes.copy_within(HEADER..HEADER + FULL, 0);
    bytes.truncate(FULL);
    Ok(bytes)
}
/// Only the descriptor is imported. The old NVRAM and ME are never targets.
pub fn import_sector(current: &[u8], old: &[u8], trusted_sha: &[u8]) -> Result<crate::Sector> {
    if validate(current)? != State::Corrected
        || validate(old)? != State::Original
        || hash(old) != trusted_sha
    {
        return Err(Error::Foreign);
    }
    if old[0x800000..] != current[0x800000..]
        || crate::plan(old)
            .map_err(|_| Error::Unknown)?
            .as_ref()
            .map(|s| s.as_slice())
            != Some(&current[..SIZE])
    {
        return Err(Error::Foreign);
    }
    old[..SIZE].try_into().map_err(|_| Error::Length)
}
