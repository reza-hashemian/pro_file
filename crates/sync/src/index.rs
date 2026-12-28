use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

use crate::{Error, Sealed};

const FILES: TableDefinition<&str, &[u8]> = TableDefinition::new("files");
const META: TableDefinition<&str, &str> = TableDefinition::new("meta");
const UNFINISHED: &str = "unfinished-run";

/// What the last backup stored at one path of the destination.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Record {
    Dir {
        mode: Option<u32>,
    },
    File {
        size: u64,
        /// Modification time of the stored copy. With `size` it tells whether
        /// `hash` still describes what is on the disk.
        mtime_ns: i64,
        mode: Option<u32>,
        hash: Option<String>,
        sample: Option<String>,
        /// Set for encrypted files. The rest then describes the encrypted copy.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sealed: Option<Sealed>,
    },
    Link {
        target: String,
        to_dir: bool,
        /// False when the destination cannot hold links and only this record exists.
        created: bool,
    },
}

pub struct Index {
    db: Database,
    pub records: BTreeMap<String, Record>,
    /// The previous run was cut off, so files without a record are not trusted.
    pub unfinished: bool,
    pending: Vec<String>,
}

fn fail(error: impl std::fmt::Display) -> Error {
    Error::Index(error.to_string())
}

impl Index {
    pub fn open(path: &Path) -> Result<Self, Error> {
        let db = Database::create(path).map_err(fail)?;
        let tx = db.begin_write().map_err(fail)?;
        tx.open_table(FILES).map_err(fail)?;
        tx.open_table(META).map_err(fail)?;
        tx.commit().map_err(fail)?;

        let tx = db.begin_read().map_err(fail)?;
        let mut records = BTreeMap::new();
        for row in tx.open_table(FILES).map_err(fail)?.iter().map_err(fail)? {
            let (key, value) = row.map_err(fail)?;
            let record = serde_json::from_slice(value.value()).map_err(fail)?;
            records.insert(key.value().to_owned(), record);
        }
        let unfinished = tx
            .open_table(META)
            .map_err(fail)?
            .get(UNFINISHED)
            .map_err(fail)?
            .is_some();
        drop(tx);
        Ok(Self {
            db,
            records,
            unfinished,
            pending: Vec::new(),
        })
    }

    pub fn set(&mut self, path: &str, record: Record) {
        self.records.insert(path.into(), record);
        self.pending.push(path.into());
    }

    pub fn remove(&mut self, path: &str) {
        if self.records.remove(path).is_some() {
            self.pending.push(path.into());
        }
    }

    /// Forgets a path and everything below it.
    pub fn remove_tree(&mut self, path: &str) {
        let below = format!("{path}/");
        let gone: Vec<String> = self
            .records
            .range(below.clone()..)
            .map(|(k, _)| k.clone())
            .take_while(|k| k.starts_with(&below))
            .collect();
        gone.iter().for_each(|k| self.remove(k));
        self.remove(path);
    }

    /// Call only after the files themselves reached the disk.
    pub fn save(&mut self) -> Result<(), Error> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let tx = self.db.begin_write().map_err(fail)?;
        {
            let mut table = tx.open_table(FILES).map_err(fail)?;
            for key in self.pending.drain(..) {
                match self.records.get(&key) {
                    Some(record) => {
                        let bytes = serde_json::to_vec(record).map_err(fail)?;
                        table.insert(key.as_str(), bytes.as_slice()).map_err(fail)?;
                    }
                    None => {
                        table.remove(key.as_str()).map_err(fail)?;
                    }
                }
            }
        }
        tx.commit().map_err(fail)
    }

    pub fn mark_unfinished(&mut self, unfinished: bool) -> Result<(), Error> {
        let tx = self.db.begin_write().map_err(fail)?;
        {
            let mut meta = tx.open_table(META).map_err(fail)?;
            if unfinished {
                meta.insert(UNFINISHED, "yes").map_err(fail)?;
            } else {
                meta.remove(UNFINISHED).map_err(fail)?;
            }
        }
        tx.commit().map_err(fail)?;
        self.unfinished = unfinished;
        Ok(())
    }
}
