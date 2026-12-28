//! Live-only append-only attempts. A log is safe to skip only after a durable
//! pre-write cancellation. No inferred success from a backup or a file name.
use super::*;
use std::collections::BTreeSet;

const STOP: &str = "Неопределённый результат или повреждённая история Live. Повтор запрещён";
pub(super) struct Route {
    pub name: String,
    pub previous: Option<String>,
    pub link: String,
    pub last_boot: Option<String>,
}
impl Route {
    pub fn action(&self) -> Action<'_> {
        match &self.previous {
            None if self.name.starts_with("restore-") => Action::Revert,
            None => Action::Initial,
            Some(n) if n.starts_with("restore-") => Action::Fix(n),
            Some(n) => Action::Own(n),
        }
    }
}
fn log_text(p: &Path) -> Res<String> {
    let m = fs::symlink_metadata(p)?;
    if !m.is_file() || m.len() > 512 {
        return Err(STOP.into());
    }
    let raw = fs::read_to_string(p)?;
    if !raw.ends_with('\n') {
        return Err(STOP.into());
    }
    Ok(raw)
}
fn route_name(last: Option<&str>, i: usize) -> String {
    let role = match last {
        None => "original",
        Some(n) if n.starts_with("restore-") => "again",
        _ => "restore",
    };
    format!("{role}-{i:06}")
}
pub(super) fn scan(s: &Session, current: Option<&str>, revert: bool) -> Res<Route> {
    let mut files = BTreeSet::new();
    for e in fs::read_dir(&s.dir)? {
        let n = e?.file_name().into_string().map_err(|_| STOP)?;
        let canonical = n.to_ascii_lowercase();
        if ["original", "restore", "again"]
            .iter()
            .any(|prefix| canonical.starts_with(prefix))
        {
            if n != canonical || !files.insert(n) {
                return Err(STOP.into());
            }
        }
    }
    let mut previous: Option<String> = None;
    let mut last_boot = None;
    let mut link = String::from("ROOT");
    for i in 1..=999999 {
        // Before the first completed write, cancelled attempts can be of either kind.
        // Derive past roles from the files and validate every pair and its hash chain.
        let next = files.is_empty() && current.is_none();
        let reverse = format!("restore-{i:06}");
        let use_b = (next && revert) || files.contains(&format!("{reverse}.log"));
        let name = if previous.is_none() && use_b {
            reverse
        } else {
            route_name(previous.as_deref(), i)
        };
        if next {
            return Ok(Route {
                name,
                previous,
                link,
                last_boot,
            });
        }
        let log = format!("{name}.log");
        let copy = format!("{name}.nsr");
        if !files.remove(&log) || !files.remove(&copy) {
            return Err(STOP.into());
        }
        let raw = log_text(&s.dir.join(log))?;
        let lines: Vec<_> = raw.lines().collect();
        let [boot, sha, parent, tail @ ..] = lines.as_slice() else {
            return Err(STOP.into());
        };
        if boot.len() != 64
            || !boot.bytes().all(|b| b.is_ascii_hexdigit())
            || *parent != format!("LIVE1 {name} {link}")
        {
            return Err(STOP.into());
        }
        let mut image = backup::payload(&s.dir.join(copy), s.ctx).map_err(err)?;
        let restore = name.starts_with("restore-");
        if *sha != hex(&image)
            || inspect(&image)
                != Ok(if restore {
                    State::Corrected
                } else {
                    State::Original
                })
        {
            return Err(STOP.into());
        }
        if current == Some(name.as_str()) {
            if !files.is_empty() || !tail.is_empty() || *boot != s.boot {
                return Err(STOP.into());
            }
            return Ok(Route {
                name,
                previous,
                link,
                last_boot,
            });
        }
        match tail {
            ["CANCELLED"] => {}
            [op, done] if *op == if restore { "RESTORE-A" } else { "FIX-B" } => {
                for (j, a, b, _) in EDITS {
                    image[j] = if restore { a } else { b }
                }
                if *done != format!("OK {}", hex(&image)) || last_boot.as_deref() == Some(*boot) {
                    return Err(STOP.into());
                }
                previous = Some(name);
                last_boot = Some((*boot).to_owned());
            }
            _ => return Err(STOP.into()),
        }
        link = hex(raw.as_bytes());
    }
    Err(STOP.into())
}

pub(super) fn prepare(s: &Session, n: &str, path: &Path, log: &mut File, link: &str) -> Res<()> {
    journal(s, path, log, &format!("LIVE1 {n} {link}"))?;
    File::open(&s.dir)?.sync_all()?;
    Ok(())
}

pub(super) fn approve(s: &Session, path: &Path, log: &mut File, op: &str) -> Res<bool> {
    let prepared = log_text(path)?;
    let word = format!("N100-FD-COLD-POWER-STABLE-SATA-WARNING-{op}");
    println!("Введите точно / Confirm: {word}");
    io::stdout().flush()?;
    let mut answer = String::new();
    let count = io::stdin().read_line(&mut answer)?;
    if count == 0 || answer == "CANCEL\n" {
        journal(s, path, log, "CANCELLED")?;
        File::open(&s.dir)?.sync_all()?;
        if log_text(path)? != format!("{prepared}CANCELLED\n") {
            return Err(STOP.into());
        }
        println!("LIVE-CANCELLED");
        return Ok(false);
    }
    if answer != format!("{word}\n") || log_text(path)? != prepared {
        return Err(STOP.into());
    }
    Ok(true)
}
