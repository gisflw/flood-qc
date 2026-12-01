use super::{OperationManifest, read_draft, sync_directory, sync_tree, write_draft};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

const JOURNAL: &str = "attempt.toml";
const PUBLICATION: &str = "work/.cache-publication.toml";
const PREVIOUS: &str = "work/.cache-previous";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetentionDecision {
    Retain,
    Discard,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CacheReplacement {
    pub expected_active: Option<String>,
    pub decision: RetentionDecision,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ActiveRun {
    run_id: String,
}

pub(crate) fn run_cache_root(workspace: &Path) -> PathBuf {
    workspace.join("cache")
}
pub(crate) fn is_managed_run_path(workspace: &Path, path: &Path) -> bool {
    [workspace.join("cache"), workspace.join("work")]
        .iter()
        .any(|root| path.starts_with(root.canonicalize().unwrap_or_else(|_| root.clone())))
}
pub(super) fn valid_run_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 96
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        && id != "."
        && id != ".."
}
fn access_lock(workspace: &Path) -> Result<File, String> {
    super::history::validate_roots(workspace)?;
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(workspace.join(".cache.lock"))
        .map_err(|error| error.to_string())
}
pub(super) fn lock_cache_exclusive(workspace: &Path) -> Result<File, String> {
    let lock = access_lock(workspace)?;
    lock.lock().map_err(|error| error.to_string())?;
    Ok(lock)
}
pub(super) fn pointer_identity_unlocked(workspace: &Path) -> Result<Option<String>, String> {
    let pointer = run_cache_root(workspace).join("active.toml");
    if !pointer.try_exists().map_err(|error| error.to_string())? {
        return Ok(None);
    }
    let active: ActiveRun = read_draft(&pointer)?;
    if !valid_run_id(&active.run_id) {
        return Err("invalid active experiment identity".into());
    }
    Ok(Some(active.run_id))
}
fn active_identity_unlocked(workspace: &Path) -> Result<Option<String>, String> {
    let Some(id) = pointer_identity_unlocked(workspace)? else {
        return Ok(None);
    };
    let attempt = read_run_attempt(&workspace.join("runs").join(format!("{id}.toml")))?;
    if attempt.state != "completed" {
        return Err("active experiment is not complete".into());
    }
    Ok(Some(id))
}
pub fn active_experiment_id(workspace: &Path) -> Result<Option<String>, String> {
    with_active_run(workspace, super::read_run_identity)
}
pub(crate) fn active_run(workspace: &Path) -> Result<Option<PathBuf>, String> {
    with_active_run(workspace, |root| Ok(root.to_path_buf()))
}
pub(crate) fn validate_cache_replacement(
    workspace: &Path,
    choice: Option<&CacheReplacement>,
) -> Result<(), String> {
    let current = active_experiment_id(workspace)?;
    match (current.as_ref(), choice) {
        (Some(_), None) => {
            Err("choose retain or discard for the active experiment before replacement".into())
        }
        (_, Some(choice)) if choice.expected_active != current => {
            Err("active experiment changed; review it and supply a new retention decision".into())
        }
        _ => Ok(()),
    }
}

/// Reserve a dated identity under the workspace operation lock.
pub(crate) fn allocate_run_id(
    workspace: &Path,
    reference: chrono::NaiveDateTime,
    time_zone: &str,
) -> Result<String, String> {
    use chrono::{Offset, TimeZone};
    use std::io::Write;
    let zone: chrono_tz::Tz = time_zone
        .parse()
        .map_err(|e: chrono_tz::ParseError| e.to_string())?;
    let zoned = zone
        .from_local_datetime(&reference)
        .single()
        .ok_or("ambiguous/nonexistent operational reference")?;
    let directory = workspace.join("runs");
    fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    let base = reference.format("%Y%m%d-%H").to_string();
    for index in 1u32.. {
        let id = if index == 1 {
            base.clone()
        } else {
            format!("{base}-{index:02}")
        };
        let path = directory.join(format!("{id}.toml"));
        if ["work"]
            .iter()
            .any(|root| workspace.join(root).join(&id).exists())
        {
            continue;
        }
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                let mut initial = RunAttemptManifest::new(id.clone());
                initial.reference_time = Some(zoned.to_rfc3339());
                initial.time_zone = Some(zone.name().into());
                initial.utc_offset_seconds = Some(zoned.offset().fix().local_minus_utc());
                let document = super::draft::record_bytes(&path, &initial)?;
                file.write_all(&document)
                    .and_then(|()| file.sync_all())
                    .map_err(|e| e.to_string())?;
                sync_directory(&directory)?;
                return Ok(id);
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.to_string()),
        }
    }
    unreachable!()
}

pub(crate) fn new_run_stage_for(workspace: &Path, id: &str) -> Result<PathBuf, String> {
    if !valid_run_id(id) {
        return Err("invalid run ID".into());
    }
    fs::create_dir_all(workspace.join("work")).map_err(|error| error.to_string())?;
    access_lock(workspace)?;
    let path = workspace.join("work").join(id);
    fs::create_dir(&path).map_err(|error| error.to_string())?;
    sync_directory(&workspace.join("work"))?;
    Ok(path)
}
pub(crate) fn run_stage_id(path: &Path) -> Result<&str, String> {
    path.file_name()
        .and_then(|name| name.to_str())
        .filter(|id| valid_run_id(id))
        .ok_or_else(|| "invalid run identity".into())
}

fn shared_cache_lease(workspace: &Path) -> Result<std::sync::Arc<File>, String> {
    use std::sync::{Arc, Mutex, OnceLock, Weak};
    static READERS: OnceLock<Mutex<std::collections::BTreeMap<PathBuf, Weak<File>>>> =
        OnceLock::new();
    let workspace = workspace.canonicalize().map_err(|e| e.to_string())?;
    let mut readers = READERS
        .get_or_init(|| Mutex::new(std::collections::BTreeMap::new()))
        .lock()
        .map_err(|_| "cache reader registry is unavailable")?;
    if let Some(file) = readers.get(&workspace).and_then(Weak::upgrade) {
        return Ok(file);
    }
    readers.retain(|_, file| file.strong_count() > 0);
    let file = access_lock(&workspace)?;
    file.lock_shared().map_err(|e| e.to_string())?;
    let file = Arc::new(file);
    readers.insert(workspace, Arc::downgrade(&file));
    Ok(file)
}

pub(crate) fn with_active_run<T>(
    workspace: &Path,
    read: impl FnOnce(&Path) -> Result<T, String>,
) -> Result<Option<T>, String> {
    loop {
        let lock = shared_cache_lease(workspace)?;
        if workspace.join(PUBLICATION).exists() {
            drop(lock);
            let operation = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(workspace.join(".operation.lock"))
                .map_err(|error| error.to_string())?;
            operation.try_lock().map_err(|error| format!("cache recovery requires the workspace operation lock; retry when the operation finishes: {error}"))?;
            recover_run_cache(workspace)?;
            continue;
        }
        if active_identity_unlocked(workspace)?.is_none() {
            return Ok(None);
        }
        return read(&run_cache_root(workspace)).map(Some);
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CachePublication {
    run_id: String,
    previous: Option<String>,
    decision: Option<RetentionDecision>,
}

fn rename_directory(source: &Path, destination: &Path) -> Result<(), String> {
    fs::rename(source, destination).map_err(|error| error.to_string())?;
    let from = source.parent().ok_or("directory has no parent")?;
    let to = destination.parent().ok_or("directory has no parent")?;
    sync_directory(from)?;
    if from != to {
        sync_directory(to)?;
    }
    Ok(())
}
fn installed_trial(root: &Path, id: &str) -> Result<bool, String> {
    let journal = root.join(JOURNAL);
    if !journal.try_exists().map_err(|error| error.to_string())? {
        return Ok(false);
    }
    let trial: PublicationJournal = read_draft(&journal)?;
    Ok(trial.run_id == id)
}
fn recover_publication_locked(workspace: &Path) -> Result<(), String> {
    let journal = workspace.join(PUBLICATION);
    if !journal.try_exists().map_err(|error| error.to_string())? {
        return Ok(());
    }
    let publication: CachePublication = read_draft(&journal)?;
    if !valid_run_id(&publication.run_id)
        || publication
            .previous
            .as_ref()
            .is_some_and(|id| !valid_run_id(id) || *id == publication.run_id)
    {
        return Err("invalid cache publication intent".into());
    }
    let cache = run_cache_root(workspace);
    let backup = workspace.join(PREVIOUS);
    let stage = workspace.join("work").join(&publication.run_id);
    let active = pointer_identity_unlocked(workspace)?;
    if active.as_deref() == Some(publication.run_id.as_str()) {
        if let Some(previous) = &publication.previous {
            let mut record =
                read_run_attempt(&workspace.join("runs").join(format!("{previous}.toml")))?;
            record.retained = match publication.decision {
                Some(RetentionDecision::Retain) => true,
                Some(RetentionDecision::Discard) => false,
                None => return Err("missing experiment retention decision".into()),
            };
            write_run_attempt(workspace, &record)?;
        }
        if backup.exists() {
            fs::remove_dir_all(&backup).map_err(|error| error.to_string())?;
            sync_directory(&workspace.join("work"))?;
        }
        if cache.join(JOURNAL).exists() {
            fs::remove_file(cache.join(JOURNAL)).map_err(|error| error.to_string())?;
            sync_directory(&cache)?;
        }
        if stage.exists() {
            fs::remove_dir_all(&stage).map_err(|error| error.to_string())?;
            sync_directory(&workspace.join("work"))?;
        }
    } else {
        if active != publication.previous && active.is_some() {
            return Err("cache publication conflicts with active identity".into());
        }
        if installed_trial(&cache, &publication.run_id)? {
            if stage.exists() {
                return Err("both staged and installed experiments exist during rollback".into());
            }
            rename_directory(&cache, &stage)?;
            cache_crash_boundary("recovery_new_moved");
        }
        if backup.exists() {
            if cache.exists() {
                return Err("previous cache and backup both exist during recovery".into());
            }
            rename_directory(&backup, &cache)?;
            cache_crash_boundary("recovery_restored");
        }
        if pointer_identity_unlocked(workspace)? != publication.previous {
            return Err("previous experiment could not be restored".into());
        }
        let mut record = read_run_attempt(
            &workspace
                .join("runs")
                .join(format!("{}.toml", publication.run_id)),
        )?;
        record.finish(
            "interrupted",
            Some("experiment publication did not commit".into()),
        );
        write_run_attempt(workspace, &record)?;
    }
    cache_crash_boundary("recovery_finished");
    fs::remove_file(journal).map_err(|error| error.to_string())?;
    sync_directory(&workspace.join("work"))
}

pub(crate) struct PublishedRun {
    pub(crate) root: PathBuf,
    pub(crate) recovery_warning: Option<String>,
}
pub(crate) fn publish_run_checked(
    workspace: &Path,
    stage: &Path,
    choice: Option<&CacheReplacement>,
    checked_commit: impl FnOnce(&dyn Fn() -> Result<(), String>) -> Result<(), String>,
) -> Result<PublishedRun, String> {
    let id = run_stage_id(stage)?;
    if stage.parent() != Some(workspace.join("work").as_path()) {
        return Err("invalid staged experiment path".into());
    }
    if stage
        .join("active.toml")
        .try_exists()
        .map_err(|e| e.to_string())?
    {
        return Err("staged experiment contains a reserved active reference".into());
    }
    let attempt = read_run_attempt(&stage.join(JOURNAL))?;
    if attempt.attempt_id != id || attempt.state != "completed" {
        return Err("experiment publication requires a complete run".into());
    }
    sync_tree(stage)?;
    let lock = access_lock(workspace)?;
    lock.lock().map_err(|error| error.to_string())?;
    recover_publication_locked(workspace)?;
    let previous = active_identity_unlocked(workspace)?;
    match (previous.as_ref(), choice) {
        (Some(_), None) => {
            return Err("choose retain or discard before replacing the experiment".into());
        }
        (_, Some(choice)) if choice.expected_active != previous => {
            return Err("active experiment changed since the retention decision".into());
        }
        _ => (),
    }
    write_draft(
        &workspace.join(PUBLICATION),
        &CachePublication {
            run_id: id.into(),
            previous,
            decision: choice.map(|choice| choice.decision),
        },
    )?;
    sync_directory(&workspace.join("work"))?;
    cache_crash_boundary("intent");
    let cache = run_cache_root(workspace);
    if cache.exists() {
        rename_directory(&cache, &workspace.join(PREVIOUS))?;
    }
    cache_crash_boundary("previous_moved");
    rename_directory(stage, &cache)?;
    cache_crash_boundary("installed");
    let published = std::cell::Cell::new(false);
    let result = checked_commit(&|| {
        write_draft(&cache.join("active.toml"), &ActiveRun { run_id: id.into() })?;
        published.set(true);
        sync_directory(&cache)?;
        cache_crash_boundary("committed");
        Ok(())
    });
    if published.get() {
        let cleanup = recover_publication_locked(workspace);
        let warning = result.err().or(cleanup.err());
        Ok(PublishedRun {
            root: cache,
            recovery_warning: warning,
        })
    } else {
        recover_publication_locked(workspace)?;
        result?;
        Err("experiment commit did not publish an active reference".into())
    }
}

#[cfg(test)]
pub(crate) fn publish_run(workspace: &Path, stage: &Path) -> Result<PathBuf, String> {
    let id = run_stage_id(stage)?;
    let mut attempt = RunAttemptManifest::new(id.into());
    attempt.finish("completed", None);
    let record = workspace.join("runs").join(format!("{id}.toml"));
    if record.is_file() {
        attempt.operation = read_run_attempt(&record)?.operation;
    }
    write_run_journal(stage, &attempt)?;
    let choice = active_experiment_id(workspace)?.map(|id| CacheReplacement {
        expected_active: Some(id),
        decision: RetentionDecision::Discard,
    });
    publish_run_checked(workspace, stage, choice.as_ref(), |commit| commit())
        .map(|published| published.root)
}

pub fn keep_run_results(workspace: &Path, id: &str, keep: bool) -> Result<(), String> {
    let operation = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(workspace.join(".operation.lock"))
        .map_err(|error| error.to_string())?;
    operation
        .try_lock()
        .map_err(|error| format!("workspace is busy: {error}"))?;
    recover_run_cache(workspace)?;
    super::history::recover_history(workspace)?;

    if !valid_run_id(id) {
        return Err("invalid run ID".into());
    }
    let lock = access_lock(workspace)?;
    lock.lock().map_err(|error| error.to_string())?;
    let mut attempt = read_run_attempt(&workspace.join("runs").join(format!("{id}.toml")))?;
    if !matches!(attempt.state.as_str(), "completed" | "captured") || attempt.operation.is_none() {
        return Err("retain a complete experiment or captured recipe".into());
    }
    attempt.retained = keep;
    write_run_attempt(workspace, &attempt)?;
    Ok(())
}
pub fn retained_run_results(workspace: &Path) -> Result<Vec<PathBuf>, String> {
    let lock = access_lock(workspace)?;
    lock.lock_shared().map_err(|error| error.to_string())?;
    let root = workspace.join("runs");
    if !root.exists() {
        return Ok(Vec::new());
    }
    let mut paths = Vec::new();
    for entry in fs::read_dir(root).map_err(|error| error.to_string())? {
        let path = entry.map_err(|error| error.to_string())?.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "toml")
            && read_run_attempt(&path)?.retained
        {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(into = "RunRecord", from = "RunRecord")]
pub(crate) struct RunAttemptManifest {
    pub attempt_id: String,
    #[serde(default)]
    pub reference_time: Option<String>,
    #[serde(default)]
    pub time_zone: Option<String>,
    #[serde(default)]
    pub utc_offset_seconds: Option<i32>,
    pub state: String,
    pub retained: bool,
    pub operation: Option<OperationManifest>,
    pub created_at: String,
    pub finished_at: Option<String>,
    pub error: Option<String>,
    pub diagnostics: Vec<RunDiagnostic>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RunRecord {
    attempt_id: String,
    reference_time: Option<String>,
    time_zone: Option<String>,
    utc_offset_seconds: Option<i32>,
    state: String,
    retained: bool,
    created_at: String,
    finished_at: Option<String>,
    error: Option<String>,
    preparation_sha256: Option<String>,
    recipe: Option<super::ExecutionRecipe>,
    inputs: RunInputs,
    scenarios: Vec<super::ScenarioRecord>,
    diagnostics: Vec<RunDiagnostic>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RunInputs {
    files: Vec<super::InputReference>,
}
impl From<RunAttemptManifest> for RunRecord {
    fn from(v: RunAttemptManifest) -> Self {
        let (preparation_sha256, recipe, files, scenarios) =
            v.operation
                .map_or((None, None, Vec::new(), Vec::new()), |op| {
                    (
                        op.preparation_sha256,
                        Some(op.recipe),
                        op.inputs,
                        op.scenarios,
                    )
                });
        Self {
            attempt_id: v.attempt_id,
            reference_time: v.reference_time,
            time_zone: v.time_zone,
            utc_offset_seconds: v.utc_offset_seconds,
            state: v.state,
            retained: v.retained,
            created_at: v.created_at,
            finished_at: v.finished_at,
            error: v.error,
            preparation_sha256,
            recipe,
            inputs: RunInputs { files },
            scenarios,
            diagnostics: v.diagnostics,
        }
    }
}
impl From<RunRecord> for RunAttemptManifest {
    fn from(v: RunRecord) -> Self {
        let operation = v.recipe.map(|recipe| OperationManifest {
            preparation_sha256: v.preparation_sha256,
            state: v.state.clone(),
            recipe,
            inputs: v.inputs.files,
            scenarios: v.scenarios,
            created_at: v.created_at.clone(),
            finished_at: v.finished_at.clone(),
            error: v.error.clone(),
        });
        Self {
            attempt_id: v.attempt_id,
            reference_time: v.reference_time,
            time_zone: v.time_zone,
            utc_offset_seconds: v.utc_offset_seconds,
            state: v.state,
            retained: v.retained,
            created_at: v.created_at,
            finished_at: v.finished_at,
            error: v.error,
            operation,
            diagnostics: v.diagnostics,
        }
    }
}

impl RunAttemptManifest {
    pub(crate) fn new(attempt_id: String) -> Self {
        Self {
            attempt_id,
            reference_time: None,
            time_zone: None,
            utc_offset_seconds: None,
            state: "preparing".into(),
            retained: false,
            operation: None,
            created_at: chrono::Utc::now().to_rfc3339(),
            finished_at: None,
            error: None,
            diagnostics: Vec::new(),
        }
    }

    pub(crate) fn finish(&mut self, state: &str, error: Option<String>) {
        self.state = state.into();
        self.finished_at = Some(chrono::Utc::now().to_rfc3339());
        self.error = error;
        if let Some(operation) = &mut self.operation {
            operation.state.clone_from(&self.state);
            operation.finished_at.clone_from(&self.finished_at);
            operation.error.clone_from(&self.error);
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RunDiagnostic {
    pub path: PathBuf,
    pub tail: String,
}

pub(crate) fn collect_run_diagnostics(root: &Path) -> Vec<RunDiagnostic> {
    fn visit(root: &Path, path: &Path, records: &mut Vec<RunDiagnostic>, remaining: &mut usize) {
        let Ok(entries) = fs::read_dir(path) else {
            return;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                visit(root, &entry.path(), records, remaining);
            } else if kind.is_file()
                && *remaining > 0
                && entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "log" || extension == "txt")
            {
                let bytes = (|| -> std::io::Result<Vec<u8>> {
                    let mut file = File::open(entry.path())?;
                    let count = (*remaining).min(4096) as u64;
                    file.seek(SeekFrom::Start(
                        file.metadata()?.len().saturating_sub(count),
                    ))?;
                    let mut bytes = Vec::new();
                    file.take(count).read_to_end(&mut bytes)?;
                    Ok(bytes)
                })();
                if let Ok(bytes) = bytes {
                    *remaining -= bytes.len();
                    records.push(RunDiagnostic {
                        path: entry
                            .path()
                            .strip_prefix(root)
                            .unwrap_or(&entry.path())
                            .to_path_buf(),
                        tail: String::from_utf8_lossy(&bytes).into_owned(),
                    });
                }
            }
        }
    }
    let mut records = Vec::new();
    visit(root, root, &mut records, &mut (64 * 1024));
    records.sort_by(|a, b| a.path.cmp(&b.path));
    records
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PublicationJournal {
    run_id: String,
}
pub(crate) fn write_run_journal(path: &Path, attempt: &RunAttemptManifest) -> Result<(), String> {
    let workspace = path
        .parent()
        .and_then(Path::parent)
        .ok_or("missing run workspace")?;
    write_run_attempt(workspace, attempt)?;
    write_draft(
        &path.join(JOURNAL),
        &PublicationJournal {
            run_id: attempt.attempt_id.clone(),
        },
    )
}

pub(crate) fn write_run_attempt(
    workspace: &Path,
    attempt: &RunAttemptManifest,
) -> Result<PathBuf, String> {
    if !valid_run_id(&attempt.attempt_id) {
        return Err("Invalid run attempt ID".into());
    }
    let directory = workspace.join("runs");
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let path = directory.join(format!("{}.toml", attempt.attempt_id));
    write_draft(&path, attempt)?;
    sync_directory(&directory)?;
    Ok(path)
}

pub(crate) fn read_run_attempt(path: &Path) -> Result<RunAttemptManifest, String> {
    let attempt: RunAttemptManifest = if path.file_name().is_some_and(|n| n == JOURNAL) {
        let journal: PublicationJournal = read_draft(path)?;
        if !valid_run_id(&journal.run_id) {
            return Err("invalid publication journal".into());
        }
        let workspace = path
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
            .ok_or("missing journal workspace")?;
        read_draft(
            &workspace
                .join("runs")
                .join(format!("{}.toml", journal.run_id)),
        )?
    } else {
        read_draft(path)?
    };
    if path.file_name().is_some_and(|n| n != JOURNAL)
        && path.file_stem().and_then(|n| n.to_str()) != Some(attempt.attempt_id.as_str())
    {
        return Err("run record identity differs from its filename".into());
    }
    if !valid_run_id(&attempt.attempt_id) {
        return Err("Invalid run attempt manifest".into());
    }
    Ok(attempt)
}

pub(crate) fn recover_run_cache(workspace: &Path) -> Result<(), String> {
    let lock = access_lock(workspace)?;
    lock.lock().map_err(|error| error.to_string())?;
    recover_publication_locked(workspace)?;
    let work = workspace.join("work");
    fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    for entry in fs::read_dir(&work).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let path = entry.path();
        if entry
            .file_type()
            .map_err(|error| error.to_string())?
            .is_dir()
            && valid_run_id(&entry.file_name().to_string_lossy())
            && path.join(JOURNAL).is_file()
        {
            let mut attempt = read_run_attempt(&path.join(JOURNAL))?;
            attempt.finish(
                "interrupted",
                Some("operation stopped before publication".into()),
            );
            attempt.diagnostics = collect_run_diagnostics(&path);
            write_run_attempt(workspace, &attempt)?;
            fs::remove_dir_all(path).map_err(|error| error.to_string())?;
        }
    }
    let runs = workspace.join("runs");
    if runs.is_dir() {
        let active = pointer_identity_unlocked(workspace)?;
        for entry in fs::read_dir(&runs).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry.path().extension().is_none_or(|e| e != "toml") {
                continue;
            }
            let mut record = read_run_attempt(&entry.path())?;
            if active.as_deref() == Some(record.attempt_id.as_str()) {
                continue;
            }
            if matches!(record.state.as_str(), "preparing" | "running") {
                record.finish(
                    "interrupted",
                    Some("operation stopped before publication".into()),
                );
                let stage = work.join(&record.attempt_id);
                record.diagnostics = collect_run_diagnostics(&stage);
                write_run_attempt(workspace, &record)?;
                if stage.is_dir() {
                    fs::remove_dir_all(stage).map_err(|e| e.to_string())?;
                }
            }
            let capture = work.join(format!(".{}", record.attempt_id));
            if capture.symlink_metadata().is_ok_and(|m| m.is_symlink()) {
                return Err("symlink in interrupted capture".into());
            }
            if capture.is_dir() {
                fs::remove_dir_all(capture).map_err(|e| e.to_string())?;
            }
            let inputs = work.join(format!(".inputs-{}", record.attempt_id));
            if inputs.symlink_metadata().is_ok_and(|m| m.is_symlink()) {
                return Err("symlink in interrupted input stage".into());
            }
            if inputs.is_dir() {
                fs::remove_dir_all(inputs).map_err(|e| e.to_string())?;
            }
        }
    }
    sync_directory(&work)
}

pub(crate) fn with_kept_run<T>(
    workspace: &Path,
    path: &Path,
    read: impl FnOnce(&Path) -> Result<T, String>,
) -> Result<T, String> {
    with_available_run(workspace, path, true, read)
}
pub(crate) fn with_available_run<T>(
    workspace: &Path,
    path: &Path,
    _allow_active: bool,
    read: impl FnOnce(&Path) -> Result<T, String>,
) -> Result<T, String> {
    if path != run_cache_root(workspace) {
        return Err("retained experiments preserve recipes; result access requires the active cache or an exported bundle".into());
    }
    with_active_run(workspace, read)?.ok_or_else(|| "no active experiment".into())
}

fn cache_crash_boundary(_phase: &str) {
    #[cfg(test)]
    if std::env::var("MGB_TEST_CACHE_CRASH_AT").as_deref() == Ok(_phase) {
        std::process::exit(78);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    fn workspace() -> tempfile::TempDir {
        fs::create_dir_all("runs").unwrap();
        tempfile::tempdir_in("runs").unwrap()
    }
    fn stage(workspace: &Path, id: &str, value: &str) -> PathBuf {
        let path = new_run_stage_for(workspace, id).unwrap();
        fs::write(path.join("value"), value).unwrap();
        let mut attempt = RunAttemptManifest::new(id.into());
        attempt.finish("completed", None);
        write_run_journal(&path, &attempt).unwrap();
        path
    }
    fn choice(id: &str, decision: RetentionDecision) -> CacheReplacement {
        CacheReplacement {
            expected_active: Some(id.into()),
            decision,
        }
    }

    #[test]
    fn replacement_requires_reviewed_identity_and_retains_only_recipe() {
        let root = workspace();
        let workspace = root.path();
        let first = stage(workspace, "first", "one");
        publish_run_checked(workspace, &first, None, |commit| commit()).unwrap();
        let second = stage(workspace, "second", "two");
        assert!(publish_run_checked(workspace, &second, None, |commit| commit()).is_err());
        let stale = choice("wrong", RetentionDecision::Discard);
        assert!(publish_run_checked(workspace, &second, Some(&stale), |commit| commit()).is_err());
        let retain = choice("first", RetentionDecision::Retain);
        let cache = publish_run_checked(workspace, &second, Some(&retain), |commit| commit())
            .unwrap()
            .root;
        assert_eq!(cache, workspace.join("cache"));
        assert_eq!(fs::read_to_string(cache.join("value")).unwrap(), "two");
        assert!(
            read_run_attempt(&workspace.join("runs/first.toml"))
                .unwrap()
                .retained
        );
        let no_archive = !workspace.join(PREVIOUS).exists()
            && !cache.join("first").exists()
            && !cache.join(JOURNAL).exists();
        assert!(no_archive);
    }

    #[test]
    fn replacement_waits_for_full_reader_and_cancel_restores_previous_tree() {
        let root = workspace();
        let workspace = root.path();
        let first = stage(workspace, "first", "one");
        publish_run_checked(workspace, &first, None, |commit| commit()).unwrap();
        let second = stage(workspace, "second", "two");
        let (reading, ready) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let (done, completed) = mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                with_active_run(workspace, |cache| {
                    reading.send(()).unwrap();
                    released.recv_timeout(Duration::from_secs(10)).unwrap();
                    assert_eq!(fs::read_to_string(cache.join("value")).unwrap(), "one");
                    Ok(())
                })
                .unwrap()
            });
            ready.recv_timeout(Duration::from_secs(10)).unwrap();
            scope.spawn(move || {
                let choice = choice("first", RetentionDecision::Discard);
                publish_run_checked(workspace, &second, Some(&choice), |commit| commit()).unwrap();
                done.send(()).unwrap();
            });
            assert!(completed.recv_timeout(Duration::from_millis(100)).is_err());
            release.send(()).unwrap();
            completed.recv_timeout(Duration::from_secs(10)).unwrap();
        });
        let third = stage(workspace, "third", "three");
        let discard = choice("second", RetentionDecision::Discard);
        assert!(
            publish_run_checked(workspace, &third, Some(&discard), |_| Err(
                "cancelled".into()
            ))
            .is_err()
        );
        with_active_run(workspace, |cache| {
            assert_eq!(fs::read_to_string(cache.join("value")).unwrap(), "two");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn cache_crash_child() {
        let Ok(workspace) = std::env::var("MGB_TEST_CACHE_WORKSPACE") else {
            return;
        };
        let workspace = Path::new(&workspace);
        if std::env::var("MGB_TEST_CACHE_ACTION").as_deref() == Ok("recover") {
            recover_run_cache(workspace).unwrap();
            panic!("cache recovery fault did not exit");
        }
        let second = workspace.join("work/second");
        let choice = pointer_identity_unlocked(workspace)
            .unwrap()
            .map(|id| CacheReplacement {
                expected_active: Some(id),
                decision: if std::env::var("MGB_TEST_CACHE_DECISION").as_deref() == Ok("discard") {
                    RetentionDecision::Discard
                } else {
                    RetentionDecision::Retain
                },
            });
        publish_run_checked(workspace, &second, choice.as_ref(), |commit| commit()).unwrap();
        panic!("crash boundary did not exit");
    }

    #[test]
    fn first_publication_and_repeated_rollback_recover_without_an_old_generation() {
        for empty in [false, true] {
            for phase in ["intent", "previous_moved", "installed", "committed"] {
                let directory = workspace();
                let workspace = directory.path();
                if empty {
                    fs::create_dir(workspace.join("cache")).unwrap();
                }
                stage(workspace, "second", "two");
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "store::run_cache::tests::cache_crash_child"])
                    .env("MGB_TEST_CACHE_WORKSPACE", workspace)
                    .env("MGB_TEST_CACHE_CRASH_AT", phase)
                    .status()
                    .unwrap();
                assert_eq!(status.code(), Some(78));
                recover_run_cache(workspace).unwrap();
                recover_run_cache(workspace).unwrap();
                assert_eq!(
                    active_experiment_id(workspace).unwrap().as_deref(),
                    (phase == "committed").then_some("second")
                );
                assert!(!workspace.join(PUBLICATION).exists());
                assert!(!workspace.join(PREVIOUS).exists());
            }
        }
        for decision in ["retain", "discard"] {
            for phase in [
                "recovery_new_moved",
                "recovery_restored",
                "recovery_finished",
            ] {
                let directory = workspace();
                let workspace = directory.path();
                let first = stage(workspace, "first", "one");
                publish_run_checked(workspace, &first, None, |commit| commit()).unwrap();
                stage(workspace, "second", "two");
                let child = |action: &str, boundary: &str| {
                    std::process::Command::new(std::env::current_exe().unwrap())
                        .args(["--exact", "store::run_cache::tests::cache_crash_child"])
                        .env("MGB_TEST_CACHE_WORKSPACE", workspace)
                        .env("MGB_TEST_CACHE_ACTION", action)
                        .env("MGB_TEST_CACHE_CRASH_AT", boundary)
                        .env("MGB_TEST_CACHE_DECISION", decision)
                        .status()
                        .unwrap()
                };
                assert_eq!(child("publish", "installed").code(), Some(78));
                assert_eq!(child("recover", phase).code(), Some(78));
                recover_run_cache(workspace).unwrap();
                recover_run_cache(workspace).unwrap();
                assert_eq!(
                    active_experiment_id(workspace).unwrap().as_deref(),
                    Some("first")
                );
                assert_eq!(
                    fs::read_to_string(workspace.join("cache/value")).unwrap(),
                    "one"
                );
                assert!(!workspace.join("work/second").exists());
                assert!(!workspace.join(PUBLICATION).exists());
            }
        }
    }
    #[test]
    fn an_interrupted_reservation_is_recovered_before_any_work_directory_exists() {
        let directory = workspace();
        let workspace = directory.path();
        let at = "2026-01-01T00:00:00".parse().unwrap();
        let id = allocate_run_id(workspace, at, "UTC").unwrap();
        assert!(!workspace.join("work").exists());
        recover_run_cache(workspace).unwrap();
        let record = workspace.join("runs").join(format!("{id}.toml"));
        assert_eq!(read_run_attempt(&record).unwrap().state, "interrupted");
    }

    #[test]
    fn process_interruption_recovers_each_publication_boundary() {
        for phase in ["intent", "previous_moved", "installed", "committed"] {
            let root = workspace();
            let workspace = root.path();
            let first = stage(workspace, "first", "one");
            publish_run_checked(workspace, &first, None, |commit| commit()).unwrap();
            stage(workspace, "second", "two");
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "store::run_cache::tests::cache_crash_child"])
                .env("MGB_TEST_CACHE_WORKSPACE", workspace)
                .env("MGB_TEST_CACHE_CRASH_AT", phase)
                .status()
                .unwrap();
            assert_eq!(status.code(), Some(78));
            recover_run_cache(workspace).unwrap();
            let expected = if phase == "committed" { "two" } else { "one" };
            with_active_run(workspace, |cache| {
                assert_eq!(fs::read_to_string(cache.join("value")).unwrap(), expected);
                Ok(())
            })
            .unwrap();
            let clean = !workspace.join(PUBLICATION).exists() && !workspace.join(PREVIOUS).exists();
            assert!(clean);
            assert_eq!(
                read_run_attempt(&workspace.join("runs/first.toml"))
                    .unwrap()
                    .retained,
                phase == "committed"
            );
        }
    }
}
