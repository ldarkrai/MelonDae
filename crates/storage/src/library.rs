use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, MAIN_DB, OpenFlags, OptionalExtension, params};

#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    #[error(transparent)]
    Sql(#[from] rusqlite::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("media path or library metadata is invalid")]
    Invalid,
    #[error("library schema {0} is incompatible")]
    Version(i64),
}

#[derive(Clone, Default, serde::Serialize)]
pub struct LibraryItem {
    pub id: i64,
    pub path: PathBuf,
    pub character: String,
    pub series: String,
    pub tags: Vec<String>,
    pub width: u32,
    pub height: u32,
    pub format: String,
    pub duration_us: Option<u64>,
    pub bytes: u64,
    pub project: Option<PathBuf>,
    pub remote_url: Option<String>,
}

#[derive(Default)]
pub struct LibraryQuery {
    pub text: String,
    pub character: String,
    pub series: String,
    pub tag: String,
    pub format: String,
}

pub struct Library {
    connection: Connection,
}

impl Library {
    pub fn backup(source: &Path, destination: &Path) -> Result<(), LibraryError> {
        let conn = Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let parent = destination.parent().ok_or(LibraryError::Invalid)?;
        let temporary = tempfile::NamedTempFile::new_in(parent)?;
        conn.backup(MAIN_DB, temporary.path(), None)?;
        temporary.as_file().sync_all()?;
        temporary
            .persist_noclobber(destination)
            .map_err(|error| error.error)?;
        Ok(())
    }

    pub fn open(path: &Path) -> Result<Self, LibraryError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut connection = Connection::open(path)?;
        connection.busy_timeout(std::time::Duration::from_millis(300))?;
        connection.pragma_update(None, "foreign_keys", true)?;
        let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version > 1 {
            return Err(LibraryError::Version(version));
        }
        if version == 0 {
            let transaction = connection.transaction()?;
            transaction.execute_batch(
                "CREATE TABLE IF NOT EXISTS library_items (
                    id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE, character TEXT NOT NULL, series TEXT NOT NULL,
                    width INTEGER NOT NULL, height INTEGER NOT NULL, format TEXT NOT NULL,
                    duration_us INTEGER, created_at INTEGER NOT NULL, project TEXT, remote_url TEXT, size_bytes INTEGER NOT NULL
                 );
                 CREATE TABLE IF NOT EXISTS tags(id INTEGER PRIMARY KEY, name TEXT NOT NULL COLLATE NOCASE UNIQUE);
                 CREATE TABLE IF NOT EXISTS item_tags(
                    item_id INTEGER NOT NULL REFERENCES library_items(id) ON DELETE CASCADE,
                    tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
                    PRIMARY KEY(item_id,tag_id)
                 );
                 CREATE INDEX IF NOT EXISTS library_date ON library_items(created_at);
                 CREATE INDEX IF NOT EXISTS library_character_series ON library_items(character,series);
                 CREATE INDEX IF NOT EXISTS tags_lookup ON item_tags(tag_id,item_id);
                 PRAGMA user_version = 1;"
            )?;
            transaction.commit()?;
        }
        Ok(Self { connection })
    }

    pub fn save(&mut self, item: &LibraryItem) -> Result<i64, LibraryError> {
        let path = item
            .path
            .to_str()
            .filter(|_| item.path.is_absolute())
            .ok_or(LibraryError::Invalid)?;
        if item.width == 0
            || item.height == 0
            || item.character.len() > 512
            || item.series.len() > 512
            || item.tags.len() > 64
            || item.tags.iter().any(|tag| tag.len() > 128)
        {
            return Err(LibraryError::Invalid);
        }
        let project = item.project.as_deref().and_then(Path::to_str);
        let created_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |date| date.as_secs());
        let tx = self.connection.transaction()?;
        let id = if item.id == 0 {
            tx.execute(
                "INSERT INTO library_items (path, character,series,width,height,format,duration_us,created_at,project,remote_url,size_bytes)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
                 ON CONFLICT(path) DO UPDATE SET character=excluded.character, series=excluded.series, project=excluded.project",
                params![path,item.character,item.series,item.width,item.height,item.format,item.duration_us,created_at,
                    project,item.remote_url,item.bytes],
            )?;
            tx.query_row(
                "SELECT id FROM library_items WHERE path=?1",
                [path],
                |row| row.get(0),
            )?
        } else {
            tx.execute("UPDATE library_items SET path=?1,character=?2,series=?3,project=?4,remote_url=?5,duration_us=?6,size_bytes=?7 WHERE id=?8",
                params![path,item.character,item.series,project,item.remote_url,item.duration_us,item.bytes,item.id])?;
            item.id
        };
        tx.execute("DELETE FROM item_tags WHERE item_id=?1", [id])?;
        for tag in item
            .tags
            .iter()
            .map(|tag| tag.trim())
            .filter(|tag| !tag.is_empty())
        {
            tx.execute("INSERT OR IGNORE INTO tags(name) VALUES (?1)", [tag])?;
            tx.execute("INSERT OR IGNORE INTO item_tags(item_id,tag_id) SELECT ?1,id FROM tags WHERE name=?2",params![id,tag])?;
        }
        tx.commit()?;
        Ok(id)
    }

    pub fn query(&self, query: &LibraryQuery) -> Result<Vec<LibraryItem>, LibraryError> {
        let mut statement = self.connection.prepare(
            "SELECT i.id,i.path,i.character,i.series,i.width,i.height,i.format,i.duration_us,i.project,i.remote_url,i.size_bytes
             FROM library_items i WHERE
             instr(lower(i.path||' '||i.character||' '||i.series),lower(?1))>0
             AND instr(lower(i.character),lower(?2))>0 AND instr(lower(i.series),lower(?3))>0
             AND (?4='' OR EXISTS (SELECT 1 FROM item_tags t JOIN tags g ON t.tag_id=g.id WHERE t.item_id=i.id AND instr(lower(g.name),lower(?4))>0))
             AND (?5='' OR i.format=?5) ORDER BY i.created_at DESC,i.id DESC LIMIT 500"
        )?;
        let mapped = statement.query_map(
            params![
                query.text,
                query.character,
                query.series,
                query.tag,
                query.format
            ],
            |row| {
                Ok(LibraryItem {
                    id: row.get(0)?,
                    path: PathBuf::from(row.get::<_, String>(1)?),
                    character: row.get(2)?,
                    series: row.get(3)?,
                    width: row.get(4)?,
                    height: row.get(5)?,
                    format: row.get(6)?,
                    duration_us: row.get(7)?,
                    project: row.get::<_, Option<String>>(8)?.map(PathBuf::from),
                    remote_url: row.get(9)?,
                    bytes: row.get(10)?,
                    tags: Vec::new(),
                })
            },
        )?;
        let mut results = mapped.collect::<Result<Vec<_>, _>>()?;
        let mut tags = self.connection.prepare("SELECT g.name FROM tags g JOIN item_tags t ON g.id=t.tag_id WHERE t.item_id=?1 ORDER BY g.name")?;
        for item in &mut results {
            item.tags = tags
                .query_map([item.id], |row| row.get(0))?
                .collect::<Result<Vec<_>, _>>()?;
        }
        Ok(results)
    }

    pub fn remove(&mut self, id: i64) -> Result<(), LibraryError> {
        self.connection
            .execute("DELETE FROM library_items WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn contains(&self, path: &Path) -> Result<bool, LibraryError> {
        let path = path.to_str().ok_or(LibraryError::Invalid)?;
        Ok(self
            .connection
            .query_row(
                "SELECT id FROM library_items WHERE path=?1",
                [path],
                |row| row.get::<_, i64>(0),
            )
            .optional()?
            .is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_reopens_filters_tags_and_removes_only_the_record() {
        let temporary = tempfile::tempdir().unwrap();
        let database = temporary.path().join("library.sqlite3");
        let media = temporary.path().canonicalize().unwrap().join("obra.png");
        std::fs::write(&media, b"fixture").unwrap();
        let id = Library::open(&database)
            .unwrap()
            .save(&LibraryItem {
                path: media.clone(),
                character: "Luna".into(),
                series: "Círculo".into(),
                tags: vec!["Favorita".into()],
                width: 225,
                height: 350,
                format: "PNG".into(),
                bytes: 7,
                ..Default::default()
            })
            .unwrap();
        let mut db = Library::open(&database).unwrap();
        assert!(db.contains(&media).unwrap());
        let results = db
            .query(&LibraryQuery {
                character: "Lun".into(),
                tag: "favorita".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(results[0].id, id);
        let copy = temporary.path().join("library-backup.sqlite3");
        Library::backup(&database, &copy).unwrap();
        assert!(Library::backup(&database, &copy).is_err());
        assert!(Library::open(&copy).unwrap().contains(&media).unwrap());
        db.remove(id).unwrap();
        assert!(!db.contains(&media).unwrap());
        assert!(media.is_file());
    }
}
