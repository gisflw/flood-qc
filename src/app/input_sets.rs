use super::{ExecutionReport, OperationControl, OperationError, Session};
use crate::store::{InputSetManifest, current_input_root, read_input_set};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn fail(path: &Path, message: impl ToString) -> OperationError {
    OperationError::Store {
        run_root: path.into(),
        message: message.to_string(),
    }
}
pub fn save_workspace_inputs(
    workspace: &Path,
    destination: &Path,
) -> Result<InputSetManifest, String> {
    let _lock = super::operation::lock_workspace_job(workspace).map_err(|e| e.to_string())?;
    let destination = super::absolute(
        &std::env::current_dir().map_err(|e| e.to_string())?,
        destination,
    );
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
    if destination.starts_with(workspace.join("cache"))
        || destination.starts_with(workspace.join("assets"))
    {
        return Err("save inputs outside managed cache and acquisition assets".into());
    }
    crate::store::save_current_inputs(workspace, &destination)
}
/// Save a specifically selected captured or retained operation record.
pub fn save_registered_inputs(
    workspace: &Path,
    id: &str,
    destination: &Path,
) -> Result<InputSetManifest, String> {
    let _lock = super::operation::lock_workspace_job(workspace).map_err(|e| e.to_string())?;
    if !super::series::valid_id(id) {
        return Err("invalid operation identity".into());
    }
    let workspace = workspace.canonicalize().map_err(|e| e.to_string())?;
    let destination = super::absolute(
        &std::env::current_dir().map_err(|e| e.to_string())?,
        destination,
    );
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
    for name in ["cache", "assets", "runs", "work", "results"] {
        if destination.starts_with(workspace.join(name)) {
            return Err("save inputs outside managed workspace data".into());
        }
    }
    crate::store::save_input_set(
        &workspace.join("runs").join(format!("{id}.toml")),
        &destination,
    )
}

pub fn discard_workspace_inputs(workspace: &Path) -> Result<(), String> {
    let _lock = super::operation::lock_workspace_job(workspace).map_err(|e| e.to_string())?;
    crate::store::discard_current_inputs(workspace)
}
pub fn capture_workspace_inputs(
    session: &Session,
    control: &OperationControl,
) -> Result<InputSetManifest, OperationError> {
    let (_job, setup) = session
        .start_job_with_setup()
        .map_err(|e| fail(session.workspace(), e))?;
    let operation = setup
        .ok_or_else(|| fail(session.workspace(), "configure the run first"))?
        .operation;
    capture_run_inputs(&operation, control)
}

pub fn capture_run_inputs(
    operation: &super::OperationalRun,
    control: &OperationControl,
) -> Result<InputSetManifest, OperationError> {
    let workspace = operation.workspace();
    let _lock = super::operation::lock_workspace(workspace)?;
    let reference = super::request::timestamp("reference_time", operation.reference())
        .map_err(|e| fail(workspace, e))?;
    let id = crate::store::allocate_run_id(workspace, reference, operation.time_zone())
        .map_err(|e| fail(workspace, e))?;
    let base = workspace.join("work");
    fs::create_dir_all(&base).map_err(|e| fail(&base, e))?;
    let temporary = base.join(format!(".{id}"));
    let result = operation.capture_locked(workspace.into(), temporary.clone(), control);
    let report = result?;
    let root = crate::store::publish_captured_input_set(workspace, &report.prepared, &id, true)
        .map_err(|e| fail(workspace, e))?;
    read_input_set(&root).map_err(|e| fail(&root, e))
}

/// Rebuilds disposable forcing/scenarios entirely from an input set and a matching installation.
pub fn execute_input_set(
    workspace: &Path,
    inputs: &Path,
    engine: &Path,
    control: &OperationControl,
) -> Result<ExecutionReport, OperationError> {
    let workspace = workspace.canonicalize().map_err(|e| fail(workspace, e))?;
    let lock = super::operation::lock_workspace(&workspace)?;
    let frozen = read_input_set(inputs).map_err(|e| fail(inputs, e))?;
    let reference = frozen
        .recipe
        .document
        .reference_time
        .as_str()
        .parse::<chrono::NaiveDateTime>()
        .map_err(|e| fail(inputs, e))?;
    let zone = frozen.recipe.document.time_zone.as_str().to_owned();
    super::operation::run_preparation_locked(
        control,
        &workspace,
        &lock,
        (reference, &zone),
        |workspace, output, control| {
            materialize_captured(workspace, inputs, engine, output, control)
        },
    )
}

pub(super) fn materialize_captured(
    workspace: &Path,
    inputs: &Path,
    engine: &Path,
    output: PathBuf,
    control: &OperationControl,
) -> Result<super::PreparationReport, OperationError> {
    let inputs = inputs.canonicalize().map_err(|e| fail(inputs, e))?;
    let original = read_input_set(&inputs).map_err(|e| fail(&inputs, e))?;
    let copied =
        crate::store::materialize_input_set(&inputs, &output).map_err(|e| fail(&inputs, e))?;
    if copied.recipe != original.recipe || copied.files != original.files {
        return Err(fail(&inputs, "selection changed while resolving"));
    }
    let result = materialize_current_input_set(workspace, &output, engine, control);
    if result.is_err() {
        let _ = fs::remove_dir_all(&output);
    }
    result
}

pub(super) fn materialize_current_input_set(
    workspace: &Path,
    inputs: &Path,
    engine: &Path,
    control: &OperationControl,
) -> Result<super::PreparationReport, OperationError> {
    let inputs = inputs.canonicalize().map_err(|e| fail(inputs, e))?;
    let frozen = read_input_set(&inputs).map_err(|e| fail(&inputs, e))?;
    let engine = engine.canonicalize().map_err(|e| fail(engine, e))?;
    if crate::store::digest_file(&engine).map_err(|e| fail(&engine, e))?
        != (frozen.engine.sha256.clone(), frozen.engine.size)
    {
        return Err(fail(
            &engine,
            "installed executable does not match the input set",
        ));
    }
    let mut recipe = frozen.recipe.clone();
    bind_recipe(workspace, &inputs, &engine, &mut recipe, control)?;
    let mut local = frozen;
    local.recipe = recipe.clone();
    local.objects.clear();
    local.observation_snapshot = None;
    local.files = crate::store::collect_inputs(&inputs)
        .map_err(|e| fail(&inputs, e))?
        .into_iter()
        .filter(|f| {
            let path = if f.path.starts_with("scenario-inputs") {
                f.path.components().skip(2).collect::<PathBuf>()
            } else {
                f.path.clone()
            };
            (path.starts_with("sources") || path.starts_with("baseline/Input"))
                && !path.extension().is_some_and(|e| e == "lock")
        })
        .collect();
    local.split_metadata();
    crate::store::register_input_members(workspace, &inputs, &mut local)
        .map_err(|e| fail(&inputs, e))?;
    recipe = local.recipe.clone();
    crate::store::write_cache_json(&inputs.join("input-set.toml"), &local)
        .map_err(|e| fail(&inputs, e))?;
    let document = recipe.document.clone();
    super::prepare::materialize_input_root(workspace, &inputs, document, recipe, control)
}

fn bind_recipe(
    workspace: &Path,
    inputs: &Path,
    engine: &Path,
    recipe: &mut crate::store::ExecutionRecipe,
    control: &OperationControl,
) -> Result<(), OperationError> {
    control.check()?;
    if crate::store::digest_file(engine).map_err(|e| fail(engine, e))?
        != (
            recipe.engine_identity.sha256.clone(),
            recipe.engine_identity.size,
        )
    {
        return Err(fail(
            engine,
            "scenario engine identity differs from installed executable",
        ));
    }
    if recipe.observation_registry_id.is_none() && !recipe.scenario_inputs.is_empty() {
        for (id, child) in &mut recipe.scenario_inputs {
            let root = inputs.join("scenario-inputs").join(id);
            bind_recipe(workspace, &root, engine, child, control)?;
            super::prepare::materialize_input_root(
                workspace,
                &root,
                child.document.clone(),
                child.as_ref().clone(),
                control,
            )?;
        }
        let scenarios = recipe.document.scenarios.clone();
        let mut representative = recipe
            .scenario_inputs
            .values()
            .next()
            .ok_or_else(|| fail(inputs, "no scenario inputs"))?
            .document
            .clone();
        representative.scenarios = scenarios;
        recipe.document = representative;
        return Ok(());
    }
    super::workspace::initialize_assets(
        workspace,
        recipe
            .document
            .time_zone
            .parse()
            .map_err(|e| fail(inputs, e))?,
    )
    .map_err(|e| fail(inputs, e))?;
    if !matches!(
        recipe.document.observed.historical_rainfall,
        crate::store::HistoricalRainfall::ChuaStations { .. }
    ) {
        let own = super::observation_assets(workspace);
        let own_id = crate::store::ObservationStore::open_read_only(&own)
            .and_then(|s| s.registry_id())
            .map_err(|e| fail(&own, e))?;
        if recipe.observation_registry_id.as_deref() != Some(own_id.as_str()) {
            let snapshot = inputs.join("sources/observations.sqlite");
            let source = if snapshot.is_file() {
                snapshot
            } else {
                recipe.document.observed.path.clone()
            };
            let revision = recipe
                .document
                .observed
                .revision
                .ok_or_else(|| fail(inputs, "missing pinned observation revision"))?;
            let store = crate::store::ObservationStore::open_revision(&source, revision)
                .map_err(|e| fail(&source, e))?;
            let origin = store.registry_id().map_err(|e| fail(&source, e))?;
            if recipe.observation_registry_id.as_deref() != Some(origin.as_str()) {
                return Err(fail(&source, "portable observation identity disagrees"));
            }
            let timeline = super::request::axis(
                super::request::timestamp(
                    "historical_first_end",
                    &recipe.document.historical_first_end,
                )
                .map_err(|e| fail(inputs, e))?,
                super::request::timestamp(
                    "closing_time",
                    recipe
                        .document
                        .forecast_last_end
                        .as_deref()
                        .unwrap_or(&recipe.document.historical_last_end),
                )
                .map_err(|e| fail(inputs, e))?,
                &recipe.document.time_zone,
                "historical",
            )
            .map_err(|e| fail(inputs, e))?;
            let selection = crate::store::ObservationSelection {
                provider_codes: Vec::new(),
                station_ids: recipe
                    .selected_stations
                    .iter()
                    .map(|s| s.station_id.clone())
                    .collect(),
            };
            let (mut data, offsets) = if selection.station_ids.is_empty() {
                (crate::store::ObservationInputs::default(), Vec::new())
            } else {
                store
                    .read_selection_with_stations(
                        &selection,
                        &timeline,
                        &[],
                        &recipe.selected_station_ids,
                    )
                    .map_err(|e| fail(&source, e))?
            };
            data.series.retain(|s| recipe.selected_series.contains(s));
            data.samples
                .retain(|s| data.series.iter().any(|v| v.series_id == s.series_id));
            if data.stations != recipe.selected_stations || offsets != recipe.offsets {
                return Err(fail(
                    &source,
                    "portable station selection disagrees with recipe",
                ));
            }
            let series = recipe
                .selected_series
                .iter()
                .filter(|s| s.variable == "rain")
                .map(|s| s.series_id.clone())
                .collect::<Vec<_>>();
            let flags = store
                .read_precipitation_flags(&series, &timeline)
                .map_err(|e| fail(&source, e))?;
            let provenance = store
                .acquisition_provenance()
                .map_err(|e| fail(&source, e))?
                .into_iter()
                .filter(|s| selection.station_ids.contains(&s.station_id))
                .collect::<Vec<_>>();
            let mut target =
                crate::store::ObservationStore::open_writable(&own).map_err(|e| fail(&own, e))?;
            let revision = target
                .register_canonical_batch(
                    &crate::store::ObservationBatch {
                        stations: data.stations,
                        series: data.series,
                        samples: data.samples.clone(),
                        offsets,
                        replacements: Vec::new(),
                    },
                    &provenance,
                )
                .map_err(|e| fail(&own, e))?;
            let (_, revision) = target
                .replace_precipitation_flags_for_revision(
                    revision,
                    &series,
                    &timeline,
                    &flags,
                    &data.samples,
                )
                .map_err(|e| fail(&own, e))?;
            if recipe.observed_origin.is_none() {
                recipe.observed_origin = Some(crate::store::ObservationOrigin {
                    registry_id: origin,
                    revision: recipe
                        .document
                        .observed
                        .revision
                        .ok_or_else(|| fail(inputs, "missing revision"))?,
                });
            }
            recipe.document.observed.revision = Some(revision);
            recipe.observation_registry_id = Some(own_id);
        }
        recipe.document.observed.path = own;
    }
    let mut document = recipe.document.clone();
    document.forecasts.catalog = inputs.join("sources/forecasts/registry.sqlite");
    document.engine.executable = engine.into();
    document.engine.input_dir = inputs.join("baseline/Input");
    let files =
        crate::model::definition(&document.engine.definition).map_err(|e| fail(inputs, e))?;
    document.geometry.mini_gtp = document.engine.input_dir.join(&files.geometry);
    if let Some(calibration) = &mut document.calibration
        && calibration.soil.is_some()
    {
        calibration.soil = Some(document.engine.input_dir.join(&files.soil));
    }
    if let Some(forcing) = &mut document.forcing {
        if forcing.reservoir_schedules.is_some() {
            forcing.reservoir_schedules = Some(inputs.join("sources/reservoir-schedules.toml"));
        }
        if forcing.wind_observations.is_some() {
            forcing.wind_observations = Some(inputs.join("sources/wind-observations.toml"));
        }
    }
    recipe.document = document;
    for (id, child) in &mut recipe.scenario_inputs {
        let root = inputs.join("scenario-inputs").join(id);
        bind_recipe(workspace, &root, engine, child, control)?;
        super::prepare::materialize_input_root(
            workspace,
            &root,
            child.document.clone(),
            child.as_ref().clone(),
            control,
        )?;
    }
    for name in [
        "sources/observations.sqlite",
        "sources/observations.sqlite.lock",
    ] {
        let path = inputs.join(name);
        if path.is_file() {
            fs::remove_file(path).map_err(|e| fail(inputs, e))?;
        }
    }
    let objects = inputs.join("sources/objects/observed");
    if objects.is_dir() {
        fs::remove_dir_all(objects).map_err(|e| fail(inputs, e))?;
    }
    Ok(())
}

pub fn current_workspace_inputs(workspace: &Path) -> Result<Option<InputSetManifest>, String> {
    current_input_root(workspace)?
        .map(|root| read_input_set(&root))
        .transpose()
}
