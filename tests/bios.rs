use n100_sata_recovery::bios::{Action::*, Failure::*, Outcome::*, *};
struct Mock {
    bytes: [u8; 256],
    id: Id,
    rev: &'static str,
    date: &'static str,
    safe: bool,
    backup: Option<Record>,
    reads: usize,
    writes: usize,
    fault: &'static str,
}
impl Mock {
    fn new() -> Self {
        Self {
            bytes: core::array::from_fn(|i| i as u8),
            id: [7; 32],
            rev: "V0.3",
            date: "2024-05-08",
            safe: true,
            backup: None,
            reads: 0,
            writes: 0,
            fault: "",
        }
    }
    fn run(&mut self, a: Action) -> Result<Outcome, Failure> {
        execute(self, a, |r| {
            assert_eq!(r.index, 0x6f);
            assert_eq!(r.action, a);
            true
        })
    }
}
impl Session for Mock {
    fn evidence(&self) -> Result<Evidence<'_>, Failure> {
        Ok(Evidence {
            model: "Chatreey N100",
            board: "HCN100-MI2",
            revision: self.rev,
            bios_date: self.date,
            verified_id: Some(self.id),
            exclusive_byte_access: self.safe,
        })
    }
    fn read(&mut self, index: u8) -> Result<u8, Failure> {
        assert_eq!(index, 0x6f);
        self.reads += 1;
        match (self.fault, self.reads) {
            ("read", 1) | ("second", 2) | ("final", 3) => Err(Read),
            ("race", 2) => Ok(8),
            _ => Ok(self.bytes[index as usize]),
        }
    }
    fn write_byte(&mut self, index: u8, value: u8) -> Result<(), Failure> {
        assert_eq!(index, 0x6f);
        assert!(self.backup.is_some());
        self.writes += 1;
        if self.fault == "write" {
            return Err(Write);
        }
        if self.fault != "lost" {
            self.bytes[index as usize] = value
        }
        Ok(())
    }
    fn load(&mut self) -> Result<Option<Record>, Failure> {
        Ok(self.backup)
    }
    fn create_new(&mut self, mut r: Record) -> Result<(), Failure> {
        assert!(self.backup.is_none());
        match self.fault {
            "save" => return Err(Backup),
            "corrupt" => r[37] ^= 1,
            "swap" => self.id = [42; 32],
            _ => (),
        }
        self.backup = Some(r);
        Ok(())
    }
}
#[test]
fn check_only() {
    let mut m = Mock::new();
    assert_eq!(execute(&mut m, Check, |_| panic!()), Ok(Observed(0x6f)));
    assert_eq!((m.reads, m.writes, m.backup), (1, 0, None));
}
#[test]
fn every_byte_and_no_side_effects() {
    for v in 0..=255 {
        let mut m = Mock::new();
        m.bytes[0x6f] = v;
        let original = m.bytes;
        if v == 0x5a {
            assert_eq!(m.run(Enable), Ok(Unchanged));
            assert_eq!(m.run(Restore), Err(Backup));
            assert_eq!(m.writes, 0);
            continue;
        }
        assert_eq!(m.run(Enable), Ok(Verified(0x5a)));
        let saved = m.backup;
        let mut expected = original;
        expected[0x6f] = 0x5a;
        assert_eq!(m.bytes, expected);
        assert_eq!(m.run(Enable), Ok(Unchanged));
        assert_eq!(m.writes, 1);
        assert_eq!(m.run(Restore), Ok(Verified(v)));
        assert_eq!(m.bytes, original);
        assert_eq!(m.run(Restore), Ok(Unchanged));
        assert_eq!(m.writes, 2);
        assert_eq!(m.backup, saved);
    }
}
#[test]
fn foreign_or_damaged_backup() {
    let mut m = Mock::new();
    m.run(Enable).unwrap();
    let saved = m.backup.unwrap();
    m.id = [8; 32];
    assert_eq!(m.run(Restore), Err(Backup));
    m.id = [7; 32];
    for i in 0..saved.len() {
        let mut r = saved;
        r[i] ^= 1;
        m.backup = Some(r);
        assert_eq!(m.run(Restore), Err(Backup))
    }
    assert_eq!(m.writes, 1);
}
#[test]
fn conflicting_original() {
    let mut m = Mock::new();
    m.run(Enable).unwrap();
    let saved = m.backup;
    m.bytes[0x6f] = 1;
    for a in [Enable, Restore] {
        assert_eq!(m.run(a), Err(Changed))
    }
    assert_eq!(m.writes, 1);
    assert_eq!(m.backup, saved)
}
#[test]
fn separate_confirmation() {
    let mut m = Mock::new();
    assert_eq!(execute(&mut m, Enable, |_| false), Err(Confirmation));
    assert_eq!(m.backup, None);
    m.run(Enable).unwrap();
    assert_eq!(execute(&mut m, Restore, |_| false), Err(Confirmation));
    assert_eq!(m.writes, 1)
}
#[test]
fn faults() {
    for (f, e, w) in [
        ("read", Read, 0),
        ("second", Read, 0),
        ("race", Changed, 0),
        ("swap", Changed, 0),
        ("save", Backup, 0),
        ("corrupt", Backup, 0),
        ("write", Write, 1),
        ("lost", Unverified, 1),
        ("final", Unverified, 1),
    ] {
        let mut m = Mock::new();
        m.fault = f;
        assert_eq!(m.run(Enable), Err(e));
        assert_eq!(m.writes, w);
        if w == 1 {
            assert!(m.backup.is_some())
        }
    }
}
#[test]
fn compatibility() {
    let mut m = Mock::new();
    m.rev = "Default string";
    assert_eq!(m.run(Enable), Err(Identity));
    m.rev = "V0.3";
    m.date = "2024-05-09";
    assert_eq!(m.run(Enable), Err(Identity));
    m.date = "2024-05-08";
    m.id = [0; 32];
    assert_eq!(m.run(Enable), Err(Identity));
    m.id = [7; 32];
    m.safe = false;
    assert_eq!(m.run(Enable), Err(Isolation));
    assert_eq!(m.reads, 0)
}
#[test]
fn restore_after_new_session() {
    let mut first = Mock::new();
    first.run(Enable).unwrap();
    let mut next = Mock::new();
    next.bytes = first.bytes;
    next.backup = first.backup;
    assert_eq!(next.run(Restore), Ok(Verified(0x6f)));
    assert_eq!(next.bytes, Mock::new().bytes);
}
#[test]
fn persistent_model() {
    use n100_sata_recovery::menu_lab;
    let folder = std::env::temp_dir().join(format!("menu-lab-{}", std::process::id()));
    std::fs::create_dir(&folder).unwrap();
    let path = folder.join("new.cmtest");
    menu_lab::file(&path).unwrap();
    let saved = std::fs::read(&path).unwrap();
    assert_eq!(&saved[..8], menu_lab::TAG);
    assert_eq!(&saved[44..46], &[INDEX, 0x37]);
    assert_eq!(&saved[46..], n100_sata_recovery::hash(&saved[8..46]));
    assert_eq!(menu_lab::file(&path), Err(Backup));
    assert_eq!(saved, std::fs::read(&path).unwrap());
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(folder).unwrap();
}
