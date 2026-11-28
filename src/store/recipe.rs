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
    pub forecast_first_end: String,
    pub forecast_last_end: String,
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
    pub executable: PathBuf,
    pub input_dir: PathBuf,
    pub omp_threads: usize,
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
    pub engine_identity: crate::store::InputReference,
    pub observation_registry_id: Option<String>,
    pub input_set_id: Option<String>,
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

#[cfg(test)]
pub(crate) fn test_recipe() -> ExecutionRecipe {
    toml::from_str(&std::fs::read_to_string("tests/fixtures/recipe.toml").expect("recipe fixture"))
        .expect("valid recipe fixture")
}
