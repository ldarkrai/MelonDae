#![forbid(unsafe_code)]

mod library;
mod project;

pub use library::{Library, LibraryError, LibraryItem, LibraryQuery};
pub use project::{Origin, Project, ProjectError, load_project, save_project};

use std::{
    env, fs,
    io::{self, BufWriter, Read, Write},
    path::{Path, PathBuf},
};

pub fn settings_file() -> io::Result<PathBuf> {
    let executable = env::current_exe()?;
    if let Some(dir) = executable.parent()
        && dir.join("portable.flag").is_file()
    {
        return Ok(dir.join("data").join("settings.json"));
    }

    let data_root = if cfg!(windows) {
        env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| {
            env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("share"))
        })
    };
    data_root
        .map(|root| root.join("Melondae").join("settings.json"))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "user data directory is unavailable",
            )
        })
}

pub fn load_settings<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    file.take(65_537).read_to_end(&mut bytes)?;
    if bytes.len() > 65_536 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "settings exceed 64 KiB",
        ));
    }
    Ok(Some(serde_json::from_slice(&bytes)?))
}

pub fn save_settings<T: serde::Serialize>(path: &Path, value: &T) -> io::Result<()> {
    save_json(path, value, 65_536)
}

pub fn save_json<T: serde::Serialize>(path: &Path, value: &T, limit: u64) -> io::Result<()> {
    let directory = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(directory)?;
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    let mut writer = LimitedWriter {
        output: BufWriter::new(temporary.as_file_mut()),
        remaining: limit,
    };
    serde_json::to_writer(&mut writer, value)?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    drop(writer);
    temporary.as_file().sync_all()?;
    temporary.persist(path).map_err(|error| error.error)?;
    Ok(())
}

struct LimitedWriter<'a> {
    output: BufWriter<&'a mut fs::File>,
    remaining: u64,
}

impl Write for LimitedWriter<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if buffer.len() as u64 > self.remaining {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "JSON exceeds the size limit",
            ));
        }
        let written = self.output.write(buffer)?;
        self.remaining -= written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}
