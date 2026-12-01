use super::{
    InputReference, ObservationStore, digest_file, read_draft, sync_directory, write_draft,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    path::{Component, Path, PathBuf},
};
use turso::Value;

pub(super) fn publication_boundary(phase: &str) {
    #[cfg(test)]
    if std::env::var("MGB_OPS_DATASET_CRASH").as_deref() == Ok(phase) {
        std::process::exit(81);
    }
    let _ = phase;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatasetSource {
    pub provider: String,
    pub source_id: String,
    pub sha256: String,
    pub byte_length: u64,
    pub request_start: Option<String>,
    pub request_end: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatasetMetadata {
    pub kind: String,
    pub provider: Option<String>,
    pub variable: Option<String>,
    pub units: Option<String>,
    pub operation_timezone: Option<String>,
    pub first_at: Option<String>,
    pub last_at: Option<String>,
    pub sources: Vec<DatasetSource>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatasetObject {
    pub object_id: String,
    pub registered_at: String,
    pub collection: String,
    pub file: InputReference,
    pub metadata: DatasetMetadata,
}

pub(super) struct ObjectIdentity<'a> {
    pub id: &'a str,
    pub label: &'a str,
}

fn valid_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 240
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && !value.ends_with('.')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
}
fn text(row: &turso::Row, index: usize) -> Result<String, String> {
    match row.get_value(index).map_err(|error| error.to_string())? {
        Value::Text(value) => Ok(value),
        _ => Err("invalid object catalog text".into()),
    }
}
fn optional(row: &turso::Row, index: usize) -> Result<Option<String>, String> {
    if row.get_value(index).map_err(|error| error.to_string())? == Value::Null {
        Ok(None)
    } else {
        text(row, index).map(Some)
    }
}
fn size(row: &turso::Row, index: usize) -> Result<u64, String> {
    match row.get_value(index).map_err(|error| error.to_string())? {
        Value::Integer(value) => u64::try_from(value).map_err(|error| error.to_string()),
        _ => Err("invalid object byte length".into()),
    }
}
fn database(workspace: &Path) -> PathBuf {
    workspace.join("assets/registry.sqlite")
}
pub(super) fn guard(workspace: &Path, exclusive: bool) -> Result<File, String> {
    let path = workspace.join("assets/.objects.lock");
    if path
        .symlink_metadata()
        .is_ok_and(|metadata| metadata.is_symlink())
    {
        return Err("symlink in object catalog lock".into());
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(|error| error.to_string())?;
    if exclusive {
        file.lock()
    } else {
        file.lock_shared()
    }
    .map_err(|error| error.to_string())?;
    Ok(file)
}

pub(super) fn objects(workspace: &Path) -> Result<Vec<DatasetObject>, String> {
    objects_from(&database(workspace))
}
pub(super) fn objects_from(database: &Path) -> Result<Vec<DatasetObject>, String> {
    ObservationStore::with_catalog(database, false, |connection| {
        pollster::block_on(async {
            let mut rows = connection.query("SELECT object_id,collection,file_name,kind,provider,variable,units,operation_timezone,first_at,last_at,sha256,byte_length,registered_at FROM registered_object ORDER BY object_id", ()).await.map_err(|error| error.to_string())?;
            let mut result = Vec::new();
            while let Some(row) = rows.next().await.map_err(|error| error.to_string())? {
                let object_id = text(&row, 0)?;
                let collection = text(&row, 1)?;
                let filename = text(&row, 2)?;
                if !valid_name(&object_id)
                    || !valid_name(&filename)
                    || !["model", "observed"].contains(&collection.as_str())
                {
                    return Err("invalid registered object identity".into());
                }
                let mut provenance = connection.query("SELECT provider,source_id,sha256,byte_length,request_start,request_end FROM registered_object_source WHERE object_id=?1 ORDER BY position", [object_id.as_str()]).await.map_err(|error| error.to_string())?;
                let mut sources = Vec::new();
                while let Some(source) =
                    provenance.next().await.map_err(|error| error.to_string())?
                {
                    sources.push(DatasetSource {
                        provider: text(&source, 0)?,
                        source_id: text(&source, 1)?,
                        sha256: text(&source, 2)?,
                        byte_length: size(&source, 3)?,
                        request_start: optional(&source, 4)?,
                        request_end: optional(&source, 5)?,
                    });
                }
                result.push(DatasetObject {
                    object_id,
                    registered_at: text(&row, 12)?,
                    collection: collection.clone(),
                    file: InputReference {
                        path: Path::new("assets/objects").join(collection).join(filename),
                        kind: text(&row, 3)?,
                        sha256: text(&row, 10)?,
                        size: size(&row, 11)?,
                    },
                    metadata: DatasetMetadata {
                        kind: text(&row, 3)?,
                        provider: optional(&row, 4)?,
                        variable: optional(&row, 5)?,
                        units: optional(&row, 6)?,
                        operation_timezone: optional(&row, 7)?,
                        first_at: optional(&row, 8)?,
                        last_at: optional(&row, 9)?,
                        sources,
                    },
                });
            }
            Ok(result)
        })
    })
}
pub fn registered_dataset_objects(workspace: &Path) -> Result<Vec<DatasetObject>, String> {
    let _guard = guard(workspace, false)?;
    objects(workspace)
}
/// Preserve a new provenance revision even when normalized numeric values match.
/// Repeated intake of the same canonical file and source identities reuses it.
pub(super) fn register_revision(
    workspace: &Path,
    source: &Path,
    collection: &str,
    label: &str,
    extension: &str,
    metadata: DatasetMetadata,
) -> Result<DatasetObject, String> {
    let (sha256, size) = digest_file(source)?;
    let _guard = guard(workspace, true)?;
    recover(workspace)?;
    let objects = objects(workspace)?;
    if let Some(existing) = objects.iter().find(|o| {
        o.collection == collection
            && o.file.sha256 == sha256
            && o.file.size == size
            && o.metadata == metadata
    }) {
        verify(workspace, existing)?;
        return Ok(existing.clone());
    }
    let base = format!("{label}-{}", &sha256[..24]);
    let mut revision = 1u64;
    loop {
        let id = if revision == 1 {
            base.clone()
        } else {
            format!("{base}-r{revision}")
        };
        if objects.iter().all(|o| o.object_id != id) {
            return register_expected_locked(
                workspace,
                source,
                collection,
                ObjectIdentity { id: &id, label },
                extension,
                metadata,
                Some((&sha256, size)),
            );
        }
        revision = revision.checked_add(1).ok_or("dataset revision overflow")?;
    }
}
pub(super) fn object(workspace: &Path, id: &str) -> Result<DatasetObject, String> {
    let object = objects(workspace)?
        .into_iter()
        .find(|object| object.object_id == id)
        .ok_or("dataset object is not registered")?;
    verify(workspace, &object)?;
    Ok(object)
}
fn verify(workspace: &Path, object: &DatasetObject) -> Result<(), String> {
    let mut path = workspace.to_path_buf();
    for part in object.file.path.components() {
        if !matches!(part, Component::Normal(_)) {
            return Err("invalid object path".into());
        }
        path.push(part);
        if path
            .symlink_metadata()
            .map_err(|error| error.to_string())?
            .is_symlink()
        {
            return Err("symlink in registered object".into());
        }
    }
    if digest_file(&path)? != (object.file.sha256.clone(), object.file.size) {
        return Err("registered object checksum mismatch".into());
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Install {
    object_id: String,
    collection: String,
    filename: String,
    staging: String,
}

fn clean_staging(workspace: &Path) -> Result<(), String> {
    for collection in ["model", "observed"] {
        let root = workspace.join("assets/objects").join(collection);
        if !root.is_dir() {
            continue;
        }
        for entry in fs::read_dir(&root).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry.file_name().to_string_lossy().starts_with(".object-") {
                if !entry.file_type().map_err(|e| e.to_string())?.is_dir() {
                    return Err("invalid object staging directory".into());
                }
                fs::remove_dir_all(entry.path()).map_err(|e| e.to_string())?;
            }
        }
        sync_directory(&root)?;
    }
    Ok(())
}

pub(super) fn recover(workspace: &Path) -> Result<(), String> {
    let journal = workspace.join("assets/.object-publication.toml");
    if !journal.try_exists().map_err(|error| error.to_string())? {
        return clean_staging(workspace);
    }
    let install: Install = read_draft(&journal)?;
    if !valid_name(&install.object_id)
        || !valid_name(&install.filename)
        || !["model", "observed"].contains(&install.collection.as_str())
        || !install.staging.starts_with(".object-")
        || Path::new(&install.staging).components().count() != 1
    {
        return Err("invalid object installation intent".into());
    }
    let root = workspace.join("assets/objects").join(install.collection);
    let target = root.join(install.filename);
    if !objects(workspace)?
        .iter()
        .any(|object| object.object_id == install.object_id)
        && target.exists()
        && root.join(&install.staging).join("payload").exists()
        && same_file::is_same_file(&target, root.join(&install.staging).join("payload"))
            .map_err(|error| error.to_string())?
    {
        fs::remove_file(target).map_err(|error| error.to_string())?;
    }
    let staged = root.join(install.staging);
    if staged.exists() {
        if staged
            .symlink_metadata()
            .map_err(|error| error.to_string())?
            .is_symlink()
        {
            return Err("symlink in object stage".into());
        }
        fs::remove_dir_all(staged).map_err(|error| error.to_string())?;
    }
    sync_directory(&root)?;
    fs::remove_file(journal).map_err(|error| error.to_string())?;
    sync_directory(&workspace.join("assets"))?;
    clean_staging(workspace)
}

#[cfg(test)]
pub(super) fn register(
    workspace: &Path,
    source: &Path,
    collection: &str,
    id: &str,
    extension: &str,
    metadata: DatasetMetadata,
) -> Result<DatasetObject, String> {
    register_expected(
        workspace,
        source,
        collection,
        ObjectIdentity { id, label: id },
        extension,
        metadata,
        None,
    )
}
pub(super) fn register_expected(
    workspace: &Path,
    source: &Path,
    collection: &str,
    identity: ObjectIdentity<'_>,
    extension: &str,
    metadata: DatasetMetadata,
    expected: Option<(&str, u64)>,
) -> Result<DatasetObject, String> {
    let _guard = guard(workspace, true)?;
    register_expected_locked(
        workspace, source, collection, identity, extension, metadata, expected,
    )
}
fn register_expected_locked(
    workspace: &Path,
    source: &Path,
    collection: &str,
    identity: ObjectIdentity<'_>,
    extension: &str,
    metadata: DatasetMetadata,
    expected: Option<(&str, u64)>,
) -> Result<DatasetObject, String> {
    let ObjectIdentity { id, label } = identity;
    if !valid_name(id)
        || !valid_name(extension)
        || !["model", "observed"].contains(&collection)
        || metadata.kind.trim().is_empty()
    {
        return Err("invalid dataset object description".into());
    }
    if let Some(zone) = &metadata.operation_timezone {
        zone.parse::<chrono_tz::Tz>()
            .map_err(|error| error.to_string())?;
    }
    if metadata.first_at.is_some() != metadata.last_at.is_some()
        || metadata.first_at > metadata.last_at
    {
        return Err("invalid dataset coverage".into());
    }
    let root = workspace.join("assets/objects").join(collection);
    fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    if workspace
        .join("work/.prune-publication.toml")
        .try_exists()
        .map_err(|e| e.to_string())?
    {
        return Err("pending history pruning must recover before dataset registration".into());
    }
    recover(workspace)?;
    let (sha256, byte_length) = digest_file(source)?;
    if expected.is_some_and(|(sha, size)| sha != sha256 || size != byte_length) {
        return Err("selected dataset changed before registration".into());
    }
    if let Some(existing) = objects(workspace)?
        .into_iter()
        .find(|object| object.object_id == id)
    {
        if existing.collection != collection
            || existing.file.sha256 != sha256
            || existing.file.size != byte_length
            || existing.metadata != metadata
        {
            return Err("conflicting immutable dataset registration".into());
        }
        verify(workspace, &existing)?;
        return Ok(existing);
    }
    let staged = tempfile::Builder::new()
        .prefix(".object-")
        .tempdir_in(&root)
        .map_err(|error| error.to_string())?;
    let payload = staged.path().join("payload");
    super::copy_staged_tree(source, &payload)?;
    if digest_file(&payload)? != (sha256.clone(), byte_length) {
        return Err("dataset changed during registration".into());
    }
    File::open(&payload)
        .and_then(|file| file.sync_all())
        .map_err(|error| error.to_string())?;
    publication_boundary("object_staged");
    let journal = workspace.join("assets/.object-publication.toml");
    let reserved = ObservationStore::with_catalog(&database(workspace), false, |connection| {
        pollster::block_on(super::file_names::registered(connection, collection))
    })?;
    let filename = loop {
        let filename = super::file_names::available(&root, label, extension, &reserved)?;
        write_draft(
            &journal,
            &Install {
                object_id: id.into(),
                collection: collection.into(),
                filename: filename.clone(),
                staging: staged
                    .path()
                    .file_name()
                    .ok_or("missing object stage")?
                    .to_string_lossy()
                    .into_owned(),
            },
        )?;
        sync_directory(&workspace.join("assets"))?;
        publication_boundary("object_intent");
        match fs::hard_link(&payload, root.join(&filename)) {
            Ok(()) => break filename,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.to_string()),
        }
    };
    let result = (|| {
        sync_directory(&root)?;
        publication_boundary("object_payload");
        let object = DatasetObject {
            object_id: id.into(),
            registered_at: chrono::Utc::now().to_rfc3339(),
            collection: collection.into(),
            file: InputReference {
                path: Path::new("assets/objects").join(collection).join(&filename),
                kind: metadata.kind.clone(),
                sha256: sha256.clone(),
                size: byte_length,
            },
            metadata,
        };
        ObservationStore::with_catalog(&database(workspace), true, |connection| {
            pollster::block_on(async {
                connection
                    .execute("BEGIN IMMEDIATE", ())
                    .await
                    .map_err(|e| e.to_string())?;
                let result = async {
                    insert_object(connection, &object).await?;
                    connection
                        .execute("COMMIT", ())
                        .await
                        .map_err(|e| e.to_string())?;
                    Ok(())
                }
                .await;
                if result.is_err() {
                    let _ = connection.execute("ROLLBACK", ()).await;
                }
                result
            })
        })?;
        publication_boundary("object_catalog");
        Ok::<_, String>(())
    })();
    // The catalog commit acknowledges the canonical dataset. A cleanup retry
    // must not turn an installed dataset into a reported acquisition failure.
    let _cleanup = recover(workspace);
    result?;
    object(workspace, id)
}

async fn insert_object(
    connection: &turso::Connection,
    object: &DatasetObject,
) -> Result<(), String> {
    let text = |v: &str| Value::Text(v.into());
    let opt = |v: &Option<String>| v.as_ref().map(|v| text(v)).unwrap_or(Value::Null);
    let meta = &object.metadata;
    let filename = object
        .file
        .path
        .file_name()
        .ok_or("missing dataset filename")?
        .to_str()
        .ok_or("non-UTF8 dataset filename")?;
    let values = vec![
        text(&object.object_id),
        text(&object.collection),
        text(filename),
        text(&meta.kind),
        opt(&meta.provider),
        opt(&meta.variable),
        opt(&meta.units),
        opt(&meta.operation_timezone),
        opt(&meta.first_at),
        opt(&meta.last_at),
        text(&object.file.sha256),
        Value::Integer(i64::try_from(object.file.size).map_err(|e| e.to_string())?),
        text(&object.registered_at),
    ];
    connection
        .execute(
            "INSERT INTO registered_object VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            values,
        )
        .await
        .map_err(|e| e.to_string())?;
    for (index, source) in meta.sources.iter().enumerate() {
        let values = vec![
            text(&object.object_id),
            Value::Integer(i64::try_from(index).map_err(|e| e.to_string())?),
            text(&source.provider),
            text(&source.source_id),
            text(&source.sha256),
            Value::Integer(i64::try_from(source.byte_length).map_err(|e| e.to_string())?),
            opt(&source.request_start),
            opt(&source.request_end),
        ];
        connection
            .execute(
                "INSERT INTO registered_object_source VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                values,
            )
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub(super) fn snapshot_objects(
    workspace: &Path,
    destination: &Path,
    members: &[(PathBuf, super::RegisteredFile)],
) -> Result<(), String> {
    let available = objects(workspace)?;
    let mut selected = std::collections::BTreeMap::new();
    let mut bindings = Vec::new();
    for (path, reference) in members {
        if !["model", "observed"].contains(&reference.object.as_str()) {
            continue;
        }
        let filename = reference
            .member
            .as_ref()
            .ok_or("missing canonical member filename")?;
        let object = available
            .iter()
            .find(|o| {
                o.collection == reference.object && o.file.path.file_name() == filename.file_name()
            })
            .ok_or("selected dataset is absent from catalog")?;
        verify(workspace, object)?;
        selected.insert(object.object_id.clone(), object.clone());
        bindings.push((path, object.object_id.as_str()));
    }
    if bindings.is_empty() {
        return Ok(());
    }
    ObservationStore::create(destination, "UTC").map_err(|e| e.to_string())?;
    ObservationStore::with_catalog(destination, true, |connection| {
        pollster::block_on(async {
            connection
                .execute("BEGIN IMMEDIATE", ())
                .await
                .map_err(|e| e.to_string())?;
            let result = async {
                for object in selected.values() {
                    insert_object(connection, object).await?;
                }
                for (path, id) in bindings {
                    connection
                        .execute(
                            "INSERT INTO dataset_member VALUES (?1,?2)",
                            [path.to_str().ok_or("non-UTF8 portable member")?, id],
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                }
                connection
                    .execute("COMMIT", ())
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(())
            }
            .await;
            if result.is_err() {
                let _ = connection.execute("ROLLBACK", ()).await;
            }
            result
        })
    })?;
    ObservationStore::checkpoint_catalog(destination)?;
    File::open(destination)
        .and_then(|f| f.sync_all())
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub(super) fn snapshot_members(
    database: &Path,
) -> Result<std::collections::BTreeMap<PathBuf, DatasetObject>, String> {
    let objects = objects_from(database)?;
    ObservationStore::with_catalog(database, false, |connection| {
        pollster::block_on(async {
            let mut rows = connection
                .query(
                    "SELECT path,object_id FROM dataset_member ORDER BY path",
                    (),
                )
                .await
                .map_err(|e| e.to_string())?;
            let mut result = std::collections::BTreeMap::new();
            while let Some(row) = rows.next().await.map_err(|e| e.to_string())? {
                let path = PathBuf::from(text(&row, 0)?);
                if path
                    .components()
                    .any(|c| !matches!(c, Component::Normal(_)))
                {
                    return Err("invalid portable dataset path".into());
                }
                let id = text(&row, 1)?;
                let object = objects
                    .iter()
                    .find(|o| o.object_id == id)
                    .ok_or("portable dataset identity is absent")?;
                result.insert(path, object.clone());
            }
            Ok(result)
        })
    })
}

pub(super) fn remove_catalog_entry(workspace: &Path, id: &str) -> Result<(), String> {
    ObservationStore::with_catalog(&database(workspace), true, |connection| {
        pollster::block_on(async {
            connection
                .execute("BEGIN IMMEDIATE", ())
                .await
                .map_err(|error| error.to_string())?;
            let result = async {
                connection
                    .execute(
                        "DELETE FROM registered_object_source WHERE object_id=?1",
                        [id],
                    )
                    .await
                    .map_err(|error| error.to_string())?;
                connection
                    .execute("DELETE FROM registered_object WHERE object_id=?1", [id])
                    .await
                    .map_err(|error| error.to_string())?;
                connection
                    .execute("COMMIT", ())
                    .await
                    .map_err(|error| error.to_string())?;
                Ok(())
            }
            .await;
            if result.is_err() {
                let _ = connection.execute("ROLLBACK", ()).await;
            }
            result
        })
    })
}

#[cfg(test)]
mod publication_tests {
    use super::*;
    use crate::store::{CanonicalForecastMetadata, ForecastCatalog};
    fn metadata() -> DatasetMetadata {
        DatasetMetadata {
            kind: "model_input".into(),
            provider: None,
            variable: None,
            units: None,
            operation_timezone: None,
            first_at: None,
            last_at: None,
            sources: Vec::new(),
        }
    }
    fn forecast(workspace: &Path) -> ForecastCatalog {
        ForecastCatalog::open(
            workspace,
            Path::new("assets/registry.sqlite"),
            Path::new("assets/objects/forecast"),
        )
        .unwrap()
    }
    fn install_forecast(workspace: &Path) {
        forecast(workspace)
            .register_canonical(
                &workspace.join("source.nc"),
                &CanonicalForecastMetadata {
                    provider: "test".into(),
                    model: "test".into(),
                    product: "fc".into(),
                    cycle_utc: "2026-01-01T00:00:00Z".parse().unwrap(),
                },
            )
            .unwrap();
    }
    #[test]
    fn dataset_crash_child() {
        let Ok(workspace) = std::env::var("MGB_OPS_DATASET_TEST_ROOT") else {
            return;
        };
        let workspace = Path::new(&workspace);
        if std::env::var("MGB_OPS_DATASET_CRASH")
            .unwrap()
            .starts_with("forecast_")
        {
            install_forecast(workspace);
        } else {
            register(
                workspace,
                &workspace.join("source"),
                "model",
                "test",
                "hig",
                metadata(),
            )
            .unwrap();
        }
    }
    #[test]
    fn dataset_publication_recovers_before_and_after_catalog_commit() {
        for phase in [
            "object_staged",
            "object_intent",
            "object_payload",
            "object_catalog",
            "forecast_staged",
            "forecast_intent",
            "forecast_payload",
            "forecast_catalog",
        ] {
            let directory = tempfile::tempdir().unwrap();
            let workspace = directory.path();
            fs::create_dir(workspace.join("assets")).unwrap();
            ObservationStore::create(&database(workspace), "UTC").unwrap();
            fs::write(workspace.join("source"), b"original model input").unwrap();
            let occupied = [
                workspace.join("assets/objects/model/test.hig"),
                workspace.join("assets/objects/forecast/test-test-fc-20260101t000000z.nc"),
            ];
            for path in &occupied {
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, b"pre-existing file").unwrap();
            }
            let grid = crate::store::GridSeries {
                timeline: crate::store::IntervalAxis {
                    time_zone: "UTC".into(),
                    bounds: vec![crate::store::TimeInterval {
                        start: "2026-01-01T00:00:00".parse().unwrap(),
                        end: "2026-01-01T01:00:00".parse().unwrap(),
                    }],
                },
                grid: crate::store::RegularGridSpec {
                    requested_bbox: [0., 0., 1., 1.],
                    resolution_degrees: 1.,
                    latitudes: vec![0.5],
                    longitudes: vec![0.5],
                    effective_bbox: [0., 0., 1., 1.],
                },
                values: vec![0.],
                valid: vec![true],
                provenance: crate::store::Provenance {
                    source_ids: Vec::new(),
                    processing: serde_json::Value::Null,
                },
            };
            crate::store::write_grid_series(&workspace.join("source.nc"), &grid).unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "store::file_catalog::publication_tests::dataset_crash_child",
                    "--nocapture",
                ])
                .env("MGB_OPS_DATASET_TEST_ROOT", workspace)
                .env("MGB_OPS_DATASET_CRASH", phase)
                .status()
                .unwrap();
            assert_eq!(status.code(), Some(81), "{phase}");
            let committed = phase.ends_with("catalog");
            if phase.starts_with("forecast_") {
                let catalog = forecast(workspace);
                assert_eq!(
                    catalog.asset_choices().unwrap().len(),
                    usize::from(committed)
                );
                install_forecast(workspace);
                install_forecast(workspace);
                assert_eq!(forecast(workspace).asset_choices().unwrap().len(), 1);
            } else {
                let lock = guard(workspace, true).unwrap();
                recover(workspace).unwrap();
                recover(workspace).unwrap();
                assert_eq!(objects(workspace).unwrap().len(), usize::from(committed));
                drop(lock);
                register(
                    workspace,
                    &workspace.join("source"),
                    "model",
                    "test",
                    "hig",
                    metadata(),
                )
                .unwrap();
                register(
                    workspace,
                    &workspace.join("source"),
                    "model",
                    "test",
                    "hig",
                    metadata(),
                )
                .unwrap();
                assert_eq!(objects(workspace).unwrap().len(), 1);
            }
            for collection in ["model", "forecast"] {
                let root = workspace.join("assets/objects").join(collection);
                if root.exists() {
                    for entry in fs::read_dir(root).unwrap() {
                        assert!(entry.unwrap().file_type().unwrap().is_file(), "{phase}");
                    }
                }
            }
            assert_eq!(
                fs::read(workspace.join("source")).unwrap(),
                b"original model input"
            );
            for path in occupied {
                assert_eq!(fs::read(path).unwrap(), b"pre-existing file", "{phase}");
            }
        }
    }
    #[test]
    fn changed_selected_payload_is_rejected_before_registration() {
        let directory = tempfile::tempdir().unwrap();
        let workspace = directory.path();
        fs::create_dir(workspace.join("assets")).unwrap();
        ObservationStore::create(&database(workspace), "UTC").unwrap();
        let source = workspace.join("source");
        fs::write(&source, b"selected").unwrap();
        let expected = digest_file(&source).unwrap();
        fs::write(&source, b"changed").unwrap();
        let error = register_expected(
            workspace,
            &source,
            "model",
            ObjectIdentity {
                id: "test",
                label: "test",
            },
            "hig",
            metadata(),
            Some((&expected.0, expected.1)),
        )
        .unwrap_err();
        assert!(error.contains("changed before registration"));
        assert!(objects(workspace).unwrap().is_empty());
        assert_eq!(
            fs::read_dir(workspace.join("assets/objects/model"))
                .unwrap()
                .count(),
            0
        );
    }
}
