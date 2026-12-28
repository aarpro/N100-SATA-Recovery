//! Linux x86-64 RTC NVMEM only. No arbitrary provider, register, value or retry.
use super::*;
const BUS: &str = "/sys/bus/nvmem/devices";
const NODE: &str = "cmos_nvram0";
const NOFOLLOW: i32 = 0x20000 | 0x800;
fn regular(path: &Path) -> Res<File> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err("Не обычный файл / invalid node".into());
    }
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(NOFOLLOW)
        .open(path)?;
    if !f.metadata()?.is_file() {
        return Err("Node type".into());
    }
    Ok(f)
}
fn sys_mount(mounts: &str) -> Res<String> {
    let mut root = None;
    for line in mounts.lines() {
        let Some((l, r)) = line.split_once(" - ") else {
            return Err("mountinfo".into());
        };
        let a: Vec<_> = l.split_whitespace().collect();
        if a.len() < 6 {
            return Err("mountinfo".into());
        }
        if a[4] == "/sys" {
            if a[3] != "/" || !r.starts_with("sysfs ") || root.is_some() {
                return Err("sysfs root".into());
            }
            root = Some(a[0].to_owned());
        }
        if [
            "/sys/devices",
            "/sys/bus",
            "/sys/class/rtc",
            "/sys/firmware/acpi",
            "/sys/kernel/notes",
        ]
        .iter()
        .any(|p| Path::new(a[4]).starts_with(p))
            || matches!(a[4], "/sys/class" | "/sys/kernel" | "/sys/firmware")
        {
            return Err("Подмена монтирования / nested sysfs mount".into());
        }
    }
    Ok(root.ok_or("sysfs")?)
}
fn bounded(path: &Path, n: u64) -> Res<Vec<u8>> {
    let mut b = Vec::new();
    regular(path)?.take(n + 1).read_to_end(&mut b)?;
    if b.len() as u64 > n {
        return Err("Table too large".into());
    }
    Ok(b)
}
fn alarms(data: &[u8]) -> Res<[u8; 3]> {
    if data.len() < 116
        || &data[..4] != b"FACP"
        || u32::from_le_bytes(data[4..8].try_into()?) as usize != data.len()
        || data.iter().fold(0u8, |s, b| s.wrapping_add(*b)) != 0
    {
        return Err("Некорректная FADT / invalid FADT".into());
    }
    Ok(data[106..109].try_into()?)
}
struct Provider {
    len: u64,
    ro: bool,
    alarm: [u8; 3],
}
fn discover() -> Res<Provider> {
    sys_mount(&text("/proc/self/mountinfo")?)?;
    let mut candidates = Vec::new();
    for entry in fs::read_dir(BUS)? {
        let e = entry?;
        if e.file_name().as_encoded_bytes().starts_with(b"cmos_nvram") {
            candidates.push(e.path())
        }
    }
    let link = Path::new(BUS).join(NODE);
    if candidates != [link.clone()] || !fs::symlink_metadata(&link)?.is_symlink() {
        return Err("Нет единственного cmos_nvram0 / no unique provider".into());
    }
    let dir = link.canonicalize()?;
    let parent = dir.parent().ok_or("parent")?;
    if !parent.starts_with("/sys/devices")
        || dir.file_name() != Some(NODE.as_ref())
        || dir.join("subsystem").canonicalize()? != Path::new("/sys/bus/nvmem")
        || parent.join("driver").canonicalize()? != Path::new("/sys/bus/pnp/drivers/rtc_cmos")
        || parent.join("subsystem").canonicalize()? != Path::new("/sys/bus/pnp")
        || !text(parent.join("id"))?
            .lines()
            .any(|s| s.eq_ignore_ascii_case("PNP0B00"))
        || !text(parent.join("firmware_node/hid"))?.eq_ignore_ascii_case("PNP0B00")
        || text(dir.join("type"))? != "Unknown"
    {
        return Err("Не подтверждён rtc_cmos PNP0B00 / provider mismatch".into());
    }
    let mut count = 0;
    for e in fs::read_dir("/sys/class/rtc")? {
        let p = e?.path();
        if p.join("device").canonicalize()? == parent
            && text(p.join("name"))?
                == format!(
                    "rtc_cmos {}",
                    parent.file_name().ok_or("parent")?.to_string_lossy()
                )
        {
            count += 1
        }
    }
    if count != 1 {
        return Err("RTC parent mismatch".into());
    }
    let path = dir.join("nvmem");
    let m = fs::symlink_metadata(&path)?;
    if !m.is_file() || !matches!(m.len(), 114 | 242) || m.uid() != 0 || m.mode() & 0o022 != 0 {
        return Err("NVMEM geometry/mode".into());
    }
    let ro = match text(dir.join("force_ro"))?.as_str() {
        "0" => m.mode() & 0o200 == 0,
        "1" => true,
        _ => return Err("force_ro ?".into()),
    };
    let table = bounded(Path::new("/sys/firmware/acpi/tables/FACP"), 4096)?;
    let alarm = alarms(&table)?;
    Ok(Provider { len: m.len(), ro, alarm })
}

// Live: probe metadata only. No SPI or DMI prerequisite and no CMOS data I/O.
pub(super) fn live_info() {
    println!("RTC NVMEM · проверка без чтения ячейки. Изменения через эту команду запрещены.");
    if !Path::new(BUS).join(NODE).is_symlink() {
        println!("Нет cmos_nvram0 на шине NVMEM.");
    } else {
        println!("Обнаружен cmos_nvram0.");
        match discover() {
            Ok(p) => println!(
                "rtc_cmos PNP0B00 · размер {} · только чтение={} · FADT без исключений={}",
                p.len,
                p.ro,
                p.alarm == [0; 3]
            ),
            Err(e) => println!("Поставщик или таблица RTC не подтверждены: {e}"),
        }
    }

}

// Separate from the SPI repair. Only the single owner-tested HCN100-MI2
// profile is supported. DMI blanks are NOT positive board identification:
// the physical label must be explicitly confirmed in the panel.
use n100_sata_recovery::bios::{self, Failure, Record, INDEX, ON};
use std::os::unix::fs::FileExt;
const CELL: u64 = (INDEX - 14) as u64;
const ROOT: &str = "/backup";
const SAVE: &str = "/backup/menu.cm01";

fn dmi_matches(board: &str, rev: &str, date: &str) -> bool {
    date == "05/08/2024"
        && ["HCN100-MI2", "Default string"].contains(&board)
        && ["V0.3", "0.3", "Default string"].contains(&rev)
}

fn supported() -> Res<()> {
    live::require_cpu()?;
    pci("0x54a4")?;
    pci("0x54d3")?;
    if text("/proc/sys/kernel/osrelease")? != "6.12.115-0-lts"
        || !dmi_matches(&text("/sys/class/dmi/id/board_name")?,
                        &text("/sys/class/dmi/id/board_version")?,
                        &text("/sys/class/dmi/id/bios_date")?) {
        return Err("unconfirmed board".into());
    }
    let provider = discover()?;
    if provider.ro || provider.alarm.contains(&INDEX) || CELL >= provider.len {
        return Err("unavailable RTC".into());
    }
    Ok(())
}

struct Rtc {
    file: File,
    key: bios::Id,
    mount: (String,String),
    confirmed: bool,
}
impl Rtc {
    fn stable(&self) -> Res<()> {
        supported()?;
        let path = Path::new(BUS).join(NODE).join("nvmem");
        let a = self.file.metadata()?;
        let b = regular(&path)?.metadata()?;
        if (a.dev(),a.ino()) != (b.dev(),b.ino()) || self.key != id()? || self.mount != live::store()? {
            return Err("changed".into());
        }
        Ok(())
    }
    fn byte(&self) -> Result<u8,Failure> {
        let mut a = [0];
        let mut b = [0];
        if self.file.read_at(&mut a,CELL).ok()!=Some(1) ||
           self.file.read_at(&mut b,CELL).ok()!=Some(1) || a!=b {
            return Err(Failure::Read);
        }
        Ok(a[0])
    }
}

impl bios::Session for Rtc {
    fn evidence(&self) -> Result<bios::Evidence<'_>,Failure> {
        if !self.confirmed { return Err(Failure::Confirmation); }
        self.stable().map_err(|_| Failure::Identity)?;
        // Physical label attestation plus the observed firmware date, checked above.
        Ok(bios::Evidence { model:"Chatreey N100", board:"HCN100-MI2", revision:"V0.3",
              bios_date:"2024-05-08", verified_id:Some(self.key), exclusive_byte_access:true })
    }
    fn read(&mut self, index:u8) -> Result<u8,Failure> {
        if index != INDEX { return Err(Failure::Isolation); }
        self.byte()
    }
    fn write_byte(&mut self, index:u8, value:u8) -> Result<(),Failure> {
        if index != INDEX || !self.confirmed { return Err(Failure::Isolation); }
        if self.file.write_at(&[value], CELL).ok()!=Some(1) { return Err(Failure::Write); }
        Ok(())
    }
    fn load(&mut self) -> Result<Option<Record>,Failure> {
        let path = Path::new(SAVE);
        if !path.try_exists().map_err(|_| Failure::Backup)? { return Ok(None); }
        let r: Record = bounded(path,102).map_err(|_| Failure::Backup)?.try_into().map_err(|_| Failure::Backup)?;
        if r[37] == ON || r != bios::record(self.key,r[37]) { return Err(Failure::Backup); }
        Ok(Some(r))
    }
    fn create_new(&mut self, data:Record) -> Result<(),Failure> {
        let save = || -> Res<()> {
            self.stable()?;
            let tmp = Path::new(ROOT).join(format!("menu-{}.tmp",boot()?));
            let mut f = private(&tmp)?;
            f.write_all(&data)?;
            f.sync_all()?;
            drop(f);
            live::publish(&tmp,Path::new(SAVE)).map_err(err)?;
            File::open(ROOT)?.sync_all()?;
            Ok(())
        };
        save().map_err(|_| Failure::Backup)
    }
}

fn choice(current:u8, original:Option<u8>) -> &'static str {
    match (current,original) {
        (ON,None) => "manual",
        (ON,Some(_)) => "restore",
        (v,Some(old)) if old != v => "changed",
        _ => "enable",
    }
}

pub(super) fn menu(op:&str) -> Res<()> {
    use bios::Session as _;
    let lock = File::open("/run")?;
    lock.try_lock()?;
    supported()?;
    let write = op != "menu-status";
    let path = Path::new(BUS).join(NODE).join("nvmem");
    let file = OpenOptions::new().read(true).write(write).custom_flags(NOFOLLOW).open(path)?;
    file.try_lock()?;
    let mut rtc = Rtc { file, key:id()?, mount:live::store()?, confirmed:false };
    let before = rtc.byte().map_err(|_| "read")?;
    let saved = rtc.load().map_err(|_| "backup")?;
    let kind = choice(before,saved.map(|r|r[37]));
    let challenge = hex(format!("{:?}:{:?}:{:?}:{before}",rtc.mount,rtc.key,saved).as_bytes());
    if !write {
        println!("{kind} {challenge}");
        return Ok(());
    }
    let mut ack=String::new();
    io::stdin().take(128).read_to_string(&mut ack)?;
    if ack != format!("HCN100-MI2 V0.3 {kind} {challenge}") {
        return Err("confirmation".into());
    }
    let (action,after) = match (op,kind,saved) {
        ("menu-enable","enable",_) => (bios::Action::Enable,ON),
        ("menu-restore","restore",Some(r)) => (bios::Action::Restore,r[37]),
        _ => return Err("stale".into()),
    };
    rtc.confirmed = true;
    let result = bios::execute(&mut rtc,action,|r| r.before==before && r.after==after);
    if result != Ok(bios::Outcome::Verified(after)) { return Err("unverified".into()); }
    println!("verified");
    Ok(())
}

#[test]
fn rtc_menu_guards() {
    assert_eq!(CELL,0x61);
    assert!(dmi_matches("HCN100-MI2","V0.3","05/08/2024"));
    assert!(!dmi_matches("HCN100-MI2","V0.4","05/08/2024"));
    assert!(!dmi_matches("Other","V0.3","05/08/2024"));
    assert!(!dmi_matches("Default string","Default string","11/29/2023"));
    assert_eq!(choice(ON,None),"manual");
    assert_eq!(choice(ON,Some(0x37)),"restore");
    assert_eq!(choice(0x37,Some(0x37)),"enable");
    assert_eq!(choice(0x38,Some(0x37)),"changed");
}
