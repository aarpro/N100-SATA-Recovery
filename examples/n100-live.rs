#[cfg(target_os = "linux")]
#[path = "engine/mod.rs"]
mod engine;
#[cfg(target_os = "linux")]
fn main() {
    if let Err(e) = engine::run() {
        eprintln!("СТОП / STOP: {e}. Автоматического повтора и перезагрузки нет.");
        std::process::exit(1)
    }
}
#[cfg(not(target_os = "linux"))]
fn main() {}
