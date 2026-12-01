//! Temporary file-publication intent. The registry lock serializes installation
//! and recovery; committed catalog references always win over cleanup.
use super::{Db, ObservationError, error, io_error};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    database: PathBuf,
    staging: String,
    objects: Vec<String>,
}

pub(super) struct Installation {
    database: PathBuf,
    directory: PathBuf,
    journal: PathBuf,
    pending: Pending,
}

impl Installation {
    pub(super) fn new(database: &Path, directory: &Path) -> Result<Self, ObservationError> {
        fs::create_dir_all(directory).map_err(io_error)?;
        for parent in directory.ancestors().skip(1).take(2) {
            super::super::sync_directory(parent).map_err(io_error)?;
        }
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(io_error)?;
        let id: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let journal = directory.join(format!(".pending-{id}.toml"));
        let pending = Pending {
            database: database
                .file_name()
                .ok_or_else(|| error("registry needs a filename"))?
                .into(),
            staging: format!(".stage-{id}"),
            objects: Vec::new(),
        };
        super::super::write_new_atomic(
            &journal,
            &super::super::draft_record_bytes(&journal, &pending).map_err(io_error)?,
        )
        .map_err(io_error)?;
        let installed = Self {
            database: database.into(),
            directory: directory.into(),
            journal,
            pending,
        };
        fs::create_dir(installed.directory.join(&installed.pending.staging)).map_err(io_error)?;
        super::super::sync_directory(directory).map_err(io_error)?;
        Ok(installed)
    }
    fn save(&self) -> Result<(), ObservationError> {
        super::super::write_draft(&self.journal, &self.pending).map_err(io_error)?;
        super::super::sync_directory(&self.directory).map_err(io_error)
    }
    pub(super) fn staging_path(&self, id: &str) -> PathBuf {
        self.directory
            .join(&self.pending.staging)
            .join(format!("{id}.nc"))
    }
    pub(super) fn before_install(&mut self, id: &str) -> Result<(), ObservationError> {
        self.pending.objects.push(id.into());
        self.save()
    }
}

impl Drop for Installation {
    fn drop(&mut self) {
        // On error leave the durable journal for the next writable open.
        let _ = recover_one(&self.database, &self.directory, &self.journal);
    }
}

fn recover_one(database: &Path, directory: &Path, journal: &Path) -> Result<(), ObservationError> {
    let pending: Pending = super::super::read_draft(journal).map_err(io_error)?;
    if pending.database
        != Path::new(
            database
                .file_name()
                .ok_or_else(|| error("registry needs a filename"))?,
        )
    {
        return Ok(());
    }
    if !pending.staging.starts_with(".stage-")
        || !pending.staging[7..].bytes().all(|b| b.is_ascii_hexdigit())
        || pending.staging.len() != 39
    {
        return Err(error("invalid station staging directory"));
    }
    if pending.objects.iter().any(|id| {
        id.is_empty()
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    }) {
        return Err(error("invalid pending station object"));
    }
    let db = Db::open(database, false)?;
    for id in pending.objects {
        let committed = pollster::block_on(async {
            let mut rows = db
                .conn
                .query(
                    "SELECT 1 FROM observation_dataset WHERE object_id=?1",
                    [&*id],
                )
                .await
                .map_err(io_error)?;
            Ok::<_, ObservationError>(rows.next().await.map_err(io_error)?.is_some())
        })?;
        if !committed {
            let target = directory.join(format!("{id}.nc"));
            let staged = directory.join(&pending.staging).join(format!("{id}.nc"));
            if !target.exists()
                || !staged.exists()
                || !same_file::is_same_file(&target, &staged).map_err(io_error)?
            {
                continue;
            }
            match fs::remove_file(target) {
                Ok(()) => (),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(io_error(e)),
            }
        }
    }
    match fs::remove_dir_all(directory.join(&pending.staging)) {
        Ok(()) => (),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(io_error(e)),
    }
    super::super::sync_directory(directory).map_err(io_error)?;
    fs::remove_file(journal).map_err(io_error)?;
    super::super::sync_directory(directory).map_err(io_error)
}

pub(super) fn recover(database: &Path, directory: &Path) -> Result<(), ObservationError> {
    if !directory.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(directory).map_err(io_error)? {
        let entry = entry.map_err(io_error)?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(".pending-") && name.ends_with(".toml") {
            if !entry.file_type().map_err(io_error)?.is_file() {
                return Err(error("invalid observation publication journal"));
            }
            recover_one(database, directory, &entry.path())?;
        }
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SnapshotIntent {
    staging: PathBuf,
}

fn snapshot_journal(destination: &Path) -> Result<PathBuf, ObservationError> {
    let name = destination
        .file_name()
        .ok_or_else(|| error("snapshot needs a filename"))?
        .to_string_lossy();
    Ok(destination.with_file_name(format!(".{name}.publication.toml")))
}

pub(super) struct SnapshotPublication {
    destination: PathBuf,
}
impl SnapshotPublication {
    pub(super) fn new(destination: &Path, staging: &Path) -> Result<Self, ObservationError> {
        let journal = snapshot_journal(destination)?;
        let intent = SnapshotIntent {
            staging: staging
                .file_name()
                .ok_or_else(|| error("snapshot stage needs a filename"))?
                .into(),
        };
        super::super::write_new_atomic(
            &journal,
            &super::super::draft_record_bytes(&journal, &intent).map_err(io_error)?,
        )
        .map_err(io_error)?;
        Ok(Self {
            destination: destination.into(),
        })
    }
}
impl Drop for SnapshotPublication {
    fn drop(&mut self) {
        let _ = recover_snapshot(&self.destination);
    }
}

/// Call while holding the destination registry guard, before admitting a retry.
pub(super) fn recover_snapshot(destination: &Path) -> Result<(), ObservationError> {
    let journal = snapshot_journal(destination)?;
    if !journal.try_exists().map_err(io_error)? {
        return Ok(());
    }
    let intent: SnapshotIntent = super::super::read_draft(&journal).map_err(io_error)?;
    if intent.staging.components().count() != 1
        || !matches!(
            intent.staging.components().next(),
            Some(std::path::Component::Normal(_))
        )
        || !intent
            .staging
            .to_string_lossy()
            .starts_with(".observation-snapshot-")
    {
        return Err(error("invalid observation snapshot staging reference"));
    }
    let parent = destination
        .parent()
        .ok_or_else(|| error("snapshot needs a parent"))?;
    let stage = parent.join(&intent.staging);
    let stage_exists = stage.try_exists().map_err(io_error)?;
    if stage_exists
        && fs::symlink_metadata(&stage)
            .map_err(io_error)?
            .file_type()
            .is_symlink()
    {
        return Err(error("symlink in observation snapshot publication"));
    }
    let objects = parent.join("objects");
    if destination.try_exists().map_err(io_error)? {
        if (stage_exists
            && !same_file::is_same_file(stage.join("registry.sqlite"), destination)
                .map_err(io_error)?)
            || !objects.is_dir()
        {
            return Err(error("snapshot publication does not match its destination"));
        }
        // The complete catalog is the commit point. Its objects were synced
        // before publication; never remove data after that point.
        super::super::sync_directory(parent).map_err(io_error)?;
    } else if objects.try_exists().map_err(io_error)? {
        if !stage_exists {
            return Err(error("snapshot staging is unavailable"));
        }
        if stage.join("objects").try_exists().map_err(io_error)? {
            return Err(error("snapshot object destination is occupied"));
        }
        fs::rename(&objects, stage.join("objects")).map_err(io_error)?;
        super::super::sync_directory(parent).map_err(io_error)?;
    }
    if stage_exists {
        fs::remove_dir_all(stage).map_err(io_error)?;
        super::super::sync_directory(parent).map_err(io_error)?;
    }
    fs::remove_file(&journal).map_err(io_error)?;
    super::super::sync_directory(parent).map_err(io_error)
}
