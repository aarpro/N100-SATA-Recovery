mod menu_probe;
mod history;
mod live;
mod nvmem;
use n100_sata_recovery::{
    backup::{
        self,
        inventory::device_id,
        Context, Error, Origin, Reader,
    },
    hash, inspect, plan, Sector, State, EDITS, FULL, SIZE,
};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
        io::AsRawFd,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
type Res<T> = Result<T, Box<dyn std::error::Error>>;
fn err(e: Error) -> String {
    format!("{e:?}")
}
fn hex(b: &[u8]) -> String {
    String::from_utf8(hash(b).to_vec()).unwrap()
}
fn text(p: impl AsRef<Path>) -> Res<String> {
    Ok(fs::read_to_string(p)?.trim().to_string())
}
fn private(path: &Path) -> Res<File> {
    Ok(OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?)
}
fn record(f: &mut File, line: &str) -> Res<()> {
    writeln!(f, "{line}")?;
    f.sync_all()?;
    Ok(())
}
fn confirm(word: &str) -> Res<()> {
    print!("Введите точно / Confirm: {word}\n> ");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    if line.trim() != word {
        return Err("Нет подтверждения / cancelled".into());
    }
    Ok(())
}
fn pci(id: &str) -> Res<String> {
    let mut matches = Vec::new();
    for p in fs::read_dir("/sys/bus/pci/devices")? {
        let p = p?.path();
        if text(p.join("vendor"))? == "0x8086" && text(p.join("device"))? == id {
            matches.push(p.file_name().unwrap().to_string_lossy().to_string())
        }
    }
    if matches.len() != 1 {
        return Err(format!("PCI 8086:{id}, найдено {}", matches.len()).into());
    }
    Ok(matches.remove(0))
}
fn cpu_name() -> Res<String> {
    Ok(text("/proc/cpuinfo")?
        .lines()
        .find(|s| s.starts_with("model name"))
        .ok_or("CPU")?
        .to_string())
}
fn id() -> Res<[u8; 32]> {
    let uuid = text("/sys/class/dmi/id/product_uuid").unwrap_or_default();
    // Use permanent on-board Intel Ethernet identity when DMI contains placeholders.
    let mut ids = Vec::new();
    for e in fs::read_dir("/sys/class/net")? {
        let p = e?.path();
        if text(p.join("device/vendor")).as_deref().ok() == Some("0x8086")
            && text(p.join("type"))? == "1"
            && text(p.join("addr_assign_type"))? == "0"
            && text(p.join("device/class"))?.starts_with("0x0200")
        {
            let mac = text(p.join("address"))?;
            if device_id(&mac).is_ok() {
                ids.push(mac)
            }
        }
    }
    ids.sort();
    ids.dedup();
    if ids.is_empty() {
        return Ok(device_id(&uuid).map_err(err)?);
    }
    let mut fingerprint = [0; 32];
    fingerprint.copy_from_slice(&hash(ids.join("|").as_bytes())[..32]);
    Ok(fingerprint)
}
fn helper() -> Res<(File, PathBuf)> {
    let file = File::open(std::env::current_exe()?.with_file_name("nsr-io"))?;
    let mut bytes = Vec::new();
    (&file).take(4000000).read_to_end(&mut bytes)?;
    if Some(hex(&bytes).as_str()) != option_env!("NSR_IO_HASH") {
        return Err("nsr-io: несовпадение сборки".into());
    }
    let p = PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()));
    Ok((file, p))
}
fn child_dir<'a>(bdf: &str, dir: &'a Path) -> &'a Path {
    if bdf == "dummy" {
        dir
    } else {
        Path::new("/")
    }
}
#[test]
fn physical_child_never_uses_share() {
    let absent = Path::new("/missing-share");
    assert_eq!(child_dir("0000:00:1f.5", absent), Path::new("/"));
    assert_eq!(child_dir("dummy", absent), absent);
}
fn call(cmd: &str, bdf: &str, dir: &Path, input: Option<(&[u8], &Sector)>) -> Res<Vec<u8>> {
    let (_handle, path) = helper()?;
    if bdf == "dummy" {
        println!("DUMMY I/O {cmd}");
    }
    let cmd = if cmd == "descriptor" && bdf != "dummy" {
        "descriptor-live"
    } else {
        cmd
    };
    let mut child = Command::new(path)
        .env_clear()
        // Only flashrom dummy uses a relative image file. Physical I/O is pipe-only.
        .current_dir(child_dir(bdf, dir))
        .args([cmd, bdf])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut pipe = child.stdin.take().ok_or("pipe")?;
    let sent = if let Some((before, target)) = input {
        pipe.write_all(before).and_then(|_| pipe.write_all(target))
    } else {
        Ok(())
    };
    drop(pipe);
    let output = child.wait_with_output()?;
    if !output.status.success() {
        let detail = match output.status.code() {
            Some(19) => "Не удалось определить одну микросхему SPI объёмом 16 МиБ с секторами 4 КиБ. Проверьте JEDEC и параметры SPI.",
            Some(20) => "Ошибка чтения содержимого SPI.",
            Some(28) => "Запись для этой микросхемы SPI не поддерживается.",
            _ => return Err(format!("nsr-io {cmd}: {}", output.status).into()),
        };
        return Err(format!("{detail} (nsr-io {cmd}: {})", output.status).into());
    }
    sent?;
    Ok(output.stdout)
}
fn pi(ahci: &str) -> Res<u32> {
    live::verified_pi(ahci)
}
fn raw_pi(ahci: &str) -> Res<u32> {
    Ok(String::from_utf8(call("pi", ahci, Path::new("/"), None)?)?
        .trim()
        .parse()?)
}
fn boot() -> Res<String> {
    Ok(hex(text("/proc/sys/kernel/random/boot_id")?.as_bytes()))
}
fn check_disks(ahci: &str) -> Res<bool> {
    live::require_ahci(ahci)?;
    let mut attached = false;
    for e in fs::read_dir("/sys/block")? {
        if e?
            .path()
            .canonicalize()?
            .components()
            .any(|v| v.as_os_str() == ahci)
        {
            attached = true;
        }
    }
    Ok(attached)
}
#[derive(PartialEq, Clone, Copy)]
enum Model {
    Normal,
    Lost,
    Failed,
    LateError,
}
struct Session {
    model: Option<(PathBuf, Model)>,
    dir: PathBuf,
    ctx: Context,
    spi: String,
    ahci: String,
    ports: u32,
    mount: (String, String),
    boot: String,
    dev: u64,
    ino: u64,
}
impl Session {
    fn dummy(&self) -> bool {
        self.ctx.origin == Origin::LiveDummy
    }
    fn io_dir(&self) -> &Path {
        match &self.model {
            Some((path, _)) => path,
            None => Path::new("/"),
        }
    }
    fn check_now(&self) -> Res<()> {
        let m = fs::metadata(&self.dir)?;
        if (m.dev(), m.ino()) != (self.dev, self.ino) {
            return Err("Изменён каталог".into());
        }
        if self.dummy() {
            return Ok(());
        }
        if self.ctx.origin == Origin::DiagnosticN150 {
            if self.ports != live::BACKUP_ONLY || live::read_origin()? != self.ctx.origin {
                return Err("N150: read only".into());
            }
        } else {
            live::require_cpu()?;
        }
        let check_pi = self.ports != live::BACKUP_ONLY;
        if id()? != self.ctx.device
            || pci("0x54a4")? != self.spi
            || pci("0x54d3")? != self.ahci
            || (check_pi && pi(&self.ahci)? != self.ports)
            || self.boot != boot()?
            || live::store()? != self.mount
        {
            return Err("Изменились условия стенда".into());
        }
        Ok(())
    }
    fn read(&self) -> Res<Vec<u8>> {
        let data = call("read", &self.spi, self.io_dir(), None)?;
        if data.len() != FULL {
            return Err("Неполное чтение".into());
        }
        Ok(data)
    }
}
// Progress is advisory. A failed status notification must never skip verification.
fn live_stage(s: &Session, stage: &str) {
    if !s.dummy() {
        let _ = writeln!(io::stdout(), "@NSR:{stage}");
    }
}

impl Reader for Session {
    fn check(&mut self, parent: &Path) -> backup::Result<Context> {
        if parent != self.dir {
            return Err(Error::Destination);
        }
        self.check_now().map_err(|_| Error::Changed)?;
        Ok(self.ctx)
    }
    fn read_full(&mut self, pass: u8) -> backup::Result<Vec<u8>> {
        live_stage(self, if pass == 1 { "read1" } else { "read2" });
        let data = self.read().map_err(|e| {
            eprintln!("{e}");
            Error::Read(pass)
        })?;
        if pass == 2 {
            live_stage(self, "save");
        }
        Ok(data)
    }
}
fn name(n: &str) -> Res<&str> {
    if n.is_empty()
        || n.len() > 80
        || n.starts_with('.')
        || !n
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    {
        return Err("Имя файла / invalid name".into());
    }
    Ok(n)
}
struct Import<'a> {
    s: &'a Session,
    path: PathBuf,
    sha: &'a str,
    ctx: Context,
}
impl Reader for Import<'_> {
    fn check(&mut self, parent: &Path) -> backup::Result<Context> {
        if parent != self.s.dir {
            return Err(Error::Destination);
        }
        self.s.check_now().map_err(|_| Error::Changed)?;
        Ok(self.ctx)
    }
    fn read_full(&mut self, _: u8) -> backup::Result<Vec<u8>> {
        if !fs::symlink_metadata(&self.path).is_ok_and(|m| m.is_file() && m.len() == FULL as u64) {
            return Err(Error::Length);
        }
        let mut bytes = vec![];
        OpenOptions::new()
            .read(true)
            .custom_flags(0x20000 | 0x800)
            .open(&self.path)
            .and_then(|f| f.take(FULL as u64 + 1).read_to_end(&mut bytes))
            .map_err(|_| Error::Reopen)?;
        if hex(&bytes) != self.sha {
            return Err(Error::Foreign);
        }
        Ok(bytes)
    }
}
enum Action<'a> {
    Backup,
    Restore(&'a str, &'a str),
    Fix(&'a str),
    Initial,
    Revert,
    Own(&'a str),
}
fn initial(before: &[u8]) -> Res<Sector> {
    plan(before)
        .map_err(|_| "A")?
        .ok_or_else(|| "Уже исправлено / already fixed".into())
}
// Only Live may start with a manually corrected B and no earlier A.
// Both descriptor hashes must match and the forward plan must reproduce B.
fn original_from_b(before: &[u8]) -> Res<Sector> {
    if before.len() != FULL || inspect(before) != Ok(State::Corrected) {
        return Err("Требуется / need B + PI=03".into());
    }
    let mut out = [0; SIZE];
    out.copy_from_slice(&before[..SIZE]);
    for (i, a, _, mask) in EDITS {
        out[i] = (out[i] & !mask) | (a & mask);
    }
    if inspect(&out) != Ok(State::Original) || initial(&out)?[..] != before[..SIZE] {
        return Err("B -> A -> B: SHA256".into());
    }
    Ok(out)
}
// Verify the saved image, the completed transition and the intervening boot.
// Only the descriptor is reusable. The current tail may have changed on boot.
fn previous(s: &Session, n: &str, before: &[u8], restore: bool) -> Res<Sector> {
    let base = s.dir.join(format!("{}.nsr", name(n)?));
    let old = backup::payload(&base, s.ctx).map_err(err)?;
    let log_path = base.with_extension("log");
    let meta = fs::symlink_metadata(&log_path)?;
    if !meta.is_file() || meta.len() > 512 {
        return Err("Invalid journal".into());
    }
    let log = text(log_path)?;
    let mut lines: Vec<_> = log.lines().collect();
    if !s.dummy()
        && lines.len() == 5
        && lines[2].starts_with(&format!("LIVE1 {n} "))
    {
        lines.remove(2);
    }
    let [boot_id, sha, op, done] = lines[..] else {
        return Err("Нет успешной операции / missing record".into());
    };
    let mut expected = old.clone();
    for (i, a, b, _) in EDITS {
        expected[i] = if restore { b } else { a }
    }
    let valid = if restore {
        op == "FIX-B"
            && inspect(&old) == Ok(State::Original)
            && inspect(before) == Ok(State::Corrected)
    } else {
        op == "RESTORE-A"
            && inspect(&old) == Ok(State::Corrected)
            && inspect(before) == Ok(State::Original)
    };
    if !valid
        || boot_id.len() != 64
        || !boot_id.bytes().all(|c| c.is_ascii_hexdigit())
        || boot_id == s.boot
        || sha != hex(&old)
        || done != format!("OK {}", hex(&expected))
        || expected[..SIZE] != before[..SIZE]
        || old[0x800000..] != before[0x800000..]
    {
        return Err("Другая копия или требуется холодный запуск / previous backup or boot".into());
    }
    if restore {
        Ok(backup::import_sector(before, &old, sha.as_bytes()).map_err(err)?)
    } else {
        let target = initial(before)?;
        if old[..SIZE] != target {
            return Err("B mismatch".into());
        }
        Ok(target)
    }
}
fn journal(s: &Session, path: &Path, log: &mut File, line: &str) -> Res<()> {
    s.check_now()?;
    let actual = fs::symlink_metadata(path)?;
    let opened = log.metadata()?;
    if !actual.is_file() || (actual.dev(), actual.ino()) != (opened.dev(), opened.ino()) {
        return Err("Подмена журнала / journal changed".into());
    }
    record(log, line)
}
fn execute(s: &mut Session, n: &str, action: Action) -> Res<()> {
    if s.ctx.origin == Origin::DiagnosticN150 && !matches!(action, Action::Backup) {
        return Err("N150: read only".into());
    }
    name(n)?;
    let file = s.dir.join(format!("{n}.nsr"));
    s.check_now()?;
    let log_path = file.with_extension("log");
    let live_route = if !s.dummy()
        && !matches!(action, Action::Backup)
    {
        let route = history::scan(s, None, matches!(action, Action::Revert))?;
        if route.name != n {
            return Err("Маршрут изменён".into());
        }
        Some(route)
    } else {
        None
    };
    let mut log = private(&log_path)?;
    if live_route.is_some() {
        File::open(&s.dir)?.sync_all()?;
    }
    record(&mut log, &s.boot)?;
    let receipt = if !s.dummy() {
        backup::capture_with(s, &file, live::publish)
    } else {
        backup::capture(s, &file)
    }
    .map_err(err)?;
    live_stage(s, "check");
    let before = backup::payload(&file, s.ctx).map_err(err)?;
    if hash(&before) != receipt.full_sha256 {
        return Err("Backup changed".into());
    }
    record(&mut log, &hex(&before))?;
    let mask = if s.ports == live::BACKUP_ONLY {
        "n/a".to_string()
    } else {
        format!("{:#x}", s.ports)
    };
    println!(
        "Копия проверена / verified {:?} PI={mask} SHA256={} FD={}",
        receipt.state,
        hex(&before),
        hex(&before[..SIZE])
    );
    println!("USB: {n}.nsr");
    let imported = s.dir.join(format!("{n}-import.nsr"));
    let ctx = Context {
        origin: if s.dummy() {
            Origin::DummyLegacy
        } else {
            Origin::Legacy
        },
        ..s.ctx
    };
    let (op, target) = match action {
        Action::Backup => return Ok(()),
        Action::Restore(raw, digest) => {
            if s.ports != 3 || receipt.state != State::Corrected {
                return Err("Требуется / need B + PI=03".into());
            }
            let mut import = Import {
                s,
                path: s.dir.join(name(raw)?),
                sha: digest,
                ctx,
            };
            let target = backup::import_sector(
                &before,
                &import.read_full(1).map_err(err)?,
                digest.as_bytes(),
            )
            .map_err(err)?;
            if !s.dummy() {
                println!("Подтверждаю происхождение A с этой платы и независимую сумму / my original A, independently verified");
                confirm("MY-ORIGINAL-A")?
            }
            backup::capture(&mut import, &imported).map_err(err)?;
            ("RESTORE-A", target)
        }
        Action::Revert => {
            if live_route.is_none() || s.ports != 3 || receipt.state != State::Corrected {
                return Err("Требуется / need B + PI=03".into());
            }
            ("RESTORE-A", original_from_b(&before)?)
        }
        Action::Own(prev) => {
            if s.ports != 3 || receipt.state != State::Corrected {
                return Err("Требуется / need B + PI=03".into());
            }
            ("RESTORE-A", previous(s, prev, &before, true)?)
        }
        Action::Initial | Action::Fix(_) => {
            if receipt.state == State::Corrected {
                return Err("Уже исправлено / already fixed".into());
            }
            if s.ports != 1 || receipt.state != State::Original {
                return Err("Требуется / need A + PI=01".into());
            }
            (
                "FIX-B",
                if let Action::Fix(prev) = action {
                    previous(s, prev, &before, false)?
                } else {
                    initial(&before)?
                },
            )
        }
    };
    println!("{op} 00000000:00000fff descriptor SHA256={}", hex(&target));
    for (i, _, _, _) in EDITS {
        println!("{i:#05x} {:02X} -> {:02X}", before[i], target[i])
    }
    if !s.dummy() {
        let attached = check_disks(&s.ahci)?;
        if attached {
            println!("Внимание! Обнаружены SATA-диски. После перезапуска доступность второго порта может измениться.");
        }
        println!("Сброс CMOS не отменит запись. При сбое может потребоваться программатор.");
    }
    if let Some(route) = &live_route {
        history::prepare(s, n, &log_path, &mut log, &route.link)?;
        if !history::approve(s, &log_path, &mut log, op)? {
            return Ok(());
        }
        live_stage(s, "recheck");
        let fresh = history::scan(s, Some(n), false)?;
        if fresh.previous != route.previous
            || fresh.link != route.link
            || fresh.last_boot.as_deref() == Some(&s.boot)
        {
            return Err("История изменена".into());
        }
    } else {
        confirm(op)?;
    }
    if backup::payload(&file, s.ctx).map_err(err)? != before {
        return Err("Backup changed".into());
    }
    let again = match action {
        Action::Restore(_, d) => backup::import_sector(
            &before,
            &backup::payload(&imported, ctx).map_err(err)?,
            d.as_bytes(),
        )
        .map_err(err)?,
        Action::Fix(prev) => previous(s, prev, &before, false)?,
        Action::Initial => initial(&before)?,
        Action::Revert => original_from_b(&before)?,
        Action::Own(prev) => previous(s, prev, &before, true)?,
        _ => unreachable!(),
    };
    if again != target || s.read()? != before {
        return Err("Изменение до записи / changed".into());
    }
    s.check_now()?;
    if !s.dummy() {
        check_disks(&s.ahci)?;
    }
    journal(s, &log_path, &mut log, op)?;
    println!("Не выключайте и не перезагружайте до OK / Do not power off or restart until OK");
    live_stage(s, "write");
    let write = match &s.model {
        Some((_, Model::Failed)) => {
            // The simulated controller rejects a stale precondition before erase.
            let mut stale = before.clone();
            stale[FULL - 1] ^= 1;
            call("descriptor", "dummy", s.io_dir(), Some((&stale, &target)))
        }
        _ => call("descriptor", &s.spi, s.io_dir(), Some((&before, &target))),
    };
    let write = if matches!(s.model, Some((_, Model::LateError))) {
        write.and_then(|_| Err("dummy completion error".into()))
    } else {
        write
    };
    if let Some((root, Model::Lost | Model::Failed | Model::LateError)) = &s.model {
        // Offline fault injection only. Never short circuit readback.
        let _ = fs::rename(&s.dir, root.join("offline"));
    }
    // Nothing involving the backup volume may precede the independent read.
    live_stage(s, "verify");
    let readback = s.read();
    let checked = readback.and_then(|after| {
        let sha = hex(&after);
        n100_sata_recovery::verify(&before, &target, &after)
            .map_err(|_| format!("Несовпадение / mismatch SHA256={sha}"))?;
        Ok(sha)
    });
    match &write {
        Ok(_) => println!("Операция / operation: OK"),
        Err(e) => eprintln!("Операция / operation: FAIL {e}"),
    }
    match &checked {
        Ok(d) => println!(
            "Сверка / verify: PASS 16 MiB SHA256={d} • вне сектора без изменений / tail unchanged"
        ),
        Err(e) => eprintln!("Сверка / verify: FAIL {e}"),
    }
    io::stdout().flush().ok();
    let outcome = match (&write, &checked) {
        (Ok(_), Ok(d)) => format!("OK {d}"),
        _ => format!(
            "FAIL operation={:?} verify={checked:?}",
            write.as_ref().err()
        ),
    };
    // Report verification even when a disconnected mount blocks sync.
    live_stage(s, "journal");
    let saved = journal(s, &log_path, &mut log, &outcome);
    if let Err(e) = &saved {
        eprintln!("Журнал / journal: FAIL {e}")
    }
    if !completed(write.is_ok(), checked.is_ok(), saved.is_ok()) {
        return Err(
            "Не выключайте, не перезагружайте и не повторяйте запись / keep powered, no retry"
                .into(),
        );
    }
    println!("OK SHA256={} • журнал сохранён / journal saved", checked?);
    if !s.dummy() {
        println!("Проверка пройдена. Выключите устройство и отключите питание на минуту. Для проверки портов снова загрузитесь с флешки.");
    }
    Ok(())
}
fn completed(operation: bool, verified: bool, journal_saved: bool) -> bool {
    operation && verified && journal_saved
}
#[test]
fn cold_start_gate() {
    for bits in 0..8 {
        assert_eq!(
            completed(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0),
            bits == 7
        );
    }
}
fn simulate(dir: &Path, fixture: &str, mode: &str, descriptor: bool) -> Res<()> {
    let mut raw = if descriptor {
        let mut fd = Vec::new();
        File::open(fixture)?
            .take(SIZE as u64 + 1)
            .read_to_end(&mut fd)?;
        if fd.len() != SIZE
            || hex(&fd) != n100_sata_recovery::A
            || inspect(&fd) != Ok(State::Original)
        {
            return Err("Нужен дескриптор A / expected A, 4096 bytes, SHA-256".into());
        }
        fd.resize(FULL, 0xa5);
        fd
    } else {
        let raw = fs::read(fixture)?;
        if raw.len() != FULL || hex(&raw) != n100_sata_recovery::FACTORY {
            return Err("N100 factory fixture".into());
        }
        raw
    };
    fs::DirBuilder::new().mode(0o700).create(dir)?;
    let root = dir.canonicalize()?;
    let dir = root.join("nas");
    fs::create_dir(&dir)?;
    let m = dir.metadata()?;
    raw[0x600010] ^= 1;
    fs::write(dir.join("old.bin"), &raw)?;
    let mut live = raw.clone();
    live[0x600011] ^= 1;
    let b = plan(&live).unwrap().unwrap();
    live[..SIZE].copy_from_slice(&b);
    assert!(backup::import_sector(&live, &raw, b"wrong").is_err());
    let mut other = raw.clone();
    other[FULL - 1] ^= 1;
    assert!(backup::import_sector(&live, &other, &hash(&other)).is_err());
    other[0x600010] ^= 1;
    other[FULL - 1] ^= 1;
    if !descriptor {
        assert_eq!(
            backup::import_sector(&live, &other, &hash(&other)),
            Err(Error::Factory)
        );
    }
    let chip = root.join("dummy.bin");
    fs::write(&chip, &live)?;
    let mut s = Session {
        model: None,
        dir,
        ctx: Context {
            device: [7; 32],
            origin: Origin::LiveDummy,
        },
        spi: "dummy".into(),
        ahci: String::new(),
        ports: 3,
        mount: Default::default(),
        boot: hex(b"boot1"),
        dev: m.dev(),
        ino: m.ino(),
    };
    s.model = Some((
        root,
        match mode {
            "simulate-loss" => Model::Lost,
            "simulate-error" => Model::Failed,
            "simulate-late" => Model::LateError,
            _ => Model::Normal,
        },
    ));
    if mode == "simulate-a" {
        s.ports = 1;
        live[..SIZE].copy_from_slice(&raw[..SIZE]);
        fs::write(&chip, &live)?;
        execute(&mut s, "original", Action::Initial)?;
        live[..SIZE].copy_from_slice(&b);
        assert!(fs::read(&chip)? == live);
        s.ports = 3;
        assert!(previous(&s, "original", &live, true).is_err());
        s.boot = hex(b"boot2");
        s.ctx.device[0] ^= 1;
        assert!(previous(&s, "original", &live, true).is_err());
        s.ctx.device[0] ^= 1;
        live[0x600013] ^= 1;
        fs::write(&chip, &live)?;
        execute(&mut s, "corrected", Action::Own("original"))?;
        live[..SIZE].copy_from_slice(&raw[..SIZE]);
        assert!(fs::read(&chip)? == live);
        return Ok(());
    }
    execute(&mut s, "before-b", Action::Restore("old.bin", &hex(&raw)))?;
    live[..SIZE].copy_from_slice(&raw[..SIZE]);
    assert!(fs::read(&chip)? == live);
    s.ports = 1;
    assert!(previous(&s, "before-b", &live, false).is_err());
    s.boot = hex(b"boot2");
    live[0x600012] ^= 1;
    fs::write(&chip, &live)?;
    execute(&mut s, "before-a", Action::Fix("before-b"))?;
    live[..SIZE].copy_from_slice(&b);
    assert!(fs::read(&chip)? == live);
    Ok(())
}
pub fn run() -> Res<()> {
    live::run(&std::env::args().skip(1).collect::<Vec<_>>())
}
