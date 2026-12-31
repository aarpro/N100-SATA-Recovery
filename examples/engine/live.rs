//! Live uses its own strict USB checks.
use super::*;

// A read-only session never needs to map the SATA controller's BAR5.
pub(super) const BACKUP_ONLY: u32 = 0;

// FAT32 has no hard links. Publish the verified staging file in one operation.
// Refuse an existing destination, including a spelling that differs only in case.
pub(super) fn publish(staging: &Path, target: &Path) -> backup::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    // Check Windows spelling independently of the kernel's VFAT name tables.
    // RENAME_NOREPLACE still protects against a race after this scan.
    let parent = target.parent().ok_or(Error::Destination)?;
    let wanted = target.file_name().ok_or(Error::Destination)?.as_bytes();
    for entry in fs::read_dir(parent).map_err(|_| Error::Destination)? {
        let name = entry.map_err(|_| Error::Destination)?.file_name();
        if name.as_bytes().eq_ignore_ascii_case(wanted) {
            return Err(Error::Exists);
        }
    }
    let old = CString::new(staging.as_os_str().as_bytes()).map_err(|_| Error::Destination)?;
    let new = CString::new(target.as_os_str().as_bytes()).map_err(|_| Error::Destination)?;
    // SAFETY: both NUL-terminated paths live through the synchronous syscall.
    // Use the Linux syscall directly because musl may lack a renameat2 wrapper.
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            old.as_ptr(),
            libc::AT_FDCWD,
            new.as_ptr(),
            1u32, // RENAME_NOREPLACE
        )
    };
    if result == 0 {
        Ok(())
    } else if io::Error::last_os_error().kind() == io::ErrorKind::AlreadyExists {
        Err(Error::Exists)
    } else {
        Err(Error::Create)
    }
}

// Only diagnostic reads and standalone copies may use the N150 path.
pub(super) fn read_origin() -> Res<Origin> {
    let cpu = cpu_name()?;
    let has = |model: &str| cpu.split_whitespace().any(|w| w == model);
    match (cpu.contains("Intel"), has("N100"), has("N150")) {
        (true, true, false) => Ok(Origin::LiveFlashrom),
        (true, false, true) => Ok(Origin::DiagnosticN150),
        _ => Err("Требуется Intel N100 / N150".into()),
    }
}

pub(super) fn require_cpu() -> Res<()> {
    if read_origin()? != Origin::LiveFlashrom {
        return Err("Требуется Intel N100".into());
    }
    Ok(())
}

// Capture BAR5 before the Linux AHCI driver claims it. Never unbind a driver.
// The log alone cannot authorize an operation. The two observations must agree.
const RAW: &str = "/run/nsr-pi.raw";
const CHECKED: &str = "/run/nsr-pi.checked";

fn tag(bdf: &str, value: u32) -> Res<String> {
    Ok(format!("{} {bdf} {value}", boot()?))
}

fn read_record(path: &str, bdf: &str) -> Res<u32> {
    let saved = text(path)?;
    for v in [1, 3] {
        if saved == tag(bdf, v)? {
            return Ok(v);
        }
    }
    Err("AHCI PI: stale boot or controller".into())
}

fn capture_pi() -> Res<()> {
    read_origin()?;
    let bdf = pci("0x54d3")?;
    let driver = format!("/sys/bus/pci/devices/{bdf}/driver");
    if Path::new(&driver).try_exists()? {
        return Err("AHCI already bound".into());
    }
    let mask = raw_pi(&bdf)?;
    if !matches!(mask, 1 | 3) || mask != raw_pi(&bdf)? {
        return Err("AHCI PI: invalid or unstable".into());
    }
    record(&mut private(Path::new(RAW))?, &tag(&bdf, mask)?)
}

fn driver_mask(log: &str, bdf: &str) -> Option<u32> {
    let prefix = format!("ahci {bdf}: ");
    let mut found = None;
    for line in log.lines() {
        let Some((_, msg)) = line.split_once(&prefix) else {
            continue;
        };
        let Some((count, mask)) = msg.split_once(" ports implemented (port mask 0x") else {
            continue;
        };
        let value = match (count, mask) {
            ("1/1" | "1/2", "1)" | "01)") => 1,
            ("2/2", "3)" | "03)") => 3,
            _ => return None,
        };
        if found.replace(value).is_some_and(|old| old != value) {
            return None;
        }
    }
    found
}

fn kernel_log() -> Res<String> {
    let out = Command::new("/bin/busybox").arg("dmesg").output()?;
    if !out.status.success() {
        return Err("AHCI: dmesg unavailable".into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn confirm_pi() -> Res<()> {
    let bdf = pci("0x54d3")?;
    require_ahci(&bdf)?;
    let value = read_record(RAW, &bdf)?;
    if driver_mask(&kernel_log()?, &bdf) != Some(value) {
        return Err("AHCI: BAR5 and driver mask not confirmed".into());
    }
    record(&mut private(Path::new(CHECKED))?, &tag(&bdf, value)?)
}

pub(super) fn verified_pi(bdf: &str) -> Res<u32> {
    if !Path::new(RAW).try_exists()? {
        return raw_pi(bdf);
    }
    require_ahci(bdf)?;
    let value = read_record(RAW, bdf)?;
    if read_record(CHECKED, bdf)? != value {
        return Err("AHCI PI: inconsistent capture".into());
    }
    Ok(value)
}

#[test]
fn matching_driver_only() {
    let one = "ahci 0000:00:17.0: 1/2 ports implemented (port mask 0x1)";
    let two = "ahci 0000:00:17.0: 2/2 ports implemented (port mask 0x3)";
    let bdf = "0000:00:17.0";
    assert_eq!(driver_mask(one, bdf), Some(1));
    assert_eq!(driver_mask(two, bdf), Some(3));
    assert_eq!(driver_mask(one, "0000:00:18.0"), None);
    assert_eq!(driver_mask(&format!("{one}\n{two}"), bdf), None);
    assert_eq!(driver_mask(&two.replace("0x3", "0x1"), bdf), None);
}

pub(super) fn run(args: &[String]) -> Res<()> {
    match args {
        [op] if op == "capture-pi" => capture_pi(),
        [op] if op == "confirm-pi" => confirm_pi(),
        [op] if matches!(op.as_str(),"menu-status" | "menu-enable" | "menu-restore" | "menu-disable") => nvmem::menu(op),
        [op] if op == "rtc-info" => {
            nvmem::live_info();
            Ok(())
        }
        [op, path] if op == "bios-model" => {
            n100_sata_recovery::menu_lab::file(Path::new(path)).map_err(|e| format!("{e:?}"))?;
            println!("{}", n100_sata_recovery::menu_lab::OK);
            Ok(())
        }
        [op, d, f] if matches!(op.as_str(), "fd-simulate" | "fd-simulate-a") => {
            simulate(Path::new(d), f, op.trim_start_matches("fd-"), true)
        }
        [op] if matches!(op.as_str(), "boot-state" | "diagnose" | "fix" | "restore" | "backup") => physical(op),
        _ => Err("Live: команда недоступна".into()),
    }
}

// Verify the same mount and USB parent on every Session check. No network fallback.
pub(super) fn store() -> Res<(String, String)> {
    let check = Command::new("/bin/live")
        .arg("check")
        .env_clear()
        .output()?;
    if !check.status.success() || check.stdout.is_empty() {
        return Err("USB Live изменён или нет места".into());
    }
    Ok((hex(&check.stdout), boot()?))
}
fn identify(spi: &str) -> Res<bool> {
    let report = String::from_utf8(call("identify", spi, Path::new("/"), None)?)?;
    println!("SPI · {report}");
    let supported = report.ends_with(" check=SFDP profile=supported");
    if !supported {
        let reason = report.split_whitespace().find_map(|s| s.strip_prefix("check="));
        println!("{}", match reason {
            Some("status" | "status-write") => "Микросхема занята или требуется проверка защиты записи.",
            Some("controller") => "Параметры контроллера SPI не соответствуют микросхеме.",
            Some("jedec" | "chip-conflict") => "Не удалось подтвердить параметры микросхемы SPI.",
            _ => "По таблице SFDP не удалось подтвердить совместимость для записи.",
        });
    }
    Ok(supported)
}

fn diagnose() -> Res<()> {
    let cpu = read_origin();
    if matches!(&cpu, Ok(Origin::DiagnosticN150)) {
        println!("Intel N150 · только чтение");
    } else if cpu.is_ok() {
        println!("Intel N100 · сверка дескриптора при чтении SPI");
    }
    // Never echo arbitrary DMI strings or device identifiers into reports.
    if let Ok(board) = text("/sys/class/dmi/id/board_name") {
        match board.trim().to_ascii_uppercase().as_str() {
            "HCN100-MI2" => println!("Board HCN100-MI2"),
            "WTR R1" => println!("Board WTR R1"),
            _ => {}
        }
    }
    if let Ok(date) = text("/sys/class/dmi/id/bios_date") {
        let date = date.trim();
        if date.len() == 10 && date.bytes().enumerate().all(|(i,b)| {
            if i == 2 || i == 5 { b == b'/' } else { b.is_ascii_digit() }
        }) {
            println!("BIOS {date}");
        }
    }
    let spi = pci("0x54a4");
    println!("PCI · единственный SPI 54a4={}", spi.is_ok());
    let observation = pci("0x54d3").and_then(|ahci| {
        pi(&ahci).map_err(|e| format!("чтение AHCI BAR5 через nsr-io: {e}").into())
    });
    if observation.is_ok() && Path::new(CHECKED).exists() {
        println!("AHCI: BAR5 + Linux (boot)");
    }
    match &observation {
        Ok(1) => println!("AHCI PI=0x01 · реализован порт 0"),
        Ok(3) => println!("AHCI PI=0x03 · реализованы порты 0 и 1"),
        Ok(v @ (0 | u32::MAX)) => println!("AHCI PI недоступна: недостоверное значение {v:#010x}"),
        Ok(v) => println!("AHCI PI={v:#010x} · вне профиля"),
        Err(e) => println!("AHCI PI недоступна: {e}"),
    }
    let origin = cpu?;
    let spi = spi?;
    if !matches!(observation, Ok(1 | 3)) {
        println!("Резервная копия не требует чтения маски SATA");
    }
    let flags = String::from_utf8(call("status", &spi, Path::new("/"), None)?)?;
    println!("{flags}");
    if origin == Origin::DiagnosticN150 {
        if flags.split_whitespace().any(|f| f == "read=1") {
            let sector = call("read-sector", &spi, Path::new("/"), None)?;
            if sector.len() != SIZE || sector != call("read-sector", &spi, Path::new("/"), None)? {
                return Err("SPI read mismatch".into());
            }
            println!("FD SHA256={} SATA[128,1fa,1fc]={:02x}/{:02x}/{:02x}",
                hex(&sector), sector[0x128], sector[0x1fa], sector[0x1fc]);
            let report = String::from_utf8(call("identify", &spi, Path::new("/"), None)?)?;
            println!("SPI · {}", report.replace("profile=supported", "profile=read-only"));
        }
        return Ok(());
    }
    if flags.split_whitespace().any(|f| f == "read=1")
        && identify(&spi)?
        && flags.split_whitespace().any(|f| f == "enable_on_write=1")
    {
        println!("SPI · разрешение записи запрашивается после подтверждения");
    }
    Ok(())
}

fn live_session(spi: String, ahci: String, ports: u32) -> Res<Session> {
    let device = id()?;
    let dir = PathBuf::from("/backup");
    let mount = store()?;
    let m = dir.metadata()?;
    Ok(Session {
        model: None,
        dir,
        ctx: Context {
            device,
            origin: Origin::LiveFlashrom,
        },
        spi,
        ahci,
        ports,
        mount,
        boot: boot()?,
        dev: m.dev(),
        ino: m.ino(),
    })
}

// Run once before serving requests. No backup, journal entry or write command.
// A missing USB history or port mask never determines the descriptor state.
fn boot_state(spi: String, ahci: String) -> Res<()> {
    let read = || call("read-sector", &spi, Path::new("/"), None);
    let first = read()?;
    if first.len() != SIZE || first != read()? {
        return Err("SPI read mismatch".into());
    }
    let state = match inspect(&first) {
        Ok(State::Corrected) => "B",
        Ok(State::Original) => "A",
        _ => "?",
    };
    let check = || -> Res<&'static str> {
        let s = live_session(spi, ahci, BACKUP_ONLY)?;
        let route = history::scan(&s, None, false)?;
        let Some(last) = route.previous else { return Ok("none") };
        if route.last_boot.as_deref() == Some(&s.boot) {
            return Ok("pending");
        }
        let rollback = last.starts_with("restore-");
        if state != if rollback { "A" } else { "B" } {
            return Ok("mismatch");
        }
        // Verify hardware observation against the driver's record for this boot.
        require_ahci(&s.ahci)?;
        let mask = pi(&s.ahci)?;
        if driver_mask(&kernel_log()?, &s.ahci) != Some(mask) {
            return Ok("unverified");
        }
        Ok(match (rollback, mask) {
            (false, 3) => "restored",
            (false, 1) => "missing",
            (true, 1) => "rolled-back",
            _ => "mismatch",
        })
    };
    println!("{state} {}", check().unwrap_or("unverified"));
    Ok(())
}

fn physical(op: &str) -> Res<()> {
    let lock = File::open("/run")?;
    lock.try_lock()?;
    if op == "diagnose" {
        return diagnose();
    }
    let origin = if op == "backup" {
        read_origin()?
    } else {
        require_cpu()?;
        Origin::LiveFlashrom
    };
    let spi = pci("0x54a4")?;
    let ahci = pci("0x54d3")?;
    if op == "boot-state" {
        return boot_state(spi, ahci);
    }
    let ports = if op == "backup" {
        BACKUP_ONLY
    } else {
        match pi(&ahci)? {
            v @ (1 | 3) => v,
            _ => return Err("PI вне профиля".into()),
        }
    };
    let flags = String::from_utf8(call("status", &spi, Path::new("/"), None)?)?;
    let model = if origin == Origin::DiagnosticN150 { "N150" } else { "N100" };
    println!("Intel {model} · {flags}");
    let mut s = live_session(spi, ahci, ports)?;
    s.ctx.origin = origin;
    if !flags.split_whitespace().any(|v| v == "read=1") {
        return Err("SPI read blocked".into());
    }
    // Reject unsupported writes before creating a journal or prompting.
    if origin != Origin::DiagnosticN150 && !identify(&s.spi)? && op != "backup" {
        return Err("Доступно только сохранение копии BIOS.".into());
    }
    if op == "backup" {
        // Preserve earlier manual copies even after a second save on the same USB.
        for i in 0..=999999 {
            let n = if i == 0 {
                String::from("backup")
            } else {
                format!("backup-{i:06}")
            };
            let used = |ext| s.dir.join(format!("{n}.{ext}")).try_exists();
            if !used("nsr")? && !used("log")? {
                return execute(&mut s, &n, Action::Backup);
            }
        }
        return Err("USB: backup limit".into());
    }
    let route = history::scan(&s, None, op == "restore")?;
    if route.last_boot.as_deref() == Some(&s.boot) {
        return Err("Требуется холодный запуск".into());
    }
    if op == "fix" && ports == 3 {
        let a = s.read()?;
        s.check_now()?;
        if a == s.read()? && inspect(&a) == Ok(State::Corrected) {
            println!("Уже исправлено");
            return Ok(());
        }
        return Err("Оба порта реализованы. Запись запрещена".into());
    }
    let flag = |name| flags.split_whitespace().any(|item| item == name);
    if !(flag("control_ok=1") || flag("enable_on_write=1")) || !flag("descriptor=1") {
        return Err("BCR / FRAP / PR / HSFS".into());
    }
    check_disks(&s.ahci)?;
    let restore = matches!(route.action(), Action::Own(_) | Action::Revert);
    if restore != (op == "restore") || ports != if restore { 3 } else { 1 } {
        return Err("История и состояние портов не разрешают эту операцию".into());
    }
    let before = s.read()?;
    if inspect(&before) == Ok(State::Unknown) {
        return Err("Дескриптор SPI отличается от эталона N100. Запись запрещена".into());
    }
    match route.action() {
        Action::Initial => {
            initial(&before)?;
        }
        Action::Revert => {
            original_from_b(&before)?;
        }
        Action::Own(n) | Action::Fix(n) => {
            previous(&s, n, &before, restore)?;
        }
        _ => unreachable!(),
    }
    execute(&mut s, &route.name, route.action())
}

pub(super) fn require_ahci(bdf: &str) -> Res<()> {
    let driver = PathBuf::from(format!("/sys/bus/pci/devices/{bdf}/driver"))
        .canonicalize()
        .map_err(|_| "Не подтверждено обнаружение SATA-дисков драйвером AHCI")?;
    if driver != Path::new("/sys/bus/pci/drivers/ahci") {
        return Err("AHCI driver".into());
    }
    Ok(())
}
