use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

const LOG_LIMIT: u64 = 64 * 1024;

pub fn record(data: Option<&Path>, code: &'static str) {
    if let Some(data) = data {
        let _ = append(&data.join("logs"), code);
    }
}

fn append(directory: &Path, code: &'static str) -> io::Result<()> {
    fs::create_dir_all(directory)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs());
    let line = format!("{now}\t{code}\n");
    let log = directory.join("diagnostics.log");
    if log
        .metadata()
        .is_ok_and(|meta| meta.len().saturating_add(line.len() as u64) > LOG_LIMIT)
    {
        fs::rename(&log, directory.join("diagnostics.previous.log"))?;
    }
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)?
        .write_all(line.as_bytes())
}
