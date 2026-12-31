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
// Some N100 boards register the legacy CMOS clock as an x86 platform
// device, without a PNP node. Do not treat a failed PNP check as a fallback.
fn platform_rtc(parent: &Path, bus: &Path, driver: &Path, alias: &str) -> bool {
    parent == Path::new("/sys/devices/platform/rtc_cmos")
        && bus == Path::new("/sys/bus/platform")
        && driver == Path::new("/sys/bus/platform/drivers/rtc_cmos")
        && alias == "platform:rtc_cmos"
}

struct Provider {
    source: &'static str,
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
        || text(dir.join("type"))? != "Unknown"
    {
        return Err("Не подтверждён rtc_cmos / provider mismatch".into());
    }
    let bus = parent.join("subsystem").canonicalize()?;
    let driver = parent.join("driver").canonicalize()?;
    let source = if bus == Path::new("/sys/bus/pnp") {
        if driver != Path::new("/sys/bus/pnp/drivers/rtc_cmos")
            || !text(parent.join("id"))?
                .lines()
                .any(|s| s.eq_ignore_ascii_case("PNP0B00"))
            || (parent.join("firmware_node/hid").try_exists()?
                && !text(parent.join("firmware_node/hid"))?.eq_ignore_ascii_case("PNP0B00"))
        {
            return Err("Не подтверждён rtc_cmos PNP0B00 / provider mismatch".into());
        }
        "PNP0B00"
    } else if platform_rtc(parent, &bus, &driver, &text(parent.join("modalias"))?) {
        "platform"
    } else {
        return Err("Не подтверждён rtc_cmos / provider mismatch".into());
    };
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
    Ok(Provider {
        source,
        len: m.len(),
        ro,
        alarm,
    })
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
                "rtc_cmos {} · размер {} · только чтение={} · FADT без исключений={}",
                p.source,
                p.len,
                p.ro,
                p.alarm == [0; 3]
            ),
            Err(e) => println!("Поставщик или таблица RTC не подтверждены: {e}"),
        }
    }
}

// Separate from SATA writes. Recheck the firmware on each explicit action.
use n100_sata_recovery::bios::{self, Failure, Record, INDEX, ON};
use std::os::unix::fs::FileExt;
const CELL: u64 = (INDEX - 14) as u64;
const ROOT: &str = "/backup";
const SAVE: &str = "/backup/menu.cm01";

fn proof() -> Res<String> {
    live::require_cpu().map_err(|_| "cpu")?;
    let spi = pci("0x54a4").map_err(|_| "pci")?;
    pci("0x54d3").map_err(|_| "pci")?;
    let image = call("read", &spi, Path::new("/"), None).map_err(|_| "spi")?;
    Ok(menu_probe::check(&image)?)
}

fn supported() -> Res<()> {
    if !Path::new(BUS).join(NODE).is_symlink() {
        return Err("rtc-missing".into());
    }
    let provider = discover().map_err(|e| match e.to_string().as_str() {
        "NVMEM geometry/mode" | "Некорректная FADT / invalid FADT" => "rtc-layout",
        _ => "rtc-provider",
    })?;
    if provider.ro {
        return Err("rtc-protected".into());
    }
    if provider.alarm.contains(&INDEX) || CELL >= provider.len {
        return Err("rtc-layout".into());
    }
    Ok(())
}

struct Rtc {
    file: File,
    key: bios::Id,
    mount: (String, String),
    confirmed: bool,
}
impl Rtc {
    fn stable(&self) -> Res<()> {
        supported()?;
        let path = Path::new(BUS).join(NODE).join("nvmem");
        let a = self.file.metadata()?;
        let b = regular(&path)?.metadata()?;
        if (a.dev(), a.ino()) != (b.dev(), b.ino())
            || self.key != id()?
            || self.mount != live::store()?
        {
            return Err("changed".into());
        }
        Ok(())
    }
    fn byte(&self) -> Result<u8, Failure> {
        let mut a = [0];
        let mut b = [0];
        if self.file.read_at(&mut a, CELL).ok() != Some(1)
            || self.file.read_at(&mut b, CELL).ok() != Some(1)
            || a != b
        {
            return Err(Failure::Read);
        }
        Ok(a[0])
    }
}

impl bios::Session for Rtc {
    fn evidence(&self) -> Result<bios::Evidence, Failure> {
        if !self.confirmed {
            return Err(Failure::Confirmation);
        }
        self.stable().map_err(|_| Failure::Identity)?;
        Ok(bios::Evidence {
            mechanism_verified: self.confirmed,
            verified_id: Some(self.key),
            exclusive_byte_access: true,
        })
    }
    fn read(&mut self, index: u8) -> Result<u8, Failure> {
        if index != INDEX {
            return Err(Failure::Isolation);
        }
        self.byte()
    }
    fn write_byte(&mut self, index: u8, value: u8) -> Result<(), Failure> {
        if index != INDEX || !self.confirmed {
            return Err(Failure::Isolation);
        }
        if self.file.write_at(&[value], CELL).ok() != Some(1) {
            return Err(Failure::Write);
        }
        Ok(())
    }
    fn load(&mut self) -> Result<Option<Record>, Failure> {
        let path = Path::new(SAVE);
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Ok(m) if m.is_file() => {}
            _ => return Err(Failure::Backup),
        }
        let r: Record = bounded(path, 102)
            .map_err(|_| Failure::Backup)?
            .try_into()
            .map_err(|_| Failure::Backup)?;
        if r[37] == ON || r != bios::record(self.key, r[37]) {
            return Err(Failure::Backup);
        }
        Ok(Some(r))
    }
    fn create_new(&mut self, data: Record) -> Result<(), Failure> {
        let save = || -> Res<()> {
            self.stable()?;
            let tmp = Path::new(ROOT).join(format!("menu-{}.tmp", boot()?));
            let mut f = private(&tmp)?;
            f.write_all(&data)?;
            f.sync_all()?;
            drop(f);
            live::publish(&tmp, Path::new(SAVE)).map_err(err)?;
            File::open(ROOT)?.sync_all()?;
            Ok(())
        };
        save().map_err(|_| Failure::Backup)
    }
}

fn choice(current: u8, original: Option<u8>) -> &'static str {
    match (current, original) {
        (ON, None) => "manual",
        (ON, Some(_)) => "restore",
        (v, Some(old)) if old != v => "changed",
        _ => "enable",
    }
}

pub(super) fn menu(op: &str) -> Res<()> {
    let result = run_menu(op);
    if op != "menu-status" {
        return result;
    }
    if let Err(e) = result {
        // Only fixed reason codes cross the UI boundary.
        let code = e.to_string();
        println!(
            "{}",
            match code.as_str() {
                "cpu" | "pci" | "spi" | "volume" | "descriptor" | "forms" | "callback"
                | "rtc-missing" | "rtc-provider" | "rtc-read" | "rtc-layout" | "rtc-protected"
                | "rtc-access" | "identity" | "backup" | "usb" | "busy" => &code,
                _ => "unavailable",
            }
        );
    }
    Ok(())
}

fn run_menu(op: &str) -> Res<()> {
    use bios::Session as _;
    let lock = File::open("/run")?;
    lock.try_lock().map_err(|_| "busy")?;
    let firmware = proof()?;
    supported()?;
    let write = op != "menu-status";
    let path = Path::new(BUS).join(NODE).join("nvmem");
    let file = OpenOptions::new()
        .read(true)
        .write(write)
        .custom_flags(NOFOLLOW)
        .open(path)
        .map_err(|_| "rtc-access")?;
    file.try_lock().map_err(|_| "busy")?;
    let mut rtc = Rtc {
        file,
        key: id().map_err(|_| "identity")?,
        mount: live::store().map_err(|_| "usb")?,
        confirmed: false,
    };
    let before = rtc.byte().map_err(|_| "rtc-read")?;
    let saved = rtc.load().map_err(|_| "backup")?;
    let kind = choice(before, saved.map(|r| r[37]));
    let challenge = hex(format!(
        "{firmware}:{:?}:{:?}:{:?}:{before}",
        rtc.mount, rtc.key, saved
    )
    .as_bytes());
    if !write {
        println!("{kind} {challenge}");
        return Ok(());
    }
    let mut ack = String::new();
    io::stdin().take(128).read_to_string(&mut ack)?;
    if ack != format!("CMOS {kind} {challenge}") {
        return Err("confirmation".into());
    }
    let key = rtc.key;
    rtc.confirmed = true;
    let (result, after) = match (op, kind, saved) {
        ("menu-disable", "manual", None) => (
            bios::disable_without_backup(&mut rtc, |id, from, to| {
                id == key && from == before && to == bios::OFF
            }),
            bios::OFF,
        ),
        ("menu-enable", "enable", _) => (
            bios::execute(&mut rtc, bios::Action::Enable, |r| r.before == before && r.after == ON),
            ON,
        ),
        ("menu-restore", "restore", Some(old)) => (
            bios::execute(&mut rtc, bios::Action::Restore, |r| r.before == before && r.after == old[37]),
            old[37],
        ),
        _ => return Err("stale".into()),
    };
    if result != Ok(bios::Outcome::Verified(after)) {
        return Err("unverified".into());
    }
    println!("verified");
    Ok(())
}

#[test]
fn rtc_menu_guards() {
    assert_eq!(CELL, 0x61);
    assert_eq!(choice(ON, None), "manual");
    assert_eq!(choice(ON, Some(0x37)), "restore");
    assert_eq!(choice(0x37, Some(0x37)), "enable");
    assert_eq!(choice(0x38, Some(0x37)), "changed");
}

#[test]
fn platform_clock_identity() {
    let parent = Path::new("/sys/devices/platform/rtc_cmos");
    let bus = Path::new("/sys/bus/platform");
    let driver = Path::new("/sys/bus/platform/drivers/rtc_cmos");
    let alias = "platform:rtc_cmos";
    assert!(platform_rtc(parent, bus, driver, alias));
    assert!(!platform_rtc(
        Path::new("/sys/devices/platform/rtc0"),
        bus,
        driver,
        alias
    ));
    assert!(!platform_rtc(
        parent,
        Path::new("/sys/bus/pnp"),
        driver,
        alias
    ));
    assert!(!platform_rtc(
        parent,
        bus,
        Path::new("/sys/bus/platform/drivers/rtc"),
        alias
    ));
    assert!(!platform_rtc(parent, bus, driver, "platform:other"));
}
