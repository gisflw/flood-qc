use super::OperationControl;
use crate::analysis::{
    HourlyWindow, RainSummary, accumulated_valid_basin_forcing, accumulated_valid_grid_rain,
    resolve_hourly_window, signed_rainfall_window,
};
use crate::store::{
    BasinForcing, DecodedRainfallFile, ExecutionRecipe, GridSeries, InputReference, MiniTopology,
    RainfallCacheInfo, RegularGridSpec, TimeInterval, read_grid_series, read_mini_topology,
    read_rainfall_cache,
};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub enum RainfallPeriod {
    SignedHours(i32),
    Explicit {
        start: chrono::NaiveDateTime,
        end: chrono::NaiveDateTime,
    },
}

impl RainfallPeriod {
    pub fn resolve(&self, info: &RainfallCacheInfo) -> Result<TimeInterval, String> {
        match self {
            Self::SignedHours(hours) => {
                signed_rainfall_window(&info.time_zone, info.reference, *hours)
                    .map(|(_, interval)| interval)
            }
            Self::Explicit { start, end } => resolve_hourly_window(
                &info.time_zone,
                &HourlyWindow::Explicit {
                    start: *start,
                    end: *end,
                },
            ),
        }
    }
}

#[derive(Debug)]
pub struct CachedRainfall {
    pub info: RainfallCacheInfo,
    pub scenario: String,
    pub window: TimeInterval,
    pub grid: RegularGridSpec,
    pub values: Vec<Option<f64>>,
    pub summary: Option<RainSummary>,
    pub summary_finding: Option<String>,
}

pub fn rainfall_cache_info(workspace: &Path) -> Result<Option<RainfallCacheInfo>, String> {
    crate::store::rainfall_cache_info(workspace)
}

/// Resolve rainfall strictly from the active workspace cache. The map and basin
/// summary share its generation, selected scenario and period.
pub fn query_cached_rainfall(
    workspace: &Path,
    scenario: &str,
    period: &RainfallPeriod,
    outlet: Option<i64>,
    upstream: bool,
) -> Result<Option<CachedRainfall>, String> {
    RainfallCacheReader::default().query(workspace, scenario, period, outlet, upstream)
}

/// A read-only reader for repeated queries of the active rainfall generation.
/// Retains the observed grid, the most recently used forecast grid and basin
/// forcing, and the frozen topology. Each query checks the active cache again.
#[derive(Default)]
pub struct RainfallCacheReader {
    active: Option<(PathBuf, RainfallCacheInfo)>,
    grid: Option<DecodedRainfallFile<GridSeries>>,
    basins: Option<DecodedRainfallFile<BasinForcing>>,
    topology: Option<DecodedRainfallFile<Vec<MiniTopology>>>,
}

impl RainfallCacheReader {
    pub fn query(
        &mut self,
        workspace: &Path,
        scenario: &str,
        period: &RainfallPeriod,
        outlet: Option<i64>,
        upstream: bool,
    ) -> Result<Option<CachedRainfall>, String> {
        let result = read_rainfall_cache(workspace, |info, files| {
            if self
                .active
                .as_ref()
                .is_none_or(|(last_workspace, last_info)| {
                    last_workspace != workspace || last_info != info
                })
            {
                *self = Self {
                    active: Some((workspace.to_owned(), info.clone())),
                    ..Self::default()
                };
            }
            self.query_generation(info, files, scenario, period, outlet, upstream)
        });
        if !matches!(&result, Ok(Some(_))) {
            *self = Self::default();
        }
        result
    }

    fn query_generation(
        &mut self,
        info: &RainfallCacheInfo,
        files: &crate::store::RainfallCacheFiles<'_>,
        scenario: &str,
        period: &RainfallPeriod,
        outlet: Option<i64>,
        upstream: bool,
    ) -> Result<CachedRainfall, String> {
        if !info.scenarios.iter().any(|id| id == scenario) {
            return Err(format!("Unknown active rainfall scenario {scenario}"));
        }
        let window = period.resolve(info)?;
        let grid = files.decode(
            &Path::new(scenario).join("rainfall_grid.nc"),
            &mut self.grid,
            |path| read_grid_series(path).map_err(|error| error.to_string()),
        )?;
        if grid.timeline.time_zone != info.time_zone {
            return Err("rainfall grid timezone differs from experiment".into());
        }
        let bounds = HourlyWindow::Explicit {
            start: window.start,
            end: window.end,
        };
        let values = accumulated_valid_grid_rain(grid, &bounds)?.values;
        let summary = outlet.map(|outlet| {
            let forcing = files.decode(
                &Path::new(scenario).join("simulation.nc"),
                &mut self.basins,
                |path| {
                    let simulation = crate::store::read_result_series(path)
                        .map_err(|error| error.to_string())?;
                    Ok(BasinForcing {
                        timeline: simulation.timeline,
                        basins: simulation.basins,
                        values: simulation.precipitation,
                        valid: simulation.precipitation_valid,
                        provenance: simulation.provenance,
                    })
                },
            )?;
            let topology = files.decode(
                &Path::new(scenario).join("geometry.gtp"),
                &mut self.topology,
                |path| {
                    read_mini_topology(path)
                        .map(|(_, topology)| topology)
                        .map_err(|error| error.to_string())
                },
            )?;
            accumulated_valid_basin_forcing(forcing, topology, outlet, upstream, &bounds)
        });
        let (summary, summary_finding) = match summary {
            Some(Ok(summary)) => (Some(summary), None),
            Some(Err(error)) => (None, Some(error)),
            None => (None, None),
        };
        Ok(CachedRainfall {
            info: info.clone(),
            scenario: scenario.into(),
            window,
            grid: grid.grid.clone(),
            values,
            summary,
            summary_finding,
        })
    }
}

pub(super) fn stage(
    generation: &Path,
    prepared: &Path,
    recipe: &ExecutionRecipe,
    _inputs: &[InputReference],
    control: &OperationControl,
) -> Result<(), String> {
    for scenario in &recipe.document.scenarios {
        let source = recipe.scenario_source(prepared, &scenario.id);
        let recipe = recipe.for_scenario(&scenario.id);
        let prepared = source.as_path();
        let scenario = recipe
            .document
            .scenarios
            .iter()
            .find(|s| s.id == scenario.id)
            .ok_or("missing scenario input recipe")?;
        let observed = read_grid_series(&prepared.join("checkpoints/observed-grid.nc"))
            .map_err(|e| e.to_string())?;
        control.check().map_err(|error| error.to_string())?;
        let mut combined = observed.clone();
        if recipe.forecast_count > 0 {
            let forecast = prepared
                .join("checkpoints/forecast")
                .join(&scenario.id)
                .join("working.nc");
            let future = if forecast.is_file() {
                read_grid_series(&forecast).map_err(|error| error.to_string())?
            } else {
                if scenario.asset_id.is_some()
                    || scenario.base.is_some()
                    || !scenario.edits.is_empty()
                {
                    return Err("missing scenario working grid".into());
                }
                let simulation = crate::store::read_result_series(
                    &generation.join(&scenario.id).join("simulation.nc"),
                )
                .map_err(|error| error.to_string())?;
                let mut axis = simulation.timeline;
                axis.bounds.drain(..recipe.historical_count);
                let cells = axis.bounds.len()
                    * observed.grid.latitudes.len()
                    * observed.grid.longitudes.len();
                GridSeries {
                    timeline: axis,
                    grid: observed.grid.clone(),
                    values: vec![0.0; cells],
                    valid: vec![true; cells],
                    provenance: observed.provenance.clone(),
                }
            };
            if future.grid != combined.grid {
                return Err("scenario grid differs from selected observed grid".into());
            }
            combined.timeline.bounds.extend(future.timeline.bounds);
            combined.values.extend(future.values);
            combined.valid.extend(future.valid);
        }
        combined.validate().map_err(|error| error.to_string())?;
        let simulation =
            crate::store::read_result_series(&generation.join(&scenario.id).join("simulation.nc"))
                .map_err(|error| error.to_string())?;
        if combined.timeline != simulation.timeline {
            return Err("scenario rainfall grid differs from simulation interval".into());
        }
        let geometry = crate::store::read_basin_geometry(
            &prepared
                .join("baseline/Input")
                .join(&crate::model::definition(&recipe.document.engine.definition)?.geometry),
        )?;
        if geometry.mini_ids != simulation.basins.mini_ids
            || geometry.latitudes != simulation.basins.latitudes
            || geometry.longitudes != simulation.basins.longitudes
        {
            return Err("scenario rainfall topology differs from simulation geometry".into());
        }

        let root = generation.join(&scenario.id);
        crate::store::write_grid_series(&root.join("rainfall_grid.nc"), &combined)
            .map_err(|error| error.to_string())?;
        crate::store::copy_staged_tree(
            &prepared
                .join("baseline/Input")
                .join(&crate::model::definition(&recipe.document.engine.definition)?.geometry),
            &root.join("geometry.gtp"),
        )?;
    }
    Ok(())
}
