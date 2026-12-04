use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PrecipitationQcPolicy {
    pub high_threshold_mm: f64,
    pub sequence_lower_mm: f64,
    pub sequence_upper_mm: f64,
    pub sequence_min_length: usize,
}
impl Default for PrecipitationQcPolicy {
    fn default() -> Self {
        Self {
            high_threshold_mm: 50.0,
            sequence_lower_mm: 0.0,
            sequence_upper_mm: 1.0,
            sequence_min_length: 5,
        }
    }
}
/// An ordered edit to hourly rainfall on the workspace grid.
/// The bounding box selects output cell centres; the transform samples the
/// previous grid, so successive edits compose in their given order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScenarioGridEdit {
    pub start: chrono::NaiveDateTime,
    pub end: chrono::NaiveDateTime,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bbox: Option<[f64; 4]>,
    #[serde(default = "default_scenario_multiplier")]
    pub multiplication_factor: f64,
    #[serde(default)]
    pub rotation_deg: f64,
    #[serde(default)]
    pub shift_lon_pixels: f64,
    #[serde(default)]
    pub shift_lat_pixels: f64,
}
fn default_scenario_multiplier() -> f64 {
    1.0
}

impl ScenarioGridEdit {
    pub fn validate(&self) -> Result<(), String> {
        use chrono::Timelike;
        if self.start >= self.end
            || [self.start, self.end]
                .iter()
                .any(|time| time.minute() != 0 || time.second() != 0 || time.nanosecond() != 0)
            || ![
                self.multiplication_factor,
                self.rotation_deg,
                self.shift_lon_pixels,
                self.shift_lat_pixels,
            ]
            .iter()
            .all(|v| v.is_finite())
            || self.multiplication_factor < 0.0
            || self.bbox.is_some_and(|b| {
                !b.iter().all(|v| v.is_finite())
                    || b[0] >= b[2]
                    || b[1] >= b[3]
                    || b[0] < -180.
                    || b[2] > 180.
                    || b[1] < -90.
                    || b[3] > 90.
            })
        {
            return Err("invalid scenario edit bounds or values".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparationDocument {
    pub time_zone: String,
    pub reference_time: String,
    pub step_seconds: u32,
    pub historical_first_end: String,
    pub historical_last_end: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forecast_first_end: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forecast_last_end: Option<String>,
    pub observed: ObservedDocument,
    pub geometry: GeometryDocument,
    pub grid: GridDocument,
    pub interpolation: InterpolationDocument,
    pub qc: PrecipitationQcPolicy,
    pub levels: LevelsDocument,
    pub engine: EngineDocument,
    pub forecasts: ForecastsDocument,
    pub scenarios: Vec<ScenarioDocument>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forcing: Option<ForcingDocument>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calibration: Option<CalibrationDocument>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hot_start: Option<HotStartDocument>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub routing: Option<RoutingMode>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ForcingDocument {
    pub mappings: crate::store::ForcingSelections,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reservoir_schedules: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wind_observations: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CalibrationDocument {
    pub use_edited_geometry: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub soil: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HotStartDocument {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub use_bundle: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub save_at: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutingMode {
    Inertial,
    MuskingumCunge,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum HistoricalRainfall {
    #[default]
    Stations,
    Imerg {
        object_ids: Vec<String>,
    },
    ChuaStations {
        collection: PathBuf,
        datasets: Vec<String>,
    },
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservedDocument {
    #[serde(default)]
    pub historical_rainfall: HistoricalRainfall,
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<i64>,
    pub provider_codes: Vec<String>,
    pub station_ids: Vec<String>,
    #[serde(default)]
    pub series_ids: Vec<String>,
    pub replacement_ids: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeometryDocument {
    pub mini_gtp: PathBuf,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GridDocument {
    pub bbox: [f64; 4],
    pub resolution_degrees: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct InterpolationDocument {
    pub nearest_stations: usize,
    pub power: f64,
}
impl Default for InterpolationDocument {
    fn default() -> Self {
        Self {
            nearest_stations: 5,
            power: 2.0,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LevelsDocument {
    pub station_ids: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineDocument {
    #[serde(default = "default_engine_definition")]
    pub definition: String,
    pub executable: PathBuf,
    pub input_dir: PathBuf,
    pub omp_threads: usize,
}
fn default_engine_definition() -> String {
    "mgb-core-river".into()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForecastsDocument {
    pub catalog: PathBuf,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScenarioDocument {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edits: Vec<ScenarioGridEdit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs: Option<ScenarioInputs>,
}

/// Explicit overrides of experiment defaults. Forecast ancestry only composes
/// grid edits; scientific input selections belong to the named scenario.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ScenarioInputs {
    pub observed: Option<ObservedDocument>,
    pub geometry: Option<GeometryDocument>,
    pub grid: Option<GridDocument>,
    pub interpolation: Option<InterpolationDocument>,
    pub qc: Option<PrecipitationQcPolicy>,
    pub levels: Option<LevelsDocument>,
    pub engine: Option<EngineDocument>,
    pub forcing: Option<ForcingDocument>,
    pub calibration: Option<CalibrationDocument>,
    pub hot_start: Option<HotStartDocument>,
    pub replacements: Option<Vec<crate::store::ObservationReplacement>>,
    pub disable_forcing: bool,
    pub disable_calibration: bool,
    pub disable_hot_start: bool,
}
impl ScenarioInputs {
    pub fn resolved(
        document: &PreparationDocument,
        replacements: Option<Vec<crate::store::ObservationReplacement>>,
    ) -> Self {
        Self {
            observed: Some(document.observed.clone()),
            geometry: Some(document.geometry.clone()),
            grid: Some(document.grid.clone()),
            interpolation: Some(document.interpolation.clone()),
            qc: Some(document.qc.clone()),
            levels: Some(document.levels.clone()),
            engine: Some(document.engine.clone()),
            forcing: document.forcing.clone(),
            calibration: document.calibration.clone(),
            hot_start: document.hot_start.clone(),
            replacements,
            disable_forcing: document.forcing.is_none(),
            disable_calibration: document.calibration.is_none(),
            disable_hot_start: document.hot_start.is_none(),
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        if (self.disable_forcing && self.forcing.is_some())
            || (self.disable_calibration && self.calibration.is_some())
            || (self.disable_hot_start && self.hot_start.is_some())
        {
            Err("scenario input cannot be both disabled and selected".into())
        } else {
            Ok(())
        }
    }
    pub fn apply(&self, document: &mut PreparationDocument) {
        if self.disable_forcing {
            document.forcing = None;
        }
        if self.disable_calibration {
            document.calibration = None;
        }
        if self.disable_hot_start {
            document.hot_start = None;
        }
        if let Some(v) = &self.observed {
            document.observed = v.clone();
        }
        if let Some(v) = &self.geometry {
            document.geometry = v.clone();
        }
        if let Some(v) = &self.grid {
            document.grid = v.clone();
        }
        if let Some(v) = &self.interpolation {
            document.interpolation = v.clone();
        }
        if let Some(v) = &self.qc {
            document.qc = v.clone();
        }
        if let Some(v) = &self.levels {
            document.levels = v.clone();
        }
        if let Some(v) = &self.engine {
            document.engine = v.clone();
        }
        if let Some(v) = &self.forcing {
            document.forcing = Some(v.clone());
        }
        if let Some(v) = &self.calibration {
            document.calibration = Some(v.clone());
        }
        if let Some(v) = &self.hot_start {
            document.hot_start = Some(v.clone());
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolvedScenario {
    pub forecast: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    pub edits: Vec<ScenarioGridEdit>,
}

pub type ResolvedScenarios = Vec<ResolvedScenario>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionRecipe {
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub scenario_inputs: std::collections::BTreeMap<String, Box<ExecutionRecipe>>,
    pub engine_identity: crate::store::InputReference,
    pub observation_registry_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub registered_inputs: Vec<crate::store::RegisteredFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_origin: Option<ObservationOrigin>,
    pub document: PreparationDocument,
    pub selected_series: Vec<crate::store::ObservationSeries>,
    pub selected_stations: Vec<crate::store::Station>,
    pub replacement_values: Vec<crate::store::ObservationReplacement>,
    pub historical_count: usize,
    pub forecast_count: usize,
    pub selected_station_ids: Vec<String>,
    pub offsets: Vec<crate::store::StationOffset>,
    #[serde(default)]
    pub registered_replacements: Vec<crate::store::ObservationReplacement>,
    pub omp_threads: usize,
    pub workspace_scenarios: Option<ResolvedScenarios>,
}
impl ExecutionRecipe {
    pub fn for_scenario(&self, id: &str) -> &ExecutionRecipe {
        self.scenario_inputs
            .get(id)
            .map(Box::as_ref)
            .unwrap_or(self)
    }
    pub fn scenario_source(&self, root: &std::path::Path, id: &str) -> PathBuf {
        if self.scenario_inputs.contains_key(id) {
            root.join("scenario-inputs").join(id)
        } else {
            root.into()
        }
    }
}

#[cfg(test)]
pub(crate) fn test_recipe() -> ExecutionRecipe {
    toml::from_str(&std::fs::read_to_string("tests/fixtures/recipe.toml").expect("recipe fixture"))
        .expect("valid recipe fixture")
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservationOrigin {
    pub registry_id: String,
    pub revision: i64,
}
