use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::store::{ForecastCatalog, IntervalAxis, StoreError};

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CanonicalForecastDocument {
    pub catalog: PathBuf,
    pub artifact_root: PathBuf,
    pub source: PathBuf,
    pub metadata: crate::store::CanonicalForecastMetadata,
}

pub fn import_canonical_forecast(
    workspace: &std::path::Path,
    request: CanonicalForecastDocument,
) -> Result<NormalizeForecastReport, StoreError> {
    let workspace = workspace.canonicalize()?;
    let source = super::absolute(&workspace, &request.source);
    let mut catalog = ForecastCatalog::open(&workspace, &request.catalog, &request.artifact_root)?;
    let asset = catalog.register_canonical(&source, &request.metadata)?;
    let (_, grid) = catalog.load_native(&asset.asset_id)?;
    Ok(NormalizeForecastReport {
        source_id: asset.source_id,
        asset_id: asset.asset_id,
        native_artifact: workspace.join(asset.native_artifact),
        native_shape: [
            grid.timeline.bounds.len(),
            grid.grid.latitudes.len(),
            grid.grid.longitudes.len(),
        ],
        effective_bbox: grid.grid.effective_bbox,
        timeline: grid.timeline,
    })
}

/// Register canonical NetCDF in the selected operational workspace.
pub fn import_workspace_forecast(
    workspace: &std::path::Path,
    source: PathBuf,
    metadata: crate::store::CanonicalForecastMetadata,
) -> Result<NormalizeForecastReport, String> {
    let workspace = workspace
        .canonicalize()
        .map_err(|error| error.to_string())?;
    let settings = super::read_workspace_config(&super::workspace_config_path(&workspace))?;
    let time_zone = settings
        .run
        .and_then(|run| run.time_zone)
        .ok_or("Set run.time_zone")?;
    let grid = crate::store::read_grid_series(&super::absolute(&workspace, &source))
        .map_err(|error| error.to_string())?;
    if grid.timeline.time_zone != time_zone.name() {
        return Err("Canonical forecast timezone differs from run.time_zone".into());
    }
    let _lock =
        super::operation::lock_workspace_job(&workspace).map_err(|error| error.to_string())?;
    super::workspace::initialize_assets(&workspace, time_zone)?;
    import_canonical_forecast(
        &workspace,
        CanonicalForecastDocument {
            catalog: super::forecast_assets(&workspace),
            artifact_root: super::workspace::FORECAST_OBJECTS_PATH.into(),
            source,
            metadata,
        },
    )
    .map_err(|error| error.to_string())
}

#[derive(Clone, Debug, Serialize)]
pub struct NormalizeForecastReport {
    pub source_id: String,
    pub asset_id: String,
    pub native_artifact: PathBuf,
    pub timeline: IntervalAxis,
    pub native_shape: [usize; 3],
    pub effective_bbox: [f64; 4],
}
