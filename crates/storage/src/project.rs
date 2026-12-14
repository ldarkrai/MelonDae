use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

const SCHEMA: u32 = 1;
const MAX_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("project schema {0} is incompatible")]
    Version(u32),
    #[error("project contains invalid data")]
    Invalid,
    #[error("project source could not be located")]
    Missing,
    #[error("project source fingerprint changed")]
    Changed,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Origin {
    absolute: PathBuf,
    relative: Option<PathBuf>,
    bytes: u64,
    modified_ms: Option<u64>,
}

impl Origin {
    pub fn capture(source: &Path, project: &Path) -> Result<Self, ProjectError> {
        let absolute = fs::canonicalize(source)?;
        let metadata = fs::metadata(&absolute)?;
        if !metadata.is_file() {
            return Err(ProjectError::Invalid);
        }
        let relative = project
            .parent()
            .and_then(|p| fs::canonicalize(p).ok())
            .and_then(|dir| absolute.strip_prefix(dir).ok().map(Path::to_path_buf));
        Ok(Self {
            absolute,
            relative,
            bytes: metadata.len(),
            modified_ms: metadata.modified().ok().and_then(timestamp),
        })
    }

    pub fn locate(&self, project: &Path) -> Result<PathBuf, ProjectError> {
        if !self.absolute.is_absolute() || self.relative.as_ref().is_some_and(|p| p.is_absolute()) {
            return Err(ProjectError::Invalid);
        }
        let relative = project
            .parent()
            .zip(self.relative.as_ref())
            .map(|(dir, path)| dir.join(path));
        let mut changed = false;
        for path in relative
            .into_iter()
            .chain(std::iter::once(self.absolute.clone()))
        {
            if let Ok(meta) = fs::metadata(&path)
                && meta.is_file()
            {
                if meta.len() == self.bytes
                    && self
                        .modified_ms
                        .is_none_or(|mtime| meta.modified().ok().and_then(timestamp) == Some(mtime))
                {
                    return Ok(path);
                }
                changed = true;
            }
        }
        Err(if changed {
            ProjectError::Changed
        } else {
            ProjectError::Missing
        })
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Project<T> {
    schema: u32,
    pub saved_at_ms: u64,
    pub origin: Origin,
    pub edit: T,
}

impl<T> Project<T> {
    pub fn new(origin: Origin, edit: T) -> Self {
        Self {
            schema: SCHEMA,
            saved_at_ms: timestamp(SystemTime::now()).unwrap_or_default(),
            origin,
            edit,
        }
    }
}

fn timestamp(time: SystemTime) -> Option<u64> {
    u64::try_from(time.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()
}

fn read(path: &Path) -> Result<Vec<u8>, ProjectError> {
    let mut input = Vec::new();
    File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut input)?;
    if input.len() as u64 > MAX_BYTES {
        return Err(ProjectError::Invalid);
    }
    Ok(input)
}

fn check_version(input: &[u8]) -> Result<(), ProjectError> {
    #[derive(Deserialize)]
    struct Version {
        schema: u32,
    }
    let version: Version = serde_json::from_slice(input)?;
    if version.schema != SCHEMA {
        return Err(ProjectError::Version(version.schema));
    }
    Ok(())
}

pub fn load_project<T: DeserializeOwned>(path: &Path) -> Result<Project<T>, ProjectError> {
    let input = read(path)?;
    check_version(&input)?;
    Ok(serde_json::from_slice(&input)?)
}

pub fn save_project<T: Serialize>(
    path: &Path,
    project: &Project<T>,
    replace: bool,
) -> Result<(), ProjectError> {
    let directory = path.parent().ok_or(ProjectError::Invalid)?;
    fs::create_dir_all(directory)?;
    let mut temp = tempfile::NamedTempFile::new_in(directory)?;
    serde_json::to_writer_pretty(temp.as_file_mut(), project)?;
    temp.write_all(b"\n")?;
    if temp.as_file().metadata()?.len() > MAX_BYTES {
        return Err(ProjectError::Invalid);
    }
    temp.as_file().sync_all()?;
    if replace && path.exists() {
        let previous = read(path)?;
        check_version(&previous)?;
        let backup = path.with_extension("melondae.bak");
        let mut copy = tempfile::NamedTempFile::new_in(directory)?;
        copy.write_all(&previous)?;
        copy.as_file().sync_all()?;
        copy.persist(&backup).map_err(|error| error.error)?;
        temp.persist(path).map_err(|error| error.error)?;
    } else {
        temp.persist_noclobber(path).map_err(|error| error.error)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versioned_roundtrip_keeps_previous_revision_and_source() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("origen ñ.png");
        let path = dir.path().join("proyecto.melondae");
        fs::write(&source, b"media bytes").unwrap();
        let origin = Origin::capture(&source, &path).unwrap();
        assert_eq!(origin.relative, Some(PathBuf::from("origen ñ.png")));
        save_project(&path, &Project::new(origin.clone(), 19), false).unwrap();
        save_project(&path, &Project::new(origin.clone(), 24), true).unwrap();
        assert_eq!(load_project::<u32>(&path).unwrap().edit, 24);
        assert_eq!(
            load_project::<u32>(&path.with_extension("melondae.bak"))
                .unwrap()
                .edit,
            19
        );
        assert_eq!(fs::read(&source).unwrap(), b"media bytes");
        assert!(origin.locate(&path).is_ok());
        fs::write(&source, b"changed").unwrap();
        assert!(matches!(origin.locate(&path), Err(ProjectError::Changed)));
        fs::rename(&source, dir.path().join("movido.png")).unwrap();
        assert!(matches!(origin.locate(&path), Err(ProjectError::Missing)));
    }

    #[test]
    fn unknown_version_cannot_be_overwritten_by_save() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.png");
        let path = dir.path().join("future.melondae");
        fs::write(&source, [1]).unwrap();
        let markup = br#"{"schema":2,"future":{"edition":99}}"#;
        fs::write(&path, markup).unwrap();
        let project = Project::new(Origin::capture(&source, &path).unwrap(), 34);
        assert!(matches!(
            load_project::<u32>(&path),
            Err(ProjectError::Version(2))
        ));
        assert!(matches!(
            save_project(&path, &project, true),
            Err(ProjectError::Version(2))
        ));
        assert_eq!(fs::read(&path).unwrap(), markup);
    }
}
