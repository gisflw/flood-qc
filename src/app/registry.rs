pub fn engine_geometry_file(input_folder: &std::path::Path) -> std::path::PathBuf {
    input_folder.join(&crate::model::river().geometry)
}
use std::path::Path;

/// The common intake boundary for additional station variables. Their provider
/// adapters and interpolation recipes can evolve without changing object layout.
pub enum MeteorologicalStationInput<'a> {
    Scalar(&'a crate::store::ScalarStationDataset),
    Wind {
        station_id: &'a str,
        values: &'a crate::store::WindObservations,
    },
}
pub fn register_meteorological_station(
    workspace: &Path,
    input: MeteorologicalStationInput<'_>,
    sources: Vec<crate::store::DatasetSource>,
) -> Result<std::path::PathBuf, String> {
    let _lock = super::operation::lock_workspace_job(workspace).map_err(|e| e.to_string())?;
    let zone = match &input {
        MeteorologicalStationInput::Scalar(s) => &s.time_zone,
        MeteorologicalStationInput::Wind { values, .. } => &values.time_zone,
    };
    super::workspace::initialize_assets(
        workspace,
        zone.parse()
            .map_err(|e: chrono_tz::ParseError| e.to_string())?,
    )?;
    match input {
        MeteorologicalStationInput::Scalar(s) => {
            crate::store::register_scalar_station(workspace, s, sources)
        }
        MeteorologicalStationInput::Wind { station_id, values } => {
            crate::store::register_station_wind(workspace, station_id, values, sources)
        }
    }
}

pub fn register_meteorological_grid(
    workspace: &Path,
    data: &crate::store::MeteorologicalGridDataset,
    sources: Vec<crate::store::DatasetSource>,
) -> Result<std::path::PathBuf, String> {
    let _lock = super::operation::lock_workspace_job(workspace).map_err(|e| e.to_string())?;
    super::workspace::initialize_assets(
        workspace,
        data.data
            .timeline
            .time_zone
            .parse()
            .map_err(|e: chrono_tz::ParseError| e.to_string())?,
    )?;
    crate::store::register_meteorological_grid(workspace, data, sources)
}

pub fn register_workspace_imerg(workspace: &Path, source: &Path) -> Result<String, String> {
    let _lock = super::operation::lock_workspace_job(workspace).map_err(|e| e.to_string())?;
    if !super::observation_assets(workspace).is_file() {
        super::workspace::initialize_assets(workspace, chrono_tz::UTC)?;
    }
    crate::store::register_imerg_day(workspace, source)
}
pub fn imerg_choices(workspace: &Path) -> Result<Vec<String>, String> {
    crate::store::registered_imerg_choices(workspace)
}
pub fn keep_workspace_results(workspace: &Path, id: &str, keep: bool) -> Result<(), String> {
    crate::store::keep_run_results(workspace, id, keep)
}
pub fn retained_workspace_results(workspace: &Path) -> Result<Vec<std::path::PathBuf>, String> {
    crate::store::retained_run_results(workspace)
}

pub fn prune_workspace_history(
    workspace: &Path,
    before: &str,
    apply: bool,
) -> Result<crate::store::HistoryPruneReport, String> {
    let before = chrono::DateTime::parse_from_rfc3339(before)
        .map_err(|e| e.to_string())?
        .to_utc();
    let workspace = workspace.canonicalize().map_err(|e| e.to_string())?;
    let _lock = super::operation::lock_workspace_job(&workspace).map_err(|e| e.to_string())?;
    let path = super::workspace_config_path(&workspace);
    let config = if path.try_exists().map_err(|e| e.to_string())? {
        Some(super::read_workspace_config(&path)?)
    } else {
        None
    };
    let imerg = match config.and_then(|c| c.run).map(|r| r.historical_rainfall) {
        Some(crate::store::HistoricalRainfall::Imerg { object_ids }) => object_ids,
        _ => Vec::new(),
    };
    crate::store::prune_history(&workspace, before, apply, &imerg)
}
