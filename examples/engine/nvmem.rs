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
    println!("RTC NVMEM · проверка без чтения ячейки. Запись и возврат запрещены.");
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
    println!("Запись CMOS в этой сборке отключена. Доступ к 0x6F не доказан.");
}
