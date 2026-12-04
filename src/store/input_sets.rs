use super::{InputReference, publish_directory, read_draft, write_draft};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

// Cache pointers need atomic replacement during normal operation, but are disposable
// after a power loss. Durable exports use the separate synced publication path.
pub(crate) fn write_cache_json(path: &Path, value: &impl Serialize) -> Result<(), String> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = path.parent().ok_or("cache file needs a parent")?;
    let name = path
        .file_name()
        .ok_or("cache file needs a name")?
        .to_string_lossy();
    let temporary = parent.join(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| -> Result<(), String> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|e| e.to_string())?;
        file.write_all(&super::draft::record_bytes(path, value)?)
            .map_err(|e| e.to_string())?;
        file.write_all(b"\n").map_err(|e| e.to_string())?;
        drop(file);
        fs::rename(&temporary, path).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputSetManifest {
    pub id: String,
    pub created_at: String,
    pub engine: InputReference,
    pub recipe: super::ExecutionRecipe,
    pub files: Vec<InputReference>,
    #[serde(default)]
    pub objects: Vec<RegisteredFile>,
    #[serde(default)]
    pub observation_snapshot: Option<InputReference>,
    #[serde(default)]
    pub metadata_snapshots: Vec<InputReference>,
}

impl InputSetManifest {
    pub(crate) fn split_metadata(&mut self) {
        let mut metadata = Vec::new();
        self.files.retain(|file| {
            if portable_metadata_member(&file.path) {
                metadata.push(file.clone());
                false
            } else {
                !transient_metadata(&file.path)
            }
        });
        for file in metadata {
            if !self.metadata_snapshots.iter().any(|m| m.path == file.path) {
                self.metadata_snapshots.push(file);
            }
        }
        self.metadata_snapshots.sort_by(|a, b| a.path.cmp(&b.path));
    }
}
fn portable_metadata_member(path: &Path) -> bool {
    let local = local_member(path);
    local == Path::new("sources/datasets.sqlite")
        || local == Path::new("sources/forecasts/registry.sqlite")
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegisteredFile {
    pub path: PathBuf,
    pub object: String,
    #[serde(default)]
    pub member: Option<PathBuf>,
}

pub(super) fn object_filename(member: &InputReference) -> String {
    member
        .path
        .extension()
        .map(|e| format!("data.{}", e.to_string_lossy()))
        .unwrap_or_else(|| "data".into())
}
fn object_root(root: &Path) -> Result<PathBuf, String> {
    root.ancestors()
        .find(|p| p.join("assets/objects").is_dir())
        .map(|p| p.join("assets/objects"))
        .ok_or_else(|| "registered input objects are unavailable".into())
}
fn input_payload_root(root: &Path) -> Result<PathBuf, String> {
    if root.join("bundle.toml").is_file() {
        let bundle: super::BundleManifest = read_draft(&root.join("bundle.toml"))?;
        if !bundle.has_inputs {
            return Err("bundle has no retained scientific inputs".into());
        }
        Ok(root.join("inputs"))
    } else {
        Ok(root.to_path_buf())
    }
}
pub(crate) fn input_member(
    root: &Path,
    manifest: &InputSetManifest,
    member: &InputReference,
) -> Result<PathBuf, String> {
    let direct = input_payload_root(root)?.join(&member.path);
    if direct.is_file() {
        return Ok(direct);
    }
    let object = manifest
        .objects
        .iter()
        .find(|o| o.path == member.path)
        .ok_or("missing registered input member")?;
    if !valid_id(&object.object) {
        return Err("invalid object identity".into());
    }
    let relative = object
        .member
        .clone()
        .unwrap_or_else(|| object_filename(member).into());
    if relative
        .components()
        .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return Err("invalid registered object member".into());
    }
    let base = object_root(root)?.join(&object.object);
    let mut path = base;
    for component in relative.components() {
        path.push(component);
        if fs::symlink_metadata(&path)
            .map_err(|e| e.to_string())?
            .file_type()
            .is_symlink()
        {
            return Err("symlink in registered object".into());
        }
    }
    Ok(path)
}
fn local_member(path: &Path) -> PathBuf {
    if path.starts_with("scenario-inputs") {
        path.components().skip(2).collect()
    } else {
        path.into()
    }
}
pub(super) fn scientific_member(path: &Path) -> bool {
    let local = local_member(path);
    local.starts_with("sources") || local.starts_with("baseline/Input")
}
pub(super) fn transient_metadata(path: &Path) -> bool {
    let local = local_member(path);
    let path = local.as_path();
    portable_metadata_member(path)
        || path
            .extension()
            .is_some_and(|extension| extension == "lock")
        || path.starts_with("sources/forecasts")
            && path
                .extension()
                .is_some_and(|extension| extension == "sqlite" || extension == "lock")
        || path.file_name().is_some_and(|name| {
            name.to_string_lossy().ends_with(".sqlite-wal")
                || name.to_string_lossy().ends_with(".sqlite-shm")
        })
}
pub(crate) fn register_input_members(
    workspace: &Path,
    source: &Path,
    manifest: &mut InputSetManifest,
) -> Result<(), String> {
    register_files(workspace, source, manifest)
}
fn register_files(
    workspace: &Path,
    source: &Path,
    manifest: &mut InputSetManifest,
) -> Result<(), String> {
    let snapshot = source.join("sources/datasets.sqlite");
    let portable = if snapshot.is_file() {
        super::file_catalog::snapshot_members(&snapshot)?
    } else {
        std::collections::BTreeMap::new()
    };
    let mut imported = std::collections::BTreeMap::new();
    let mut forecast_files = std::collections::BTreeMap::new();
    for (path, object) in &portable {
        let member = manifest
            .files
            .iter()
            .find(|f| &f.path == path)
            .ok_or("portable catalog selects an unreferenced payload")?;
        if member.sha256 != object.file.sha256
            || member.size != object.file.size
            || super::digest_file(&input_member(source, manifest, member)?)?
                != (member.sha256.clone(), member.size)
        {
            return Err("portable dataset payload failed selected input verification".into());
        }
    }
    for (path, object) in portable {
        let member = manifest
            .files
            .iter()
            .find(|f| f.path == path)
            .ok_or("portable catalog selects an unreferenced payload")?;
        if member.sha256 != object.file.sha256 || member.size != object.file.size {
            return Err("portable dataset differs from selected input".into());
        }
        let extension = object
            .file
            .path
            .extension()
            .and_then(|e| e.to_str())
            .ok_or("missing dataset extension")?;
        let installed = super::file_catalog::register_expected(
            workspace,
            &input_member(source, manifest, member)?,
            &object.collection,
            super::file_catalog::ObjectIdentity {
                id: &object.object_id,
                label: object
                    .file
                    .path
                    .file_stem()
                    .and_then(|name| name.to_str())
                    .ok_or("missing dataset filename")?,
            },
            extension,
            object.metadata,
            Some((&member.sha256, member.size)),
        )?;
        imported.insert(path, installed);
    }
    if source.join("sources/forecasts/registry.sqlite").is_file() {
        let origin = super::ForecastCatalog::open_read_only(
            source,
            Path::new("sources/forecasts/registry.sqlite"),
        )
        .map_err(|error| error.to_string())?;
        let target = super::ForecastCatalog::open(
            workspace,
            Path::new("assets/registry.sqlite"),
            Path::new("assets/objects/forecast"),
        )
        .map_err(|error| error.to_string())?;
        let ids: Vec<_> = manifest
            .recipe
            .document
            .scenarios
            .iter()
            .filter_map(|scenario| scenario.asset_id.clone())
            .collect();
        target
            .import_selected(&origin, &ids)
            .map_err(|error| error.to_string())?;
        for id in &ids {
            forecast_files.insert(
                origin.native_path(id).map_err(|e| e.to_string())?,
                target.native_path(id).map_err(|e| e.to_string())?,
            );
        }
    }
    for (id, child) in &manifest.recipe.scenario_inputs {
        let child_root = source.join("scenario-inputs").join(id);
        if child_root
            .join("sources/forecasts/registry.sqlite")
            .is_file()
        {
            let origin = super::ForecastCatalog::open_read_only(
                &child_root,
                Path::new("sources/forecasts/registry.sqlite"),
            )
            .map_err(|e| e.to_string())?;
            let target = super::ForecastCatalog::open(
                workspace,
                Path::new("assets/registry.sqlite"),
                Path::new("assets/objects/forecast"),
            )
            .map_err(|e| e.to_string())?;
            target
                .import_selected(
                    &origin,
                    &child
                        .document
                        .scenarios
                        .iter()
                        .filter_map(|s| s.asset_id.clone())
                        .collect::<Vec<_>>(),
                )
                .map_err(|e| e.to_string())?;
            for asset in child
                .document
                .scenarios
                .iter()
                .filter_map(|s| s.asset_id.as_ref())
            {
                forecast_files.insert(
                    Path::new("scenario-inputs")
                        .join(id)
                        .join(origin.native_path(asset).map_err(|e| e.to_string())?),
                    target.native_path(asset).map_err(|e| e.to_string())?,
                );
            }
        }
    }
    manifest
        .files
        .retain(|file| !transient_metadata(&file.path));
    let mut objects = Vec::new();
    for file in &manifest.files {
        let src = input_member(source, manifest, file)?;
        if super::digest_file(&src)? != (file.sha256.clone(), file.size) {
            return Err("input changed before registration".into());
        }
        if let Some(existing) = imported.get(&file.path) {
            objects.push(RegisteredFile {
                path: file.path.clone(),
                object: existing.collection.clone(),
                member: Some(
                    existing
                        .file
                        .path
                        .file_name()
                        .ok_or("missing imported dataset filename")?
                        .into(),
                ),
            });
            continue;
        }
        let local = local_member(&file.path);
        if local.starts_with("sources/forecasts/objects/forecast") {
            let relative = forecast_files
                .get(&file.path)
                .ok_or("forecast payload is absent from selected catalog")?;
            if super::digest_file(&workspace.join(relative))? != (file.sha256.clone(), file.size) {
                return Err("forecast input differs from canonical registration".into());
            }
            objects.push(RegisteredFile {
                path: file.path.clone(),
                object: "forecast".into(),
                member: Some(
                    relative
                        .file_name()
                        .ok_or("missing forecast filename")?
                        .into(),
                ),
            });
            continue;
        }
        if local.starts_with("sources/imerg") {
            let recipe = if file.path.starts_with("scenario-inputs") {
                let scenario = file
                    .path
                    .iter()
                    .nth(1)
                    .and_then(|s| s.to_str())
                    .ok_or("missing input scenario")?;
                manifest
                    .recipe
                    .scenario_inputs
                    .get(scenario)
                    .ok_or("missing scenario recipe")?
                    .as_ref()
            } else {
                &manifest.recipe
            };
            let super::HistoricalRainfall::Imerg { object_ids } =
                &recipe.document.observed.historical_rainfall
            else {
                return Err("observed grid is absent from recipe".into());
            };
            let id = object_ids
                .iter()
                .enumerate()
                .find(|(index, _)| super::imerg_member(*index) == local)
                .map(|(_, id)| id)
                .ok_or("observed grid is absent from recipe")?;
            let existing = super::registered_imerg_path(workspace, id)?;
            if super::digest_file(&existing)? != (file.sha256.clone(), file.size) {
                return Err("observed grid differs from registration".into());
            }
            objects.push(RegisteredFile {
                path: file.path.clone(),
                object: "observed".into(),
                member: Some(
                    existing
                        .file_name()
                        .ok_or("missing observed object filename")?
                        .into(),
                ),
            });
            continue;
        }
        if let Some(existing) = super::file_catalog::registered_dataset_objects(workspace)?
            .into_iter()
            .find(|o| {
                o.collection == "observed"
                    && o.file.sha256 == file.sha256
                    && o.file.size == file.size
            })
        {
            objects.push(RegisteredFile {
                path: file.path.clone(),
                object: "observed".into(),
                member: Some(
                    existing
                        .file
                        .path
                        .file_name()
                        .ok_or("missing canonical observed filename")?
                        .into(),
                ),
            });
            continue;
        }
        let geometry = manifest.files.iter().any(|source| {
            local_member(&source.path) == Path::new("sources/geometry.gtp")
                && source.sha256 == file.sha256
                && source.size == file.size
        });
        let label = if geometry {
            "geometry".into()
        } else {
            file.path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .chars()
                .map(|character| {
                    if character.is_ascii_alphanumeric() {
                        character.to_ascii_lowercase()
                    } else {
                        '-'
                    }
                })
                .take(36)
                .collect::<String>()
        };
        let id = format!("{label}-{}", &file.sha256[..24]);
        let extension = if geometry {
            "gtp"
        } else {
            file.path
                .extension()
                .and_then(|extension| extension.to_str())
                .unwrap_or("dat")
        };
        let stored = super::file_catalog::register_expected(
            workspace,
            &src,
            "model",
            super::file_catalog::ObjectIdentity {
                id: &id,
                label: &label,
            },
            extension,
            super::DatasetMetadata {
                kind: "model_input".into(),
                provider: None,
                variable: None,
                units: None,
                operation_timezone: None,
                first_at: None,
                last_at: None,
                sources: Vec::new(),
            },
            None,
        )?;
        objects.push(RegisteredFile {
            path: file.path.clone(),
            object: "model".into(),
            member: Some(
                stored
                    .file
                    .path
                    .file_name()
                    .ok_or("missing model filename")?
                    .into(),
            ),
        });
    }
    manifest.objects = objects.clone();
    manifest.recipe.registered_inputs = objects;
    Ok(())
}
fn operation_from_selection(manifest: &InputSetManifest) -> super::OperationManifest {
    super::OperationManifest {
        preparation_sha256: None,
        state: "captured".into(),
        recipe: manifest.recipe.clone(),
        inputs: manifest.files.clone(),
        scenarios: manifest
            .recipe
            .document
            .scenarios
            .iter()
            .map(|scenario| super::ScenarioRecord {
                id: scenario.id.clone(),
                state: "pending".into(),
                started_at: None,
                finished_at: None,
                exit_code: None,
                signal: None,
                error: None,
                stdout: None,
                stderr: None,
                simulation_result: None,
            })
            .collect(),
        created_at: manifest.created_at.clone(),
        finished_at: None,
        error: None,
    }
}
fn from_run(id: String, operation: super::OperationManifest) -> InputSetManifest {
    InputSetManifest {
        id,
        created_at: operation.created_at,
        engine: operation.recipe.engine_identity.clone(),
        objects: operation.recipe.registered_inputs.clone(),
        metadata_snapshots: operation
            .inputs
            .iter()
            .filter(|f| portable_metadata_member(&f.path))
            .cloned()
            .collect(),
        observation_snapshot: operation
            .inputs
            .iter()
            .find(|file| file.path == Path::new("sources/observations.sqlite"))
            .cloned(),
        recipe: operation.recipe,
        files: operation
            .inputs
            .into_iter()
            .filter(|file| {
                file.path != Path::new("sources/observations.sqlite")
                    && !portable_metadata_member(&file.path)
            })
            .collect(),
    }
}
pub(crate) fn register_imported_selection(
    workspace: &Path,
    source: &Path,
    mut manifest: InputSetManifest,
    retain: bool,
) -> Result<PathBuf, String> {
    register_files(workspace, source, &mut manifest)?;
    let path = workspace.join("runs").join(format!("{}.toml", manifest.id));
    let mut run = if path.is_file() {
        super::run_cache::read_run_attempt(&path)?
    } else {
        super::RunAttemptManifest::new(manifest.id.clone())
    };
    run.state = "captured".into();
    run.retained |= retain;
    run.operation = Some(operation_from_selection(&manifest));
    super::write_run_attempt(workspace, &run)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CurrentInputSet {
    pub id: String,
    pub saved_to: Option<PathBuf>,
}

pub(super) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 96
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && !id.ends_with('.')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

pub fn current_input_set(workspace: &Path) -> Result<Option<CurrentInputSet>, String> {
    super::active_experiment_id(workspace)
        .map(|id| id.map(|id| CurrentInputSet { id, saved_to: None }))
}
pub fn current_input_root(workspace: &Path) -> Result<Option<PathBuf>, String> {
    Ok(current_input_set(workspace)?
        .map(|set| workspace.join("runs").join(format!("{}.toml", set.id))))
}
pub(super) fn input_read_lock(root: &Path) -> Result<Option<fs::File>, String> {
    let Some(objects) = root
        .ancestors()
        .map(|p| p.join("assets"))
        .find(|p| p.join("objects").is_dir())
    else {
        return Ok(None);
    };
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(objects.join(".objects.lock"))
        .map_err(|e| e.to_string())?;
    file.lock_shared().map_err(|e| e.to_string())?;
    Ok(Some(file))
}
pub fn read_input_set(root: &Path) -> Result<InputSetManifest, String> {
    let _objects = input_read_lock(root)?;
    read_input_set_unlocked(root)
}
pub(super) fn read_input_set_unlocked(root: &Path) -> Result<InputSetManifest, String> {
    let manifest = if root.is_file() {
        let run = super::run_cache::read_run_attempt(root)?;
        from_run(
            run.attempt_id,
            run.operation.ok_or("run has no retained recipe")?,
        )
    } else if root.join("active.toml").is_file() {
        let run = super::run_cache::read_run_attempt(&super::run_manifest_path(root)?)?;
        from_run(
            run.attempt_id,
            run.operation.ok_or("run has no retained recipe")?,
        )
    } else if root
        .ancestors()
        .any(|path| path.file_name().is_some_and(|name| name == "work"))
    {
        read_draft::<InputSetManifest>(&root.join("input-set.toml"))?
    } else {
        return Err("select an authoritative run record or a portable input export".into());
    };
    if !valid_id(&manifest.id) {
        return Err("unsupported input set".into());
    }
    if manifest.files.iter().any(|f| !scientific_member(&f.path)) {
        return Err("input set contains a generated artifact or invalid path".into());
    }
    if manifest.files.is_empty() {
        return Err("empty input selection".into());
    }
    let mut seen = std::collections::HashSet::new();
    for member in &manifest.files {
        if !seen.insert(&member.path)
            || member
                .path
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err("invalid or duplicate input member".into());
        }
    }
    if let Some(snapshot) = &manifest.observation_snapshot
        && snapshot.path != Path::new("sources/observations.sqlite")
    {
        return Err("invalid portable observation snapshot".into());
    }
    let payload = input_payload_root(root)?;
    for metadata in &manifest.metadata_snapshots {
        if !portable_metadata_member(&metadata.path)
            || super::digest_file(&payload.join(&metadata.path))?
                != (metadata.sha256.clone(), metadata.size)
        {
            return Err("portable dataset catalog failed integrity verification".into());
        }
    }
    if payload.join("sources").is_dir()
        || payload.join("baseline/Input").is_dir()
        || payload.join("scenario-inputs").is_dir()
    {
        let mut actual = super::operation::collect_selected_inputs(
            &payload,
            &[
                Path::new("baseline/Input"),
                Path::new("sources"),
                Path::new("scenario-inputs"),
            ],
        )?;
        let present = actual
            .iter()
            .filter(|f| portable_metadata_member(&f.path))
            .cloned()
            .collect::<Vec<_>>();
        let mut expected = manifest.metadata_snapshots.clone();
        expected.sort_by(|a, b| a.path.cmp(&b.path));
        let mut present = present;
        present.sort_by(|a, b| a.path.cmp(&b.path));
        if present != expected {
            return Err("portable metadata index has unexpected or missing catalogs".into());
        }
        if let Some(snapshot) = &manifest.observation_snapshot {
            if !actual.contains(snapshot) {
                return Err("invalid portable observation snapshot".into());
            }
            actual.retain(|m| m.path != snapshot.path);
        }
        actual.retain(|file| scientific_member(&file.path) && !transient_metadata(&file.path));
        actual.sort_by(|a, b| a.path.cmp(&b.path));
        if actual != manifest.files {
            return Err("input-set payload has unexpected or missing members".into());
        }
    } else {
        if manifest.objects.len() != manifest.files.len() || manifest.observation_snapshot.is_some()
        {
            return Err("registration member index is incomplete".into());
        }
        for member in &manifest.files {
            let path = input_member(root, &manifest, member)?;
            if super::digest_file(&path)? != (member.sha256.clone(), member.size) {
                return Err("input-set payload does not match its complete index".into());
            }
        }
    }
    let recipe = &manifest.recipe;
    if recipe.engine_identity != manifest.engine {
        return Err("input-set engine identity differs from recipe".into());
    }
    let scenarios = &recipe.document.scenarios;
    let resolved = recipe
        .workspace_scenarios
        .as_ref()
        .ok_or("missing resolved scenarios")?;
    if scenarios.is_empty() || scenarios.len() != resolved.len() {
        return Err("invalid resolved scenario membership".into());
    }
    let mut seen = std::collections::HashSet::new();
    for scenario in scenarios {
        let id = &scenario.id;
        if !valid_id(id) || !seen.insert(id) {
            return Err("invalid scenario identity".into());
        }
        if let Some(base) = &scenario.base
            && (base == id || !seen.contains(base))
        {
            return Err("invalid scenario base".into());
        }
    }
    Ok(manifest)
}

/// A checked private copy. Dropping it before publication removes the stage.
pub(crate) struct StagedPreparation {
    path: PathBuf,
    workspace: PathBuf,
    manifest: InputSetManifest,
    published: bool,
}

impl StagedPreparation {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn publish(mut self) -> Result<PathBuf, String> {
        let record =
            register_imported_selection(&self.workspace, &self.path, self.manifest.clone(), false)?;
        let metadata = self.manifest.metadata_snapshots.clone();
        self.manifest = read_input_set(&record)?;
        self.manifest.metadata_snapshots = metadata;
        write_cache_json(&self.path.join("input-set.toml"), &self.manifest)?;
        self.published = true;
        Ok(self.path.clone())
    }
}

impl Drop for StagedPreparation {
    fn drop(&mut self) {
        if !self.published {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

/// Create and verify an isolated copy, leaving the current pointer untouched.
pub(crate) fn stage_preparation(
    workspace: &Path,
    prepared: &Path,
    id: &str,
    copy: bool,
    operation: &super::OperationManifest,
    manifest_identity: &(String, u64),
) -> Result<StagedPreparation, String> {
    if !valid_id(id) {
        return Err("invalid input-set identity".into());
    }
    let work = workspace.join("work");
    fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let staged = work.join(format!(".inputs-{id}"));
    let engine = operation
        .inputs
        .iter()
        .find(|f| f.path == Path::new(super::PREPARED_ENGINE))
        .ok_or("preparation has no engine identity")?
        .clone();
    let stage_result = (|| -> Result<(), String> {
        if copy {
            super::copy_staged_tree(prepared, &staged)?;
        } else {
            fs::rename(prepared, &staged).map_err(|e| e.to_string())?;
        }
        if super::digest_file(&staged.join("manifest.toml"))? != *manifest_identity {
            return Err("prepared manifest changed while freezing".into());
        }
        super::read_operation_manifest(&staged)?;
        Ok(())
    })();
    if let Err(error) = stage_result {
        let _ = fs::remove_dir_all(&staged);
        return Err(error);
    }
    let mut manifest = InputSetManifest {
        id: id.into(),
        created_at: operation.created_at.clone(),
        engine,
        recipe: operation.recipe.clone(),
        objects: Vec::new(),
        observation_snapshot: None,
        metadata_snapshots: Vec::new(),
        files: operation
            .inputs
            .iter()
            .filter(|f| scientific_member(&f.path))
            .cloned()
            .collect(),
    };
    manifest.split_metadata();
    Ok(StagedPreparation {
        path: staged,
        workspace: workspace.to_path_buf(),
        manifest,
        published: false,
    })
}

pub(crate) fn publish_captured_input_set(
    workspace: &Path,
    staged: &Path,
    id: &str,
    retain: bool,
) -> Result<PathBuf, String> {
    let manifest = read_input_set(staged)?;
    if manifest.id != id {
        return Err("input-set identity mismatch".into());
    }
    let destination = register_imported_selection(workspace, staged, manifest, retain)?;
    fs::remove_dir_all(staged).map_err(|e| e.to_string())?;
    Ok(destination)
}

/// Check that a run selects exactly the immutable files and recipe it captured.
pub(crate) fn validate_run_inputs(
    run: &super::OperationManifest,
    inputs: &InputSetManifest,
) -> Result<(), String> {
    fn scientific_files(files: &[InputReference]) -> Vec<InputReference> {
        let mut result: Vec<_> = files
            .iter()
            .filter(|file| {
                let local = local_member(&file.path);
                !transient_metadata(&file.path)
                    && local != Path::new("sources/observations.sqlite")
                    && !local.starts_with("sources/objects/observed")
            })
            .cloned()
            .collect();
        result.sort_by(|a, b| a.path.cmp(&b.path));
        result
    }
    fn scientific_recipe(recipe: &mut super::ExecutionRecipe) {
        recipe.registered_inputs.clear();
        for child in recipe.scenario_inputs.values_mut() {
            scientific_recipe(child);
        }
    }
    // Portable observation/catalog snapshots project the same immutable
    // registry revision into independent files. Their transport indexes and
    // object locations are not additional scientific choices.
    let mut expected = inputs.recipe.clone();
    let mut actual = run.recipe.clone();
    scientific_recipe(&mut expected);
    scientific_recipe(&mut actual);
    if scientific_files(&inputs.files) != scientific_files(&run.inputs) || expected != actual {
        return Err("input values or recipe do not match the run".into());
    }
    Ok(())
}

/// Resolve shared immutable members into disposable execution storage.
fn snapshot_forecasts(
    root: &Path,
    manifest: &InputSetManifest,
    destination: &Path,
) -> Result<(), String> {
    snapshot_forecasts_at(root, manifest, destination, Path::new(""))
}
fn snapshot_forecasts_at(
    root: &Path,
    manifest: &InputSetManifest,
    destination: &Path,
    prefix: &Path,
) -> Result<(), String> {
    for (id, child) in &manifest.recipe.scenario_inputs {
        let mut selected = manifest.clone();
        selected.recipe = child.as_ref().clone();
        let payload = input_payload_root(root)?.join("scenario-inputs").join(id);
        let child_source = if payload.is_dir() {
            payload
        } else {
            root.to_path_buf()
        };
        snapshot_forecasts_at(
            &child_source,
            &selected,
            &destination.join("scenario-inputs").join(id),
            &prefix.join("scenario-inputs").join(id),
        )?;
    }
    if manifest.recipe.observation_registry_id.is_none()
        && !manifest.recipe.scenario_inputs.is_empty()
    {
        return Ok(());
    }
    if destination
        .join("sources/forecasts/registry.sqlite")
        .is_file()
    {
        return Ok(());
    }
    let ids: Vec<_> = manifest
        .recipe
        .document
        .scenarios
        .iter()
        .filter_map(|scenario| scenario.asset_id.clone())
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let payload = input_payload_root(root)?;
    let (workspace, catalog) = if payload.join("sources/forecasts/registry.sqlite").is_file() {
        (
            payload.clone(),
            payload.join("sources/forecasts/registry.sqlite"),
        )
    } else {
        let workspace = root
            .ancestors()
            .find(|path| path.join("assets/registry.sqlite").is_file())
            .ok_or("forecast registry is unavailable")?
            .to_path_buf();
        let catalog = workspace.join("assets/registry.sqlite");
        (workspace, catalog)
    };
    let source = super::ForecastCatalog::open_read_only(&workspace, &catalog)
        .map_err(|error| error.to_string())?;
    let mut filenames = std::collections::BTreeMap::new();
    for id in &ids {
        let native = source.native_path(id).map_err(|e| e.to_string())?;
        if let Some(member) = manifest.objects.iter().find(|member| {
            member.object == "forecast"
                && member.member.as_ref().and_then(|p| p.file_name()) == native.file_name()
                && member
                    .path
                    .strip_prefix(prefix)
                    .is_ok_and(|p| p.starts_with("sources/forecasts/objects/forecast"))
        }) {
            filenames.insert(
                id.clone(),
                member
                    .path
                    .file_name()
                    .ok_or("missing forecast member name")?
                    .into(),
            );
        }
    }
    source
        .snapshot_selected_named(
            &destination.join("sources/forecasts"),
            &ids.into_iter()
                .map(|asset_id| super::ForecastSnapshotSelection { asset_id })
                .collect::<Vec<_>>(),
            &filenames,
        )
        .map_err(|error| error.to_string())?;
    Ok(())
}

fn snapshot_datasets(
    root: &Path,
    manifest: &InputSetManifest,
    destination: &Path,
) -> Result<(), String> {
    let target = destination.join("sources/datasets.sqlite");
    let payload = input_payload_root(root)?.join("sources/datasets.sqlite");
    if target.is_file() {
        return Ok(());
    }
    if payload.is_file() {
        super::copy_staged_tree(&payload, &target)?;
        return Ok(());
    }
    if manifest.objects.is_empty() {
        return Ok(());
    }
    let workspace = root
        .ancestors()
        .find(|r| r.join("assets/registry.sqlite").is_file())
        .ok_or("dataset registry is unavailable")?;
    let members = manifest
        .objects
        .iter()
        .map(|o| (o.path.clone(), o.clone()))
        .collect::<Vec<_>>();
    super::file_catalog::snapshot_objects(workspace, &target, &members)
}

pub(crate) fn materialize_input_set(
    root: &Path,
    destination: &Path,
) -> Result<InputSetManifest, String> {
    let _objects = input_read_lock(root)?;
    let manifest = read_input_set_unlocked(root)?;
    publish_directory(destination, |stage| {
        for member in &manifest.files {
            let destination = stage.join(&member.path);
            fs::create_dir_all(destination.parent().ok_or("invalid input member")?)
                .map_err(|e| e.to_string())?;
            super::copy_staged_tree(&input_member(root, &manifest, member)?, &destination)?;
        }
        if let Some(snapshot) = &manifest.observation_snapshot {
            super::copy_staged_tree(
                &input_payload_root(root)?.join(&snapshot.path),
                &stage.join(&snapshot.path),
            )?;
        }
        for metadata in &manifest.metadata_snapshots {
            let destination = stage.join(&metadata.path);
            fs::create_dir_all(destination.parent().ok_or("missing metadata parent")?)
                .map_err(|e| e.to_string())?;
            super::copy_staged_tree(
                &input_payload_root(root)?.join(&metadata.path),
                &destination,
            )?;
            if super::digest_file(&destination)? != (metadata.sha256.clone(), metadata.size) {
                return Err("portable metadata changed while copying".into());
            }
        }
        snapshot_datasets(root, &manifest, stage)?;
        for file in super::collect_inputs(stage)? {
            if local_member(&file.path) == Path::new("sources/observations.sqlite")
                || portable_metadata_member(&file.path)
            {
                let mut name = stage.join(&file.path).into_os_string();
                name.push(".lock");
                fs::OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(PathBuf::from(name))
                    .map_err(|e| e.to_string())?;
                if local_member(&file.path) == Path::new("sources/forecasts/registry.sqlite") {
                    fs::OpenOptions::new()
                        .write(true)
                        .create(true)
                        .truncate(false)
                        .open(stage.join(&file.path).with_extension("forecast.lock"))
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        snapshot_forecasts(root, &manifest, stage)?;
        let mut local = manifest.clone();
        local.metadata_snapshots = super::collect_inputs(stage)?
            .into_iter()
            .filter(|f| portable_metadata_member(&f.path))
            .collect();
        local.split_metadata();
        local.objects.clear();
        write_draft(&stage.join("input-set.toml"), &local)?;
        read_input_set_unlocked(stage)
    })
}

fn snapshot_observations(
    root: &Path,
    recipe: &super::ExecutionRecipe,
    destination: &Path,
) -> Result<(), String> {
    for (id, child) in &recipe.scenario_inputs {
        let payload = input_payload_root(root)?.join("scenario-inputs").join(id);
        let source = if payload.is_dir() {
            payload
        } else {
            root.to_path_buf()
        };
        snapshot_observations(
            &source,
            child,
            &destination.join("scenario-inputs").join(id),
        )?;
    }
    if recipe.observation_registry_id.is_none() && !recipe.scenario_inputs.is_empty() {
        return Ok(());
    }
    if matches!(
        recipe.document.observed.historical_rainfall,
        super::HistoricalRainfall::ChuaStations { .. }
    ) {
        return Err("portable export of Chua rainfall selections is not supported; recipe replay requires the original collection".into());
    }
    let target = destination.join("sources/observations.sqlite");
    fs::create_dir_all(target.parent().ok_or("missing snapshot parent")?)
        .map_err(|e| e.to_string())?;
    if target.is_file() {
        return Ok(());
    }
    let payload = input_payload_root(root)?.join("sources/observations.sqlite");
    if payload.is_file() {
        super::copy_staged_tree(&payload, &target)?;
        let objects = payload
            .parent()
            .ok_or("missing source parent")?
            .join("objects/observed");
        if objects.is_dir() {
            let target = destination.join("sources/objects/observed");
            fs::create_dir_all(&target).map_err(|e| e.to_string())?;
            for entry in fs::read_dir(objects).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                if !entry.file_type().map_err(|e| e.to_string())?.is_file() {
                    return Err("invalid portable station dataset".into());
                }
                let native = target.join(entry.file_name());
                if native.exists() {
                    if super::digest_file(&native)? != super::digest_file(&entry.path())? {
                        return Err("portable station dataset differs from copied input".into());
                    }
                } else {
                    super::copy_staged_tree(&entry.path(), &native)?;
                }
            }
        }
        return Ok(());
    }
    let revision = recipe
        .document
        .observed
        .revision
        .ok_or("missing observation revision")?;
    let source = root
        .ancestors()
        .find(|p| p.join("assets/registry.sqlite").is_file())
        .map(|p| p.join("assets/registry.sqlite"))
        .unwrap_or_else(|| recipe.document.observed.path.clone());
    let store =
        super::ObservationStore::open_revision(&source, revision).map_err(|e| e.to_string())?;
    if recipe.observation_registry_id.as_deref()
        != Some(store.registry_id().map_err(|e| e.to_string())?.as_str())
    {
        return Err("observation registry identity differs from pinned inputs".into());
    }
    let doc = &recipe.document;
    let start = doc
        .historical_first_end
        .parse::<chrono::NaiveDateTime>()
        .map_err(|e| e.to_string())?;
    let end = doc
        .forecast_last_end
        .as_ref()
        .unwrap_or(&doc.historical_last_end)
        .parse::<chrono::NaiveDateTime>()
        .map_err(|e| e.to_string())?;
    let mut bounds = Vec::new();
    let mut at = start;
    while at <= end {
        bounds.push(super::TimeInterval {
            start: at - chrono::Duration::hours(1),
            end: at,
        });
        at += chrono::Duration::hours(1);
    }
    let timeline = super::IntervalAxis {
        time_zone: doc.time_zone.clone(),
        bounds,
    };
    let selection = super::ObservationSelection {
        provider_codes: Vec::new(),
        station_ids: recipe
            .selected_stations
            .iter()
            .map(|s| s.station_id.clone())
            .collect(),
    };
    if selection.station_ids.is_empty() {
        store.export_revision(&target)
    } else {
        store.snapshot_revision(
            &target,
            &selection,
            &timeline,
            &[],
            &recipe.selected_station_ids,
        )
    }
    .map_err(|e| e.to_string())
}

pub fn save_input_set(root: &Path, destination: &Path) -> Result<InputSetManifest, String> {
    let _objects = input_read_lock(root)?;
    let manifest = read_input_set_unlocked(root)?;
    if destination.starts_with(root) || root.starts_with(destination) {
        return Err("save inputs to an independent directory".into());
    }
    publish_directory(destination, |stage| {
        let mut exported = manifest.clone();
        for file in &manifest.files {
            let src = input_member(root, &manifest, file)?;
            let destination = stage.join(&file.path);
            fs::create_dir_all(destination.parent().ok_or("invalid input member")?)
                .map_err(|e| e.to_string())?;
            super::copy_staged_tree(&src, &destination)?;
        }
        for metadata in &manifest.metadata_snapshots {
            let target = stage.join(&metadata.path);
            fs::create_dir_all(target.parent().ok_or("missing metadata parent")?)
                .map_err(|e| e.to_string())?;
            super::copy_staged_tree(&input_payload_root(root)?.join(&metadata.path), &target)?;
            if super::digest_file(&target)? != (metadata.sha256.clone(), metadata.size) {
                return Err("portable metadata changed during export".into());
            }
        }
        snapshot_datasets(root, &manifest, stage)?;
        snapshot_forecasts(root, &manifest, stage)?;
        exported.objects.clear();
        snapshot_observations(root, &manifest.recipe, stage)?;
        let mut snapshots = super::collect_inputs(stage)?;
        snapshots.retain(|f| scientific_member(&f.path) && !transient_metadata(&f.path));
        exported.observation_snapshot = snapshots
            .iter()
            .find(|f| f.path == Path::new("sources/observations.sqlite"))
            .cloned();
        snapshots.retain(|f| f.path != Path::new("sources/observations.sqlite"));
        exported.files = snapshots;
        exported.metadata_snapshots = super::collect_inputs(stage)?
            .into_iter()
            .filter(|f| portable_metadata_member(&f.path))
            .collect();
        exported.files.sort_by(|a, b| a.path.cmp(&b.path));
        exported.recipe.registered_inputs.clear();
        let mut run = super::RunAttemptManifest::new(exported.id.clone());
        run.state = "captured".into();
        run.retained = true;
        let mut operation = operation_from_selection(&exported);
        operation.inputs.extend(exported.metadata_snapshots.clone());
        if let Some(snapshot) = &exported.observation_snapshot {
            operation.inputs.push(snapshot.clone());
        }
        run.operation = Some(operation);
        super::write_run_attempt(stage, &run)?;
        write_draft(
            &stage.join("active.toml"),
            &CurrentRunReference {
                run_id: exported.id.clone(),
            },
        )?;
        read_input_set_unlocked(stage)?;
        Ok(exported)
    })
}

pub(crate) fn save_current_inputs(
    workspace: &Path,
    destination: &Path,
) -> Result<InputSetManifest, String> {
    let workspace = workspace.canonicalize().map_err(|e| e.to_string())?;
    let destination = if destination.is_absolute() {
        destination.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| e.to_string())?
            .join(destination)
    };
    let parent = destination
        .parent()
        .ok_or("save destination needs a parent")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let destination = parent.join(
        destination
            .file_name()
            .ok_or("save destination needs a name")?,
    );
    if ["cache", "assets", "runs", "work", "results"]
        .iter()
        .any(|managed| destination.starts_with(workspace.join(managed)))
    {
        return Err(
            "save inputs outside managed cache, acquisition assets and manifest archive".into(),
        );
    }
    let workspace = workspace.as_path();
    let current = current_input_set(workspace)?.ok_or("no current inputs")?;
    let root = workspace.join("runs").join(format!("{}.toml", current.id));
    let result = save_input_set(&root, &destination)?;
    Ok(result)
}
pub(crate) fn discard_current_inputs(workspace: &Path) -> Result<(), String> {
    if let Some(id) = super::active_experiment_id(workspace)? {
        let mut run =
            super::run_cache::read_run_attempt(&workspace.join("runs").join(format!("{id}.toml")))?;
        run.retained = false;
        super::write_run_attempt(workspace, &run)?;
    }
    Ok(())
}
#[derive(Serialize)]
struct CurrentRunReference {
    run_id: String,
}

pub(crate) fn clean_materialized_inputs(root: &Path) -> Result<(), String> {
    if !root.join("input-set.toml").is_file() {
        return Err("missing frozen inputs".into());
    }
    fn clean(root: &Path) -> Result<(), String> {
        let children = root.join("scenario-inputs");
        if children.is_dir() {
            for entry in fs::read_dir(children).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                if !entry.file_type().map_err(|e| e.to_string())?.is_dir() {
                    return Err("invalid scenario input directory".into());
                }
                clean(&entry.path())?;
            }
        }
        for dir in ["forcing", "checkpoints"] {
            let path = root.join(dir);
            if path.is_dir() {
                fs::remove_dir_all(path).map_err(|e| e.to_string())?;
            }
        }
        for name in [super::PREPARED_ENGINE, "manifest.toml"] {
            let path = root.join(name);
            if path.is_file() {
                fs::remove_file(path).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }
    clean(root)?;
    Ok(())
}

#[cfg(test)]
mod registry_tests {
    use super::*;
    #[test]
    fn portable_catalogs_require_an_exact_authenticated_index() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("work/inputs");
        fs::create_dir_all(root.join("sources")).unwrap();
        fs::write(root.join("sources/geometry.gtp"), b"geometry").unwrap();
        let files = super::super::collect_inputs(&root).unwrap();
        let mut manifest = InputSetManifest {
            id: "test".into(),
            created_at: "2026-01-01T00:00:00Z".into(),
            engine: files[0].clone(),
            recipe: crate::store::recipe::test_recipe(),
            files,
            objects: Vec::new(),
            observation_snapshot: None,
            metadata_snapshots: Vec::new(),
        };
        let catalog = root.join("sources/datasets.sqlite");
        fs::write(&catalog, b"portable catalog").unwrap();
        write_draft(&root.join("input-set.toml"), &manifest).unwrap();
        assert_eq!(
            read_input_set(&root).unwrap_err(),
            "portable metadata index has unexpected or missing catalogs"
        );
        manifest.metadata_snapshots = super::super::collect_inputs(&root)
            .unwrap()
            .into_iter()
            .filter(|f| portable_metadata_member(&f.path))
            .collect();
        write_draft(&root.join("input-set.toml"), &manifest).unwrap();
        fs::write(&catalog, b"changed catalog").unwrap();
        assert_eq!(
            read_input_set(&root).unwrap_err(),
            "portable dataset catalog failed integrity verification"
        );
        fs::remove_file(catalog).unwrap();
        assert!(read_input_set(&root).is_err());
    }
    #[test]
    fn identical_baseline_members_with_different_extensions_share_one_object() {
        let temporary = tempfile::tempdir().unwrap();
        let workspace = temporary.path();
        fs::create_dir(workspace.join("assets")).unwrap();
        super::super::ObservationStore::create(&workspace.join("assets/registry.sqlite"), "UTC")
            .unwrap();
        let sources = workspace.join("work/source");
        fs::create_dir_all(sources.join("baseline/Input")).unwrap();
        fs::write(sources.join("baseline/Input/MINI.gtp"), b"same geometry").unwrap();
        fs::write(sources.join("baseline/Input/MINI.mgb"), b"same geometry").unwrap();
        fs::create_dir(sources.join("sources")).unwrap();
        fs::write(sources.join("sources/geometry.gtp"), b"same geometry").unwrap();
        let files = super::super::collect_inputs(&sources).unwrap();
        let mut manifest = InputSetManifest {
            id: "test".into(),
            created_at: "2026-01-01T00:00:00Z".into(),
            engine: files[0].clone(),
            recipe: crate::store::recipe::test_recipe(),
            files,
            objects: Vec::new(),
            observation_snapshot: None,
            metadata_snapshots: Vec::new(),
        };
        register_files(workspace, &sources, &mut manifest).unwrap();
        assert_eq!(manifest.objects[0].object, manifest.objects[1].object);
        let selection = workspace.join("runs/test.toml");
        for file in &manifest.files {
            assert_eq!(
                fs::read(input_member(&selection, &manifest, file).unwrap()).unwrap(),
                b"same geometry"
            );
        }
        assert_eq!(
            fs::read_dir(workspace.join("assets/objects/model"))
                .unwrap()
                .count(),
            1
        );
    }
}
