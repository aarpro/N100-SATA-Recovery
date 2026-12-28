//! Synthetic CMOS only. Storage contains a test envelope and no real board data.
use crate::bios::*;
pub trait Store {
    fn load(&mut self) -> Result<Option<Record>, Failure>;
    fn save_new(&mut self, r: Record) -> Result<(), Failure>;
}
struct Model<'a, S> {
    bytes: [u8; 256],
    store: &'a mut S,
    writes: u8,
}
impl<S: Store> Session for Model<'_, S> {
    fn evidence(&self) -> Result<Evidence<'_>, Failure> {
        Ok(Evidence {
            model: "Chatreey N100",
            board: "HCN100-MI2",
            revision: "V0.3",
            bios_date: "2024-05-08",
            verified_id: Some([0x42; 32]),
            exclusive_byte_access: true,
        })
    }
    fn read(&mut self, i: u8) -> Result<u8, Failure> {
        if i != INDEX {
            return Err(Failure::Isolation);
        }
        Ok(self.bytes[i as usize])
    }
    fn write_byte(&mut self, i: u8, value: u8) -> Result<(), Failure> {
        if i != INDEX {
            return Err(Failure::Isolation);
        }
        self.bytes[i as usize] = value;
        self.writes += 1;
        Ok(())
    }
    fn load(&mut self) -> Result<Option<Record>, Failure> {
        self.store.load()
    }
    fn create_new(&mut self, r: Record) -> Result<(), Failure> {
        self.store.save_new(r)
    }
}
pub fn exercise(store: &mut impl Store) -> Result<(), Failure> {
    let mut initial = core::array::from_fn(|i| i as u8);
    initial[INDEX as usize] = 0x37;
    let mut model = Model {
        bytes: initial,
        store,
        writes: 0,
    };
    if model.load()?.is_some() {
        return Err(Failure::Backup);
    }
    let mut enabled = initial;
    enabled[INDEX as usize] = ON;
    if execute(&mut model, Action::Check, |_| false)? != Outcome::Observed(0x37)
        || execute(&mut model, Action::Enable, |_| true)? != Outcome::Verified(ON)
        || execute(&mut model, Action::Enable, |_| false)? != Outcome::Unchanged
        || model.bytes != enabled
        || model.writes != 1
    {
        return Err(Failure::Unverified);
    }
    let mut next = Model {
        bytes: model.bytes,
        store,
        writes: 0,
    };
    if execute(&mut next, Action::Restore, |_| true)? != Outcome::Verified(0x37)
        || next.bytes != initial
        || next.writes != 1
    {
        return Err(Failure::Unverified);
    }
    Ok(())
}
pub const TAG: &[u8; 8] = b"TESTCM01";
pub const OK: &str = "CMOS TEST 0x6F: 37 -> 5A -> 37 OK (256/256)";
pub fn file(path: &std::path::Path) -> Result<(), Failure> {
    use std::{
        fs::{self, File, OpenOptions},
        io::{Read, Write},
        path::Path,
    };
    struct Disk<'a>(&'a Path);
    impl Store for Disk<'_> {
        fn load(&mut self) -> Result<Option<Record>, Failure> {
            let m = match fs::symlink_metadata(self.0) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Ok(m) if m.is_file() && m.len() == 110 => m,
                _ => return Err(Failure::Backup),
            };
            let mut bytes = [0; 110];
            let mut f = File::open(self.0).map_err(|_| Failure::Backup)?;
            if f.metadata().map_err(|_| Failure::Backup)?.len() != m.len() {
                return Err(Failure::Backup);
            }
            f.read_exact(&mut bytes).map_err(|_| Failure::Backup)?;
            if &bytes[..8] != TAG {
                return Err(Failure::Backup);
            }
            Ok(Some(bytes[8..].try_into().unwrap()))
        }
        fn save_new(&mut self, r: Record) -> Result<(), Failure> {
            let mut f = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(self.0)
                .map_err(|_| Failure::Backup)?;
            f.write_all(TAG)
                .and_then(|_| f.write_all(&r))
                .and_then(|_| f.sync_all())
                .map_err(|_| Failure::Backup)?;
            #[cfg(unix)]
            File::open(path_parent(self.0))
                .and_then(|p| p.sync_all())
                .map_err(|_| Failure::Backup)?;
            Ok(())
        }
    }
    #[cfg(unix)]
    fn path_parent(p: &Path) -> &Path {
        p.parent()
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    }
    if path.extension() != Some(std::ffi::OsStr::new("cmtest")) {
        return Err(Failure::Backup);
    }
    exercise(&mut Disk(path))
}
