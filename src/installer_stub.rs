use std::path::PathBuf;

#[derive(Clone, Debug)]
pub enum UpdateStatus {
    Downloaded { version: String, path: PathBuf },
    UpToDate,
    Failed(String),
}

pub fn install_to_path(_force: bool) -> Result<(), Box<dyn std::error::Error>> {
    Err("Installation is only available on Windows".into())
}

pub fn update_from_github(_force: bool) -> Result<(), Box<dyn std::error::Error>> {
    Err("Self-update is only available on Windows".into())
}

pub fn apply_pending_update() -> bool {
    false
}

pub fn spawn_update_check() -> std::sync::mpsc::Receiver<UpdateStatus> {
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = tx.send(UpdateStatus::UpToDate);
    rx
}

pub(crate) fn http_get(
    _url: &str,
    _header: Option<&str>,
    _max_bytes: usize,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    Err("Downloads are only available on Windows".into())
}
