use crate::model::{
    EnginePlan, EngineStream, ProcessOutcome, capture_flood_source, decode_outputs, run_engine,
    write_metadata, write_rainfall,
};
use crate::store::{
    FLOOD_SOURCE_DIAGNOSTIC, FLOOD_SOURCE_FILE, RunAttemptManifest, ScenarioFailure,
    ScenarioRecord, active_run, collect_run_diagnostics, digest_file, publish_run_checked,
    read_basin_forcing, read_operation_manifest, recover_run_cache, run_stage_id,
    stage_working_inputs, sync_tree, write_run_attempt, write_run_journal, write_run_manifest,
};
use serde::Serialize;
use std::{
    fs::{self, OpenOptions},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationStage {
    Acquisition,
    Preparation,
    Scenarios,
    Finalization,
}

#[derive(Clone, Debug, Serialize)]
pub struct OperationProgress {
    pub stage: OperationStage,
    pub scenario: Option<String>,
    pub fraction: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub attempt: Option<PathBuf>,
    pub scenarios: Vec<ScenarioProgress>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ScenarioProgress {
    pub id: String,
    pub state: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationLogStream {
    Stdout,
    Stderr,
}

#[derive(Debug)]
pub enum OperationEvent {
    Stage(OperationStage),
    Download(super::acquisition::DownloadEvent),
    Selection {
        reference_time: String,
        time_zone: String,
        scenario_ids: Vec<String>,
    },
    Scenario(ScenarioProgress),
    EngineOutput {
        /// The scenario ID, or `None` for a standalone engine invocation.
        scenario: Option<String>,
        stream: OperationLogStream,
        /// Unmodified bytes. A chunk can end in the middle of a line or character.
        bytes: Vec<u8>,
    },
    EngineFinished {
        scenario: Option<String>,
    },
}

#[derive(Clone)]
struct Observer(Arc<dyn Fn(OperationEvent) + Send + Sync>);

impl std::fmt::Debug for Observer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Observer")
    }
}

#[derive(Clone, Default, Debug)]
pub struct OperationControl {
    cancelled: Arc<AtomicBool>,
    progress: Arc<Mutex<Option<OperationProgress>>>,
    committed: Arc<Mutex<bool>>,
    observer: Option<Observer>,
    force_acquisition: bool,
    replacement: Option<crate::store::CacheReplacement>,
}

impl OperationControl {
    /// Observe milestones and engine log chunks for a fresh action.
    ///
    /// Calls can originate on concurrent scenario workers. The observer should
    /// return promptly and handle its own output errors without panicking.
    pub fn with_observer(observer: impl Fn(OperationEvent) + Send + Sync + 'static) -> Self {
        Self {
            observer: Some(Observer(Arc::new(observer))),
            ..Self::default()
        }
    }

    pub(super) fn validate_replacement(&self, workspace: &Path) -> Result<(), OperationError> {
        crate::store::validate_cache_replacement(workspace, self.replacement.as_ref())
            .map_err(|e| store_error(workspace, e))
    }
    pub fn with_replacement(mut self, choice: crate::store::CacheReplacement) -> Self {
        self.replacement = Some(choice);
        self
    }

    pub fn with_force_acquisition(mut self, force: bool) -> Self {
        self.force_acquisition = force;
        self
    }
    pub(super) fn force_acquisition(&self) -> bool {
        self.force_acquisition
    }
    pub fn cancel(&self) {
        let committed = self.committed.lock().unwrap_or_else(|e| e.into_inner());
        if !*committed {
            self.cancelled.store(true, Ordering::Release);
        }
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
    pub fn progress(&self) -> Option<OperationProgress> {
        self.progress
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    pub(super) fn check(&self) -> Result<(), OperationError> {
        if self.is_cancelled() {
            Err(OperationError::Cancelled {
                message: "operation cancelled".into(),
            })
        } else {
            Ok(())
        }
    }
    pub(super) fn set_progress(
        &self,
        stage: OperationStage,
        scenario: Option<String>,
        attempt: Option<PathBuf>,
    ) {
        let changed = {
            let mut progress = self.progress.lock().unwrap_or_else(|e| e.into_inner());
            let changed = progress.as_ref().is_none_or(|value| value.stage != stage);
            let scenarios = progress
                .take()
                .map(|value| value.scenarios)
                .unwrap_or_default();
            *progress = Some(OperationProgress {
                stage,
                scenario,
                fraction: None,
                detail: None,
                attempt,
                scenarios,
            });
            changed
        };
        if changed {
            self.emit(|| OperationEvent::Stage(stage));
        }
    }
    pub(super) fn acquisition_progress(&self, detail: String, completed: usize, total: usize) {
        *self.progress.lock().unwrap_or_else(|e| e.into_inner()) = Some(OperationProgress {
            stage: OperationStage::Acquisition,
            scenario: None,
            fraction: (total > 0).then(|| completed as f64 / total as f64),
            detail: Some(detail),
            attempt: None,
            scenarios: Vec::new(),
        });
    }
    fn scenario_state(&self, id: &str, state: &str) {
        {
            let mut progress = self.progress.lock().unwrap_or_else(|e| e.into_inner());
            let Some(progress) = progress.as_mut() else {
                return;
            };
            if let Some(scenario) = progress.scenarios.iter_mut().find(|s| s.id == id) {
                scenario.state = state.into();
            } else {
                progress.scenarios.push(ScenarioProgress {
                    id: id.into(),
                    state: state.into(),
                });
            }
        }
        self.emit(|| {
            OperationEvent::Scenario(ScenarioProgress {
                id: id.into(),
                state: state.into(),
            })
        });
    }

    fn emit(&self, event: impl FnOnce() -> OperationEvent) {
        if let Some(observer) = &self.observer {
            (observer.0)(event());
        }
    }

    pub(super) fn download(&self, event: impl FnOnce() -> super::acquisition::DownloadEvent) {
        self.emit(|| OperationEvent::Download(event()));
    }

    pub(super) fn selection(&self, document: &crate::store::PreparationDocument) {
        self.emit(|| OperationEvent::Selection {
            reference_time: document.reference_time.clone(),
            time_zone: document.time_zone.clone(),
            scenario_ids: document
                .scenarios
                .iter()
                .map(|item| item.id.clone())
                .collect(),
        });
    }

    fn run_engine(
        &self,
        plan: &EnginePlan,
        scenario: Option<&str>,
    ) -> Result<ProcessOutcome, crate::model::ModelError> {
        let Some(observer) = &self.observer else {
            return run_engine(plan, &self.cancelled, None);
        };
        let mut log = |stream, bytes: &[u8]| {
            (observer.0)(OperationEvent::EngineOutput {
                scenario: scenario.map(str::to_owned),
                stream: match stream {
                    EngineStream::Stdout => OperationLogStream::Stdout,
                    EngineStream::Stderr => OperationLogStream::Stderr,
                },
                bytes: bytes.to_vec(),
            });
        };
        let result = run_engine(plan, &self.cancelled, Some(&mut log));
        (observer.0)(OperationEvent::EngineFinished {
            scenario: scenario.map(str::to_owned),
        });
        result
    }
}

#[derive(Clone, Debug)]
pub struct PreparationRequest {
    pub workspace: PathBuf,
    pub invocation_dir: PathBuf,
    pub request_file: PathBuf,
    pub output: PathBuf,
}
#[derive(Clone, Debug, Serialize)]
pub struct PreparationReport {
    pub prepared: PathBuf,
    pub manifest_sha256: String,
    pub scenario_ids: Vec<String>,
    pub artifacts: Vec<PathBuf>,
}
#[derive(Clone, Debug)]
pub struct ExecutionRequest {
    pub workspace: PathBuf,
    pub invocation_dir: PathBuf,
    pub prepared: PathBuf,
}
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BatchStatus {
    Completed,
    Failed,
}
#[derive(Clone, Debug, Serialize)]
pub struct ScenarioExecution {
    pub id: String,
    pub status: BatchStatus,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub logs: Vec<PathBuf>,
    pub results: Vec<PathBuf>,
    pub error: Option<ScenarioFailure>,
}
#[derive(Clone, Debug, Serialize)]
pub struct ExecutionReport {
    pub run_root: PathBuf,
    pub run_artifact: PathBuf,
    pub run_id: String,
    pub status: BatchStatus,
    pub scenarios: Vec<ScenarioExecution>,
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publication_warning: Option<String>,
}
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OperationError {
    Cancelled {
        message: String,
    },
    BatchFailed {
        report: Box<ExecutionReport>,
    },
    InvalidRequest {
        field: String,
        message: String,
    },
    InvalidPrepared {
        path: PathBuf,
        message: String,
    },
    Busy {
        workspace: PathBuf,
    },
    Source {
        path: PathBuf,
        message: String,
    },
    Store {
        run_root: PathBuf,
        message: String,
    },
    Model {
        scenario: String,
        stage: String,
        message: String,
        log_paths: Vec<PathBuf>,
    },
}
impl std::fmt::Display for OperationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for OperationError {}

use crate::store::ExecutionRecipe;

fn resolved(invocation: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        invocation.join(path)
    }
}
fn now(recipe: &ExecutionRecipe) -> String {
    let zone = recipe
        .document
        .time_zone
        .parse::<chrono_tz::Tz>()
        .unwrap_or(chrono_tz::UTC);
    chrono::Utc::now()
        .with_timezone(&zone)
        .format("%Y-%m-%dT%H:%M:%S")
        .to_string()
}
fn store_error(root: &Path, message: impl ToString) -> OperationError {
    OperationError::Store {
        run_root: root.to_path_buf(),
        message: message.to_string(),
    }
}
fn validate_recipe(
    root: &Path,
    recipe: &ExecutionRecipe,
    scenarios: &[ScenarioRecord],
) -> Result<crate::store::PreparationDocument, String> {
    use crate::store::{ObservationSelection, ObservationStore};
    for (id, child) in &recipe.scenario_inputs {
        if !recipe.document.scenarios.iter().any(|s| s.id == *id)
            || !child.scenario_inputs.is_empty()
            || child.document.scenarios.len() != 1
            || child.document.scenarios[0].id != *id
        {
            return Err("invalid scenario-specific input membership".into());
        }
        validate_recipe(
            &root.join("scenario-inputs").join(id),
            child,
            &[scenario_record(id.clone())],
        )?;
    }
    if recipe.observation_registry_id.is_none() && !recipe.scenario_inputs.is_empty() {
        if recipe.scenario_inputs.len() != scenarios.len()
            || recipe.document.scenarios.len() != scenarios.len()
            || scenarios
                .iter()
                .any(|s| !recipe.scenario_inputs.contains_key(&s.id))
        {
            return Err("scenario-specific recipe membership differs".into());
        }
        for child in recipe.scenario_inputs.values() {
            if child.historical_count != recipe.historical_count
                || child.forecast_count != recipe.forecast_count
                || child.document.time_zone != recipe.document.time_zone
            {
                return Err("scenario interval differs from experiment".into());
            }
        }
        return Ok(recipe.document.clone());
    }
    if recipe.historical_count == 0 || recipe.omp_threads == 0 {
        return Err("invalid prepared timing or thread count".into());
    }
    let count = recipe
        .historical_count
        .checked_add(recipe.forecast_count)
        .ok_or("timeline overflow")?;
    let document = recipe.document.clone();
    let selected_series = recipe.selected_series.clone();
    let selected_stations = recipe.selected_stations.clone();
    let replacement_values = recipe.replacement_values.clone();
    if recipe.workspace_scenarios.is_none() {
        let mut retained = super::request::parse_request(
            fs::read(root.join("request.toml")).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?
        .document;
        retained.observed.path = document.observed.path.clone();
        retained.observed.revision = document.observed.revision;
        retained.geometry.mini_gtp = document.geometry.mini_gtp.clone();
        retained.engine.executable = document.engine.executable.clone();
        retained.engine.input_dir = document.engine.input_dir.clone();
        retained.forecasts.catalog = document.forecasts.catalog.clone();
        if let (Some(requested), Some(resolved)) = (&mut retained.forcing, &document.forcing) {
            requested.reservoir_schedules = resolved.reservoir_schedules.clone();
            requested.wind_observations = resolved.wind_observations.clone();
        }
        if let (Some(requested), Some(resolved)) =
            (&mut retained.calibration, &document.calibration)
        {
            requested.soil = resolved.soil.clone();
        }
        if let (Some(requested), Some(resolved)) = (&mut retained.hot_start, &document.hot_start) {
            requested.use_bundle = resolved.use_bundle.clone();
        }
        if serde_json::to_value(&retained).map_err(|error| error.to_string())?
            != serde_json::to_value(&document).map_err(|error| error.to_string())?
        {
            return Err("recipe differs from retained request".into());
        }
    }
    for name in crate::model::definition(&document.engine.definition)?
        .selected_inputs(&root.join("baseline/Input"))?
    {
        let path = Path::new("baseline/Input").join(name);
        if !root.join(&path).is_file() {
            return Err(format!("missing selected engine input {}", path.display()));
        }
    }
    super::additional::check_engine(&document, &root.join(crate::store::PREPARED_ENGINE))?;
    if document.step_seconds != 3600
        || document.engine.omp_threads != recipe.omp_threads
        || document.levels.station_ids != recipe.selected_station_ids
        || document.scenarios.len() != scenarios.len()
        || document
            .scenarios
            .iter()
            .zip(scenarios)
            .any(|(a, b)| a.id != b.id)
    {
        return Err("recipe and scenario membership disagree".into());
    }
    if let Some(inputs) = &recipe.workspace_scenarios {
        if inputs.len() != document.scenarios.len() {
            return Err("invalid prepared scenario values".into());
        }
        let mut earlier = std::collections::HashSet::new();
        for (scenario, input) in document.scenarios.iter().zip(inputs) {
            if !super::series::valid_id(&scenario.id) || !earlier.insert(scenario.id.clone()) {
                return Err("invalid or duplicate scenario ID".into());
            }
            if let Some(base) = &input.base
                && (base == &scenario.id || !earlier.contains(base))
            {
                return Err("scenario base must name an earlier scenario".into());
            }
            if let Some(asset) = &scenario.asset_id {
                let catalog = crate::store::ForecastCatalog::open_read_only(
                    root,
                    Path::new("sources/forecasts/registry.sqlite"),
                )
                .map_err(|e| e.to_string())?;
                let path = catalog.native_path(asset).map_err(|e| e.to_string())?;
                if asset.is_empty()
                    || !asset
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                    || !root.join(path).is_file()
                {
                    return Err("invalid frozen forecast selection".into());
                }
            } else if input.forecast.is_some() && input.base.is_none() {
                return Err("missing frozen base forecast".into());
            }
            if scenario.base != input.base || scenario.edits != input.edits {
                return Err("scenario recipe values disagree".into());
            }
            for edit in &input.edits {
                edit.validate().map_err(|e| e.to_string())?;
            }
        }
    } else {
        return Err("missing scenario recipe".into());
    }
    let mut seen = std::collections::HashSet::new();
    if recipe
        .selected_station_ids
        .iter()
        .any(|id| id.is_empty() || !seen.insert(id))
    {
        return Err("invalid selected stations".into());
    }
    let first = read_basin_forcing(&root.join("forcing").join(format!("{}.nc", scenarios[0].id)))
        .map_err(|e| e.to_string())?;
    if first.timeline.bounds.len() != count || first.timeline.time_zone != document.time_zone {
        return Err("forcing timeline differs from recipe".into());
    }
    let path = root.join("forcing/additional.toml");
    if document
        .forcing
        .as_ref()
        .is_some_and(|doc| !doc.mappings.is_empty())
    {
        let prepared: crate::store::PreparedAdditionalForcing = crate::store::read_draft(&path)?;
        prepared.validate().map_err(|e| e.to_string())?;
        if prepared.timeline != first.timeline {
            return Err("additional forcing timeline differs from rainfall".into());
        }
    } else if path.exists() {
        return Err("additional forcing has no recipe selection".into());
    }
    let validated = super::request::validate_document(document.clone(), Vec::new())
        .map_err(|error| error.to_string())?;
    let mut expected = validated.historical;
    if recipe.historical_count != expected.bounds.len()
        || recipe.forecast_count != validated.forecast.bounds.len()
    {
        return Err("forcing counts differ from recipe".into());
    }
    expected.bounds.extend(validated.forecast.bounds);
    if first.timeline != expected {
        return Err("forcing interval labels disagree with recipe".into());
    }
    for scenario in scenarios {
        let forcing = read_basin_forcing(&root.join("forcing").join(format!("{}.nc", scenario.id)))
            .map_err(|e| e.to_string())?;
        if forcing.timeline != first.timeline
            || forcing
                .values
                .iter()
                .zip(&forcing.valid)
                .any(|(value, valid)| !valid || !value.is_finite() || *value < 0.0)
        {
            return Err(format!("scenario {} forcing mismatch", scenario.id));
        }
    }
    let mut historical = first.timeline.clone();
    historical.bounds.truncate(recipe.historical_count);
    let selection = ObservationSelection {
        provider_codes: document.observed.provider_codes.clone(),
        station_ids: document.observed.station_ids.clone(),
    };
    let observation_path = if root.join("sources/observations.sqlite").is_file() {
        root.join("sources/observations.sqlite")
    } else if document.observed.path.ends_with("assets/registry.sqlite") {
        root.ancestors()
            .find(|p| p.join("assets/registry.sqlite").is_file())
            .map(|p| p.join("assets/registry.sqlite"))
            .unwrap_or_else(|| document.observed.path.clone())
    } else {
        document.observed.path.clone()
    };
    let observations = match document.observed.revision {
        Some(revision) => ObservationStore::open_revision(&observation_path, revision),
        None => ObservationStore::open_read_only(&observation_path),
    }
    .map_err(|e| e.to_string())?;
    if let Some(identity) = &recipe.observation_registry_id
        && observations.registry_id().map_err(|e| e.to_string())? != *identity
    {
        return Err("observation registry identity differs from pinned inputs".into());
    }
    let extra_stations = super::additional::extra_stations(&observations, &document)?;
    let (inputs, offsets) = if selection.provider_codes.is_empty()
        && selection.station_ids.is_empty()
        && extra_stations.is_empty()
        && matches!(
            document.observed.historical_rainfall,
            super::HistoricalRainfall::Imerg { .. }
        ) {
        (crate::store::ObservationInputs::default(), Vec::new())
    } else {
        observations
            .read_selection_with_stations(&selection, &first.timeline, &[], &extra_stations)
            .map_err(|e| e.to_string())?
    };

    if selected_series
        .iter()
        .any(|chosen| !inputs.series.contains(chosen))
        || inputs.stations != selected_stations
    {
        return Err("observation records disagree with recipe".into());
    }
    let replacements = replacement_values;
    for replacement in &replacements {
        crate::store::validate_replacement(replacement).map_err(|e| e.to_string())?;
    }
    if offsets != recipe.offsets
        || offsets
            .iter()
            .any(|offset| !first.basins.mini_ids.contains(&offset.mini_id))
    {
        return Err("station offset records disagree with snapshot".into());
    }
    Ok(document)
}

fn prepare_worker(
    snapshot: &Path,
    root: &Path,
    scenario: &str,
    recipe: &ExecutionRecipe,
) -> Result<EnginePlan, String> {
    let files = crate::model::definition(&recipe.document.engine.definition)?;
    let worker = root.join(".engine").join(scenario);
    fs::create_dir_all(&worker).map_err(|e| e.to_string())?;
    let input = worker.join("input");
    stage_working_inputs(&snapshot.join("baseline/Input"), &input)?;
    let forcing = read_basin_forcing(&snapshot.join("forcing").join(format!("{scenario}.nc")))
        .map_err(|e| e.to_string())?;
    let total = recipe
        .historical_count
        .checked_add(recipe.forecast_count)
        .ok_or("invalid counts")?;
    if forcing.timeline.bounds.len() != total || total == 0 {
        return Err("forcing timeline mismatch".into());
    }
    write_rainfall(&input.join(&files.rainfall), &forcing)?;
    write_metadata(
        files,
        &input,
        forcing.timeline.bounds[0].end,
        total,
        &forcing.basins,
    )?;
    let additional = snapshot.join("forcing/additional.toml");
    if additional.is_file() {
        let selected: crate::store::PreparedAdditionalForcing =
            crate::store::read_draft(&additional)?;
        crate::model::write_additional_forcing(files, &input, &selected)?;
    }
    crate::model::configure_run(
        files,
        &input,
        recipe.omp_threads,
        recipe.document.routing,
        hot_save_time(&recipe.document)?,
    )?;
    fs::create_dir_all(worker.join("hotstart")).map_err(|e| e.to_string())?;
    Ok(EnginePlan {
        definition: files.clone(),
        executable: snapshot.join(crate::store::PREPARED_ENGINE),
        cwd: worker.clone(),
        input,
        output: worker.join("output"),
        logs: worker.join("logs"),
        omp_threads: recipe.omp_threads,
        time_zone: recipe.document.time_zone.clone(),
    })
}

fn hot_save_time(
    document: &crate::store::PreparationDocument,
) -> Result<Option<chrono::NaiveDateTime>, String> {
    document
        .hot_start
        .as_ref()
        .and_then(|s| s.save_at.as_deref())
        .map(|at| super::request::timestamp("hot_start.save_at", at).map_err(|e| e.to_string()))
        .transpose()
}

fn scenario_record(id: String) -> ScenarioRecord {
    ScenarioRecord {
        id,
        state: "pending".into(),
        started_at: None,
        finished_at: None,
        exit_code: None,
        signal: None,
        error: None,
        stdout: None,
        stderr: None,
        simulation_result: None,
    }
}

pub fn execute_prepared(request: ExecutionRequest) -> Result<ExecutionReport, OperationError> {
    execute_prepared_controlled(request, &OperationControl::default())
}

pub fn execute_prepared_controlled(
    request: ExecutionRequest,
    control: &OperationControl,
) -> Result<ExecutionReport, OperationError> {
    control.check()?;
    control.set_progress(OperationStage::Preparation, None, None);
    let workspace = resolved(&request.invocation_dir, &request.workspace)
        .canonicalize()
        .map_err(|e| OperationError::Source {
            path: request.workspace.clone(),
            message: e.to_string(),
        })?;
    let prepared = resolved(&request.invocation_dir, &request.prepared)
        .canonicalize()
        .map_err(|e| OperationError::InvalidPrepared {
            path: request.prepared.clone(),
            message: e.to_string(),
        })?;
    let lock = lock_workspace(&workspace)?;
    execute_locked(&workspace, &prepared, control, &lock, false)
}

pub(super) fn lock_workspace(workspace: &Path) -> Result<std::fs::File, OperationError> {
    let lock = lock_workspace_job(workspace)?;
    recover_run_cache(workspace).map_err(|error| store_error(workspace, error))?;
    Ok(lock)
}

pub(super) fn lock_workspace_job(workspace: &Path) -> Result<std::fs::File, OperationError> {
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(workspace.join(".operation.lock"))
        .map_err(|e| store_error(workspace, e))?;
    lock.try_lock().map_err(|e| match e {
        std::fs::TryLockError::WouldBlock => OperationError::Busy {
            workspace: workspace.to_path_buf(),
        },
        std::fs::TryLockError::Error(e) => store_error(workspace, e),
    })?;
    crate::store::recover_history(workspace).map_err(|e| store_error(workspace, e))?;
    Ok(lock)
}

pub(super) fn run_preparation_locked(
    control: &OperationControl,
    workspace: &Path,
    _lock: &std::fs::File,
    reference: (chrono::NaiveDateTime, &str),
    prepare: impl FnOnce(&Path, PathBuf, &OperationControl) -> Result<PreparationReport, OperationError>,
) -> Result<ExecutionReport, OperationError> {
    run_attempt(workspace, control, reference, |run_root, attempt| {
        let prepared = run_root.join("preparation");
        let report = prepare(workspace, prepared, control)?;
        let admitted = admit_preparation(&report.prepared)?;
        let staged = crate::store::stage_preparation(
            workspace,
            &report.prepared,
            &attempt.attempt_id,
            false,
            &admitted.manifest,
            &admitted.identity,
        )
        .map_err(|error| store_error(workspace, error))?;
        let admitted = validate_staged_preparation(staged.path(), admitted)?;
        control.check()?;
        let frozen = staged
            .publish()
            .map_err(|error| store_error(workspace, error))?;
        execute_in_stage(&frozen, run_root, attempt, control, admitted)
    })
}

pub(super) fn run_captured_locked(
    control: &OperationControl,
    workspace: &Path,
    engine: &Path,
    reference: chrono::NaiveDateTime,
    time_zone: &str,
    capture: impl FnOnce(&Path, PathBuf, &OperationControl) -> Result<PreparationReport, OperationError>,
) -> Result<ExecutionReport, OperationError> {
    run_attempt(
        workspace,
        control,
        (reference, time_zone),
        |run_root, attempt| {
            let base = workspace.join("work");
            fs::create_dir_all(&base).map_err(|e| store_error(&base, e))?;
            let staged = base.join(format!(".{}", attempt.attempt_id));
            let report = capture(workspace, staged, control)?;
            let frozen = crate::store::publish_captured_input_set(
                workspace,
                &report.prepared,
                &attempt.attempt_id,
                false,
            )
            .map_err(|e| store_error(workspace, e))?;
            let metadata: crate::store::InputSetManifest =
                crate::store::read_input_set(&frozen).map_err(|e| store_error(&frozen, e))?;
            attempt.operation = Some(operation_from_inputs(&metadata));
            write_run_journal(run_root, attempt).map_err(|e| store_error(run_root, e))?;
            let materialized = super::input_sets::materialize_captured(
                workspace,
                &frozen,
                engine,
                run_root.join("preparation"),
                control,
            )?;
            let admitted = admit_preparation(&materialized.prepared)?;
            execute_in_stage(&materialized.prepared, run_root, attempt, control, admitted)
        },
    )
}
fn operation_from_inputs(
    inputs: &crate::store::InputSetManifest,
) -> crate::store::OperationManifest {
    let ids = inputs
        .recipe
        .document
        .scenarios
        .iter()
        .map(|s| scenario_record(s.id.clone()))
        .collect();
    crate::store::OperationManifest {
        preparation_sha256: None,
        state: "captured".into(),
        recipe: inputs.recipe.clone(),
        inputs: inputs.files.clone(),
        scenarios: ids,
        created_at: inputs.created_at.clone(),
        finished_at: None,
        error: None,
    }
}

pub(super) fn execute_locked(
    workspace: &Path,
    prepared: &Path,
    control: &OperationControl,
    _lock: &std::fs::File,
    _temporary_preparation: bool,
) -> Result<ExecutionReport, OperationError> {
    if !super::observation_assets(workspace).exists() {
        let manifest = read_operation_manifest(prepared).map_err(|message| {
            OperationError::InvalidPrepared {
                path: prepared.to_path_buf(),
                message,
            }
        })?;
        let recipe = manifest.recipe;
        let zone: chrono_tz::Tz = recipe
            .document
            .time_zone
            .as_str()
            .parse()
            .map_err(|error| store_error(prepared, error))?;
        super::workspace::initialize_assets(workspace, zone)
            .map_err(|error| store_error(workspace, error))?;
    }
    let admitted = admit_preparation(prepared)?;
    let reference = admitted
        .recipe
        .document
        .reference_time
        .as_str()
        .parse::<chrono::NaiveDateTime>()
        .map_err(|e| store_error(prepared, e))?;
    let zone = admitted.recipe.document.time_zone.as_str().to_owned();
    run_attempt(
        workspace,
        control,
        (reference, &zone),
        |run_root, attempt| {
            let staged = crate::store::stage_preparation(
                workspace,
                prepared,
                &attempt.attempt_id,
                true,
                &admitted.manifest,
                &admitted.identity,
            )
            .map_err(|error| store_error(workspace, error))?;
            let admitted = validate_staged_preparation(staged.path(), admitted)?;
            control.check()?;
            let frozen = staged
                .publish()
                .map_err(|error| store_error(workspace, error))?;
            execute_in_stage(&frozen, run_root, attempt, control, admitted)
        },
    )
}

fn run_attempt(
    workspace: &Path,
    control: &OperationControl,
    reference: (chrono::NaiveDateTime, &str),
    execute: impl FnOnce(&Path, &mut RunAttemptManifest) -> Result<ExecutionReport, OperationError>,
) -> Result<ExecutionReport, OperationError> {
    control.check()?;
    crate::store::validate_cache_replacement(workspace, control.replacement.as_ref())
        .map_err(|error| store_error(workspace, error))?;
    use chrono::{Offset, TimeZone};
    let (reference, zone) = reference;
    let zone: chrono_tz::Tz = zone.parse().map_err(|e| store_error(workspace, e))?;
    let zoned = zone
        .from_local_datetime(&reference)
        .single()
        .ok_or_else(|| store_error(workspace, "ambiguous/nonexistent run reference"))?;
    let id = crate::store::allocate_run_id(workspace, reference, zone.name())
        .map_err(|e| store_error(workspace, e))?;
    let run_root =
        crate::store::new_run_stage_for(workspace, &id).map_err(|e| store_error(workspace, e))?;
    let mut attempt = RunAttemptManifest::new(
        run_stage_id(&run_root)
            .map_err(|error| store_error(&run_root, error))?
            .into(),
    );
    attempt.reference_time = Some(zoned.to_rfc3339());
    attempt.time_zone = Some(zone.name().into());
    attempt.utc_offset_seconds = Some(zoned.offset().fix().local_minus_utc());
    write_run_journal(&run_root, &attempt).map_err(|error| store_error(&run_root, error))?;
    control.set_progress(OperationStage::Preparation, None, Some(run_root.clone()));
    let result = execute(&run_root, &mut attempt);
    let cleanup = (|| {
        let materialized = workspace
            .join("work")
            .join(format!(".inputs-{}", attempt.attempt_id));
        if materialized.exists() {
            fs::remove_dir_all(&materialized).map_err(|error| store_error(&materialized, error))?;
        }
        Ok(())
    })();
    let result = result.and_then(|report| cleanup.map(|()| report));

    let result = result.and_then(|report| {
        control.check()?;
        attempt.finish("completed", None);
        write_run_journal(&run_root, &attempt).map_err(|error| store_error(&run_root, error))?;
        let published = publish_run_checked(
            workspace,
            &run_root,
            control.replacement.as_ref(),
            |commit| {
                let mut committed = control
                    .committed
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                control.check().map_err(|error| error.to_string())?;
                commit()?;
                *committed = true;
                Ok(())
            },
        )
        .map_err(|error| store_error(&run_root, error))?;
        let destination = published.root;
        let mut report = report;
        report.publication_warning = published.recovery_warning;
        fn relocate(path: &mut PathBuf, old: &Path, new: &Path) {
            if let Ok(relative) = path.strip_prefix(old) {
                *path = new.join(relative);
            }
        }
        report.run_artifact = workspace
            .join("runs")
            .join(format!("{}.toml", attempt.attempt_id));
        relocate(&mut report.run_root, &run_root, &destination);
        for scenario in &mut report.scenarios {
            for path in scenario.logs.iter_mut().chain(&mut scenario.results) {
                relocate(path, &run_root, &destination);
            }
        }
        Ok(report)
    });
    let mut committed = control
        .committed
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let cancelled = control.is_cancelled();
    *committed = true;
    drop(committed);
    match result {
        Ok(report) => Ok(report),
        Err(mut error) => {
            if cancelled && !matches!(error, OperationError::BatchFailed { .. }) {
                error = OperationError::Cancelled {
                    message: "operation cancelled".into(),
                };
            }
            let message = match &error {
                OperationError::BatchFailed { report } => report.error.clone(),
                _ => Some(error.to_string()),
            };
            let message = if cancelled {
                Some("operation cancelled".into())
            } else {
                message
            };
            let state = if cancelled { "cancelled" } else { "failed" };
            attempt.finish(state, message.clone());
            if let Some(operation) = &mut attempt.operation {
                operation.state = state.into();
                operation
                    .finished_at
                    .get_or_insert_with(|| chrono::Utc::now().to_rfc3339());
                operation.error = message;
            }
            attempt.diagnostics = collect_run_diagnostics(&run_root);
            write_run_journal(&run_root, &attempt)
                .map_err(|error| store_error(&run_root, error))?;
            let archive = write_run_attempt(workspace, &attempt)
                .map_err(|error| store_error(&run_root, error))?;
            fs::remove_dir_all(&run_root).map_err(|error| store_error(&run_root, error))?;
            if let OperationError::BatchFailed { report } = &mut error {
                report.run_root = archive.parent().unwrap_or(workspace).to_path_buf();
                report.run_artifact = archive.clone();
                for item in &mut report.scenarios {
                    item.logs.clear();
                    item.results.clear();
                }
            }
            Err(error)
        }
    }
}

struct PreparedAdmission {
    manifest: crate::store::OperationManifest,
    identity: (String, u64),
    recipe: ExecutionRecipe,
    document: crate::store::PreparationDocument,
}

fn admit_preparation(prepared: &Path) -> Result<PreparedAdmission, OperationError> {
    let invalid = |message| OperationError::InvalidPrepared {
        path: prepared.to_path_buf(),
        message,
    };
    let identity = digest_file(&prepared.join("manifest.toml")).map_err(invalid)?;
    let manifest = read_operation_manifest(prepared).map_err(invalid)?;
    let recipe = manifest.recipe.clone();
    let document = validate_recipe(prepared, &recipe, &manifest.scenarios).map_err(invalid)?;
    if digest_file(&prepared.join("manifest.toml")).map_err(invalid)? != identity {
        return Err(invalid(
            "prepared manifest changed during validation".into(),
        ));
    }
    Ok(PreparedAdmission {
        manifest,
        identity,
        recipe,
        document,
    })
}

fn validate_staged_preparation(
    root: &Path,
    mut admitted: PreparedAdmission,
) -> Result<PreparedAdmission, OperationError> {
    admitted.document = validate_recipe(root, &admitted.recipe, &admitted.manifest.scenarios)
        .map_err(|message| OperationError::InvalidPrepared {
            path: root.into(),
            message,
        })?;
    if digest_file(&root.join("manifest.toml")).map_err(|error| store_error(root, error))?
        != admitted.identity
    {
        return Err(store_error(
            root,
            "prepared manifest changed during staged validation",
        ));
    }
    Ok(admitted)
}

fn execute_in_stage(
    prepared: &Path,
    run_root: &Path,
    attempt: &mut RunAttemptManifest,
    control: &OperationControl,
    admitted: PreparedAdmission,
) -> Result<ExecutionReport, OperationError> {
    control.check()?;
    let PreparedAdmission {
        mut manifest,
        identity: manifest_identity,
        mut recipe,
        document,
    } = admitted;
    let captured: crate::store::InputSetManifest =
        crate::store::read_input_set(prepared).map_err(|error| store_error(prepared, error))?;
    recipe.registered_inputs = captured.objects.clone();
    manifest.recipe = recipe.clone();
    control.selection(&document);
    manifest.preparation_sha256 = Some(manifest_identity.0.clone());
    manifest.state = "running".into();
    manifest.created_at = now(&recipe);
    manifest.finished_at = None;
    attempt.state = "running".into();
    attempt.operation = Some(manifest.clone());
    write_run_journal(run_root, attempt).map_err(|error| store_error(run_root, error))?;

    let snapshot = prepared.to_path_buf();
    control.check()?;
    if digest_file(&snapshot.join("manifest.toml")).map_err(|error| store_error(run_root, error))?
        != manifest_identity
    {
        return Err(store_error(
            run_root,
            "prepared manifest changed while freezing",
        ));
    }
    manifest.scenarios =
        execute_scenarios(run_root, &snapshot, &recipe, &manifest.scenarios, control);
    control.set_progress(
        OperationStage::Finalization,
        None,
        Some(run_root.to_path_buf()),
    );
    let cancelled = control.is_cancelled();
    let complete = manifest
        .scenarios
        .iter()
        .all(|item| item.state == "completed");
    manifest.state = if cancelled {
        "cancelled"
    } else if complete {
        "completed"
    } else {
        "failed"
    }
    .into();
    manifest.finished_at = Some(now(&recipe));
    manifest.error = if cancelled {
        Some("operation cancelled".into())
    } else if !complete {
        Some("one or more scenarios failed".into())
    } else {
        None
    };
    attempt.operation = Some(manifest.clone());
    attempt.diagnostics = collect_run_diagnostics(run_root);
    write_run_journal(run_root, attempt).map_err(|error| store_error(run_root, error))?;
    if complete && !cancelled {
        super::rainfall::stage(run_root, &snapshot, &recipe, &manifest.inputs, control)
            .map_err(|error| store_error(run_root, error))?;
        crate::store::clean_materialized_inputs(&snapshot)
            .map_err(|error| store_error(run_root, error))?;
        let workers = run_root.join(".engine");
        if workers.exists() {
            fs::remove_dir_all(&workers).map_err(|error| store_error(&workers, error))?;
        }
        let input_set: crate::store::InputSetManifest =
            crate::store::read_draft(&snapshot.join("input-set.toml"))
                .map_err(|error| store_error(&snapshot, error))?;
        manifest.inputs = input_set.files;
        manifest.recipe.registered_inputs = input_set.objects;
        attempt.operation = Some(manifest.clone());
        write_run_journal(run_root, attempt).map_err(|error| store_error(run_root, error))?;
        write_run_manifest(run_root, &manifest).map_err(|error| store_error(run_root, error))?;
        if snapshot.starts_with(run_root)
            || snapshot
                .parent()
                .is_some_and(|p| p == run_root.parent().unwrap_or(run_root))
        {
            fs::remove_dir_all(&snapshot).map_err(|e| store_error(&snapshot, e))?;
        }
    }

    let scenarios = manifest
        .scenarios
        .iter()
        .map(|record| ScenarioExecution {
            id: record.id.clone(),
            status: if record.state == "completed" {
                BatchStatus::Completed
            } else {
                BatchStatus::Failed
            },
            exit_code: record.exit_code,
            signal: record.signal,
            logs: [record.stdout.as_ref(), record.stderr.as_ref()]
                .into_iter()
                .flatten()
                .map(|p| run_root.join(p))
                .collect(),
            results: [record.simulation_result.as_ref()]
                .into_iter()
                .flatten()
                .map(|p| run_root.join(p))
                .chain(
                    (record.state == "completed")
                        .then(|| run_root.join(&record.id).join(FLOOD_SOURCE_FILE))
                        .filter(|path| path.is_file()),
                )
                .chain(
                    (record.state == "completed")
                        .then(|| run_root.join(&record.id).join("state.toml"))
                        .filter(|path| path.is_file()),
                )
                .collect(),
            error: record.error.clone(),
        })
        .collect();
    let report = ExecutionReport {
        run_artifact: run_root.join("manifest.toml"),
        run_id: attempt.attempt_id.clone(),
        run_root: run_root.to_path_buf(),
        status: if complete && !cancelled {
            BatchStatus::Completed
        } else {
            BatchStatus::Failed
        },
        scenarios,
        error: manifest.error.clone(),
        publication_warning: None,
    };
    if cancelled || !complete {
        Err(OperationError::BatchFailed {
            report: Box::new(report),
        })
    } else {
        Ok(report)
    }
}

fn execute_scenarios(
    root: &Path,
    snapshot: &Path,
    recipe: &ExecutionRecipe,
    requested: &[ScenarioRecord],
    control: &OperationControl,
) -> Vec<ScenarioRecord> {
    control.set_progress(OperationStage::Scenarios, None, Some(root.to_path_buf()));
    for item in requested {
        control.scenario_state(&item.id, "pending");
    }
    std::thread::scope(|scope| {
        let handles: Vec<_> = requested
            .iter()
            .map(|item| {
                scope.spawn(move || run_scenario(root, snapshot, recipe, &item.id, control))
            })
            .collect();
        handles
            .into_iter()
            .zip(requested)
            .map(|(handle, item)| match handle.join() {
                Ok(record) => record,
                Err(_) => {
                    control.scenario_state(&item.id, "failed");
                    let mut record = scenario_record(item.id.clone());
                    record.state = "failed".into();
                    record.error = Some(ScenarioFailure {
                        stage: "worker".into(),
                        message: "scenario worker panicked".into(),
                        log_paths: Vec::new(),
                    });
                    record.finished_at = Some(now(recipe));
                    record
                }
            })
            .collect()
    })
}

fn run_scenario(
    root: &Path,
    snapshot: &Path,
    recipe: &ExecutionRecipe,
    id: &str,
    control: &OperationControl,
) -> ScenarioRecord {
    let source = recipe.scenario_source(snapshot, id);
    let recipe = recipe.for_scenario(id);
    let snapshot = source.as_path();
    control.scenario_state(id, "running");
    let mut record = scenario_record(id.into());
    record.state = "running".into();
    record.started_at = Some(now(recipe));
    let result = (|| -> Result<(), String> {
        control.check().map_err(|e| e.to_string())?;
        let plan = prepare_worker(snapshot, root, id, recipe)?;
        control.check().map_err(|e| e.to_string())?;
        record.stdout = Some(Path::new(id).join("stdout.log"));
        record.stderr = Some(Path::new(id).join("stderr.log"));
        let result_dir = root.join(id);
        fs::create_dir_all(&result_dir).map_err(|error| error.to_string())?;
        let outcome = control.run_engine(&plan, Some(id));
        for name in ["stdout.log", "stderr.log", "execution.toml"] {
            let source = plan.logs.join(name);
            if source.is_file() {
                fs::copy(source, result_dir.join(name)).map_err(|error| error.to_string())?;
            }
        }
        for name in &plan.definition.diagnostics {
            let source = plan.output.join(name);
            if source.is_file() {
                fs::copy(source, result_dir.join(name)).map_err(|e| e.to_string())?;
            }
        }
        let outcome = outcome?;
        record.exit_code = outcome.exit_code;
        record.signal = outcome.signal;
        if let Some(error) = outcome.error {
            return Err(error.to_string());
        }
        control.check().map_err(|e| e.to_string())?;
        let mut forcing = read_basin_forcing(&snapshot.join("forcing").join(format!("{id}.nc")))
            .map_err(|e| e.to_string())?;
        if let Some(at) = hot_save_time(&recipe.document)? {
            let state = plan.cwd.join("state");
            crate::model::package_hot_start(
                &plan.definition,
                &plan.cwd.join("hotstart"),
                &state,
                at,
                forcing.basins.mini_ids.len(),
            )?;
            crate::store::write_draft(
                &state.join("state.toml"),
                &crate::store::HotStartManifest {
                    saved_at: at,
                    time_zone: forcing.timeline.time_zone.clone(),
                    scenario: id.into(),
                    engine_sha256: digest_file(&plan.executable)?.0,
                    geometry_sha256: digest_file(&plan.input.join(&plan.definition.geometry))?.0,
                    soil_sha256: digest_file(&plan.input.join(&plan.definition.soil))?.0,
                    files: crate::store::collect_inputs(&state)?,
                },
            )?;
        }
        for name in plan.definition.captured_inputs() {
            let path = plan.input.join(name);
            if path.is_file() {
                crate::store::copy_staged_tree(&path, &result_dir.join(name))?;
            }
        }
        let mut hashes = String::new();
        for path in [
            plan.input.join(&plan.definition.controls),
            plan.input.join(&plan.definition.rainfall),
            plan.input.join(&plan.definition.geometry),
            snapshot.join(crate::store::PREPARED_ENGINE),
        ] {
            hashes.push_str(&digest_file(&path)?.0);
        }
        use sha2::{Digest, Sha256};
        let snapshot_hash = format!("{:x}", Sha256::digest(hashes.as_bytes()));
        let mut processing = serde_json::Map::new();
        if recipe.forecast_count > 0 {
            processing.insert(
                "reference_time".into(),
                forcing.timeline.bounds[recipe.historical_count - 1]
                    .end
                    .format("%Y-%m-%dT%H:%M:%S")
                    .to_string()
                    .into(),
            );
        }
        processing.insert(
            "engine_sha256".into(),
            digest_file(&snapshot.join(crate::store::PREPARED_ENGINE))?
                .0
                .into(),
        );
        processing.insert("snapshot_sha256".into(), snapshot_hash.into());
        processing.insert(
            "engine_protocol_source_commit".into(),
            plan.definition.source_commit.clone().into(),
        );
        if snapshot.join("forcing/additional.toml").is_file()
            || recipe.document.calibration.is_some()
        {
            let mut selected = serde_json::Map::new();
            for name in [
                plan.definition.boundaries.as_str(),
                &plan.definition.wind,
                &plan.definition.geometry,
                &plan.definition.soil,
            ] {
                let path = plan.input.join(name);
                if path.is_file() {
                    selected.insert(name.into(), digest_file(&path)?.0.into());
                }
            }
            processing.insert("engine_input_sha256".into(), selected.into());
        }
        forcing.provenance.processing = processing.into();
        let mut segments = vec![0; recipe.historical_count];
        segments.extend(vec![1; recipe.forecast_count]);
        let basin = decode_outputs(&plan.definition, &plan.output, forcing, segments)?;
        crate::store::write_result_series(&result_dir.join("simulation.nc"), &basin)
            .map_err(|e| e.to_string())?;
        crate::store::read_result_series(&result_dir.join("simulation.nc"))
            .map_err(|e| e.to_string())?;
        let flood =
            capture_flood_source(&plan, id, &basin, recipe.historical_count).and_then(|source| {
                crate::store::write_flood_source(&result_dir.join(FLOOD_SOURCE_FILE), &source)
                    .map_err(|error| error.to_string())
            });
        if let Err(error) = flood {
            crate::store::write_atomic(
                &result_dir.join(FLOOD_SOURCE_DIAGNOSTIC),
                format!("{error}\n").as_bytes(),
            )?;
        }
        // Raw time-series streams are temporary conversion inputs. State files
        // have already been packaged separately when explicitly requested.
        fs::remove_dir_all(&plan.output).map_err(|error| error.to_string())?;
        let state = plan.cwd.join("state");
        if state.is_dir() {
            for entry in fs::read_dir(state).map_err(|error| error.to_string())? {
                let entry = entry.map_err(|error| error.to_string())?;
                fs::copy(entry.path(), result_dir.join(entry.file_name()))
                    .map_err(|error| error.to_string())?;
            }
        }
        sync_tree(&result_dir)?;
        record.simulation_result = Some(Path::new(id).to_path_buf().join("simulation.nc"));
        Ok(())
    })();
    record.finished_at = Some(now(recipe));
    match result {
        Ok(()) => record.state = "completed".into(),
        Err(error) => {
            record.state = "failed".into();
            record.error = Some(ScenarioFailure {
                stage: "execution".into(),
                message: error,
                log_paths: [record.stdout.clone(), record.stderr.clone()]
                    .into_iter()
                    .flatten()
                    .collect(),
            });
        }
    }
    control.scenario_state(id, &record.state);
    record
}

#[derive(Clone, Debug, Serialize)]
pub struct TrialCache {
    pub root: PathBuf,
    pub preparation_sha256: Option<String>,
    pub recipe: serde_json::Value,
    pub scenarios: Vec<ScenarioExecution>,
}

pub fn discover_trials(workspace: &Path) -> Result<Vec<PathBuf>, OperationError> {
    active_run(workspace)
        .map(|path| path.into_iter().collect())
        .map_err(|error| store_error(workspace, error))
}

/// Perform an artifact read while the active generation is protected from retirement.
pub fn with_active_run<T>(
    workspace: &Path,
    read: impl FnOnce(&Path) -> Result<T, String>,
) -> Result<Option<T>, String> {
    crate::store::with_active_run(workspace, read)
}

pub fn read_trial(root: &Path) -> Result<TrialCache, OperationError> {
    if root.file_name().is_some_and(|name| name == "cache")
        && let Some(workspace) = root.parent()
    {
        return crate::store::with_available_run(workspace, root, true, |path| {
            read_trial_artifacts(path).map_err(|error| error.to_string())
        })
        .map_err(|error| store_error(root, error));
    }
    read_trial_artifacts(root)
}

fn read_trial_artifacts(root: &Path) -> Result<TrialCache, OperationError> {
    let manifest = crate::store::read_retained_manifest(root).map_err(|e| store_error(root, e))?;
    if manifest.state == "prepared" {
        return Err(store_error(root, "expected trial cache"));
    }
    let mut scenarios = Vec::new();
    for record in manifest.scenarios.iter().filter(|s| s.state == "completed") {
        let id = &record.id;
        if id.is_empty()
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
        {
            return Err(store_error(root, "invalid scenario ID"));
        }
        let basin = root.join(id).join("simulation.nc");
        let values = crate::store::read_result_series(&basin).map_err(|e| store_error(root, e))?;
        let mut results = vec![basin];
        let flood = root.join(id).join(FLOOD_SOURCE_FILE);
        if flood.is_file() {
            results.push(flood);
        }
        if let Some(at) =
            hot_save_time(&manifest.recipe.document).map_err(|e| store_error(root, e))?
        {
            let state = root.join(id);
            let record: crate::store::HotStartManifest =
                crate::store::read_draft(&state.join("state.toml"))
                    .map_err(|e| store_error(root, e))?;
            let files = crate::model::definition(
                &manifest.recipe.for_scenario(id).document.engine.definition,
            )
            .map_err(|e| store_error(root, e))?;
            if record.saved_at != at
                || record.scenario != *id
                || record.time_zone != values.timeline.time_zone
                || values.provenance.processing["engine_sha256"].as_str()
                    != Some(&record.engine_sha256)
                || crate::store::digest_file(&state.join(&files.geometry))
                    .map_err(|e| store_error(root, e))?
                    .0
                    != record.geometry_sha256
                || crate::store::digest_file(&state.join(&files.soil))
                    .map_err(|e| store_error(root, e))?
                    .0
                    != record.soil_sha256
            {
                return Err(store_error(
                    root,
                    "state provenance differs from its completed scenario",
                ));
            }
            if record.files.len() < 2 {
                return Err(store_error(root, "invalid state file membership"));
            }
            crate::store::verify_inputs(&state, &record.files)
                .map_err(|error| store_error(root, error))?;
            crate::model::validate_hot_start(
                files,
                &state,
                &state,
                at,
                values.basins.mini_ids.len(),
            )
            .map_err(|e| store_error(root, e))?;
            results.push(state);
        }
        scenarios.push(ScenarioExecution {
            id: id.clone(),
            status: BatchStatus::Completed,
            exit_code: record.exit_code,
            signal: record.signal,
            logs: ["stdout.log", "stderr.log"]
                .iter()
                .map(|name| root.join(id).join(name))
                .collect(),
            results,
            error: None,
        });
    }
    Ok(TrialCache {
        root: root.into(),
        preparation_sha256: manifest.preparation_sha256,
        recipe: serde_json::to_value(manifest.recipe).map_err(|e| store_error(root, e))?,
        scenarios,
    })
}

pub fn tail_log(path: &Path, max_bytes: usize) -> std::io::Result<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    let count = max_bytes.min(65536) as u64;
    file.seek(SeekFrom::Start(size.saturating_sub(count)))?;
    let mut bytes = Vec::new();
    file.take(count).read_to_end(&mut bytes)?;
    Ok(bytes)
}
