//! Independent of SPI and AHCI. No production hardware adapter is qualified.
use crate::hash;
pub const INDEX: u8 = 0x6f;
pub const ON: u8 = 0x5a;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Check,
    Enable,
    Restore,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Observed(u8),
    Unchanged,
    Verified(u8),
}
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    Unavailable,
    Identity,
    Isolation,
    Confirmation,
    Backup,
    Changed,
    Read,
    Write,
    Unverified,
}
pub type Id = [u8; 32];
pub struct Evidence<'a> {
    pub model: &'a str,
    pub board: &'a str,
    pub revision: &'a str,
    pub bios_date: &'a str,
    /// Must come from independently verified identity, never user input or placeholder DMI.
    pub verified_id: Option<Id>,
    pub exclusive_byte_access: bool,
}
impl Evidence<'_> {
    fn validate(&self) -> Result<Id, Failure> {
        if (self.model, self.board, self.revision, self.bios_date)
            != ("Chatreey N100", "HCN100-MI2", "V0.3", "2024-05-08")
        {
            return Err(Failure::Identity);
        }
        let id = self
            .verified_id
            .filter(|v| *v != [0; 32] && *v != [255; 32])
            .ok_or(Failure::Identity)?;
        if !self.exclusive_byte_access {
            return Err(Failure::Isolation);
        }
        Ok(id)
    }
}
/// Fixed format: profile/version, device fingerprint, absolute index, original, SHA-256 hex.
pub type Record = [u8; 102];
fn record(id: Id, original: u8) -> Record {
    let mut r = [0; 102];
    r[..4].copy_from_slice(b"CM01");
    r[4..36].copy_from_slice(&id);
    r[36] = INDEX;
    r[37] = original;
    let digest = hash(&r[..38]);
    r[38..].copy_from_slice(&digest);
    r
}
pub trait Session {
    fn evidence(&self) -> Result<Evidence<'_>, Failure>;
    fn read(&mut self, index: u8) -> Result<u8, Failure>;
    /// Only one absolute byte under exclusive access. No automatic retry.
    fn write_byte(&mut self, index: u8, value: u8) -> Result<(), Failure>;
    /// None means positively absent, never an I/O error.
    fn load(&mut self) -> Result<Option<Record>, Failure>;
    /// Must persist atomically, sync and refuse replacement.
    fn create_new(&mut self, data: Record) -> Result<(), Failure>;
}
#[derive(Debug, PartialEq, Eq)]
pub struct Request {
    pub action: Action,
    pub device: Id,
    pub index: u8,
    pub before: u8,
    pub after: u8,
}
pub fn execute(
    s: &mut impl Session,
    action: Action,
    confirm: impl FnOnce(&Request) -> bool,
) -> Result<Outcome, Failure> {
    let id = s.evidence()?.validate()?;
    let before = s.read(INDEX)?;
    if action == Action::Check {
        return Ok(Outcome::Observed(before));
    }
    if action == Action::Enable && before == ON {
        return Ok(Outcome::Unchanged);
    }
    let saved = s.load()?;
    let original = match saved {
        Some(r) if r == record(id, r[37]) && r[37] != ON => r[37],
        None if action == Action::Enable => before,
        _ => return Err(Failure::Backup),
    };
    let after = match action {
        Action::Enable if before == original => ON,
        Action::Restore if before == original => return Ok(Outcome::Unchanged),
        Action::Restore if before == ON => original,
        _ => return Err(Failure::Changed),
    };
    if !confirm(&Request {
        action,
        device: id,
        index: INDEX,
        before,
        after,
    }) {
        return Err(Failure::Confirmation);
    }
    let expected = record(id, original);
    if saved.is_none() {
        s.create_new(expected)?
    }
    if s.load()? != Some(expected) {
        return Err(Failure::Backup);
    }
    if s.evidence()?.validate()? != id || s.read(INDEX)? != before {
        return Err(Failure::Changed);
    }
    s.write_byte(INDEX, after)?;
    if s.read(INDEX).ok() != Some(after) {
        return Err(Failure::Unverified);
    }
    Ok(Outcome::Verified(after))
}
pub const RU:[&str;6]=["Расширенное меню BIOS","Проверить состояние","Включить расширенное меню","Вернуть исходное значение","Состояние неизвестно. Доступ к CMOS и совместимость платы не подтверждены. Запись заблокирована. Исходный байт неизвестен.","После подтверждённого включения перезагрузите вручную и войдите в BIOS → Advanced → Crb Advanced / Crb Chipset."];
pub const EN:[&str;6]=["Advanced BIOS menu","Check status","Enable advanced menu","Restore original value","Unknown state. CMOS access and board compatibility are unverified. Writes blocked. Original byte unknown.","After verified activation, reboot manually and enter BIOS > Advanced > Crb Advanced / Crb Chipset."];
pub fn labels(ru: bool) -> &'static [&'static str; 6] {
    if ru {
        &RU
    } else {
        &EN
    }
}
/// All shipping targets fail before hardware I/O. No simulated state.
pub fn blocked(action: Action, ru: bool) -> (&'static str, &'static str) {
    let l = labels(ru);
    (
        l[match action {
            Action::Check => 1,
            Action::Enable => 2,
            Action::Restore => 3,
        }],
        l[4],
    )
}
