pub(crate) use self::geometry::parse_basin_geometry;
mod geometry;
pub use self::geometry::{
    MiniTopology, read_basin_geometry, read_mini_topology, validate_mini_topology,
};
mod file_catalog;
mod file_names;
pub(crate) use self::imerg::{captured_imerg_members, imerg_member};
mod forecast;
pub use self::file_catalog::{
    DatasetMetadata, DatasetObject, DatasetSource, registered_dataset_objects,
};
mod meteorological_grid;
pub use self::meteorological_grid::{
    GridStatistic, MeteorologicalGridDataset, read_meteorological_grid,
    register_meteorological_grid, write_meteorological_grid,
};
mod meteorology;
mod netcdf;
mod observations;
mod operation;
mod station_netcdf;
pub use self::meteorology::{
    ScalarStationDataset, ScalarStationSample, ScalarVariable, StationSampling,
    read_scalar_station, read_station_wind, register_scalar_station, register_station_wind,
    write_scalar_station, write_station_wind,
};
mod values;
pub(crate) use self::operation::PREPARED_ENGINE;

pub use self::observations::{
    LevelReference, ObservationBatch, ObservationError, ObservationInputs, ObservationProvenance,
    ObservationReplacement, ObservationSample, ObservationSelection, ObservationSeries,
    ObservationStore, ObservationValue, ReplacementKind, Station, StationLocation, StationOffset,
    validate_replacement,
};
pub use self::values::{
    BasinForcing, BasinGeometry, CorrectionCoverage, ForecastCorrection, ForecastFileKind,
    ForecastPreparation, ForecastProvider, ForecastSource, ForecastSourceFile,
    ForecastSourceInterval, GridFrame, GridSeries, IdwSettings, IntervalAxis, Provenance,
    RegularGridSpec, ResultSeries, StationResults, TimeInterval, ValueError,
};

pub use self::netcdf::{
    StoreError, read_basin_forcing, read_grid_frame, read_grid_series, write_basin_forcing,
    write_grid_frame, write_grid_series,
};

pub use self::forecast::{
    CanonicalForecastMetadata, ForecastAsset, ForecastAssetChoice, ForecastCatalog,
    ForecastSnapshotSelection, check_correction,
};

pub use self::operation::{
    HotStartManifest, InputReference, OperationManifest, ScenarioFailure, ScenarioRecord,
    collect_inputs, copy_tree, copy_working_inputs, digest_file, finalize_prepared,
    publish_directory, read_operation_manifest, read_retained_manifest, run_manifest_path,
    sync_directory, sync_tree, verify_inputs, write_run_manifest,
};
pub(crate) use self::operation::{copy_staged_tree, stage_working_inputs};

mod sharing;
pub(crate) use self::sharing::{BundleManifest, copy_member, payload_index, validate_bundle};

pub(crate) use self::netcdf::read_result_timeline;
pub use self::netcdf::{
    read_result_series, read_station_results, write_result_series, write_station_results,
};

mod map;
pub use self::map::{
    MapLayer, MapPolygon, MiniFlowExceedance, MiniMapFeature, read_map_layers, read_mini_map_layer,
    write_return_period_geojson,
};

mod draft;
pub use self::draft::{read_draft, write_atomic, write_draft, write_new_atomic};
mod forcing;
pub(crate) use self::forcing::river_id;
pub use self::forcing::{
    ForcingSelections, OutletFallback, PreparedAdditionalForcing, PreparedSite, PreparedWind,
    ReleaseExtrapolation, ReleaseExtrapolationMethod, ReservoirScheduleSample, ReservoirSchedules,
    RiverQuantity, RiverRole, RiverSample, RiverSampling, RiverSite, RiverSource, WindMapping,
    WindMissingPolicy, WindObservations, WindSample, WindVector, read_reservoir_schedules,
    read_wind_observations, write_reservoir_schedules, write_wind_observations,
};
mod calibration;
pub(crate) use self::calibration::save_calibration;
pub use self::calibration::{
    CalibrationGeometryRow, GeometryField, HydrologicClass, SoilWatershed,
};
mod automation;
pub(crate) use self::automation::{automation_documents, write_automation_document};

mod run_cache;
#[cfg(test)]
pub(crate) use self::run_cache::publish_run;
pub(crate) use self::run_cache::{
    RunAttemptManifest, active_run, allocate_run_id, collect_run_diagnostics, is_managed_run_path,
    new_run_stage_for, publish_run_checked, read_run_attempt, recover_run_cache, run_cache_root,
    run_stage_id, with_active_run, write_run_attempt, write_run_journal,
};

mod rainfall;
pub use self::rainfall::RainfallCacheInfo;
pub(crate) use self::rainfall::{
    DecodedRainfallFile, RainfallCacheFiles, rainfall_cache_info, read_rainfall_cache,
};

mod inundation;

pub use self::inundation::{
    FLOOD_MASK_FILE, InundationLevel, InundationMask, InundationMetadata, InundationProvenance,
    verify_inundation_run,
};
pub(crate) use self::inundation::{
    INUNDATION_TILE, InundationRasters, InundationStage, InundationWriter, cache_catchments,
};

mod flood_source;
pub(crate) use self::flood_source::{
    FLOOD_SOURCE_DIAGNOSTIC, FLOOD_SOURCE_FILE, FloodSource, read_flood_source, write_flood_source,
};

mod assistant_history;
pub use self::assistant_history::{
    ChatHistory, ChatHistoryStore, SavedActivity, SavedChat, SavedTurn,
};

mod input_sets;
pub use self::input_sets::{
    CurrentInputSet, InputSetManifest, RegisteredFile, current_input_root, current_input_set,
    read_input_set, save_input_set,
};
pub(crate) use self::input_sets::{
    clean_materialized_inputs, discard_current_inputs, materialize_input_set,
    publish_captured_input_set, register_input_members, save_current_inputs, stage_preparation,
    validate_run_inputs, write_cache_json,
};

mod reference_csv;
pub use self::reference_csv::{
    ParsedReferences, ReferenceRow, normalize_station_code, read_reference_csvs,
};

pub use self::run_cache::{keep_run_results, retained_run_results};
mod imerg;
pub use self::imerg::{
    register_imerg_day, registered_imerg, registered_imerg_choices, registered_imerg_path,
};

pub(crate) use self::draft::record_bytes as draft_record_bytes;
pub(crate) use self::run_cache::{with_available_run, with_kept_run};

mod recipe;
pub use self::recipe::{
    CalibrationDocument, EngineDocument, ExecutionRecipe, ForcingDocument, ForecastsDocument,
    GeometryDocument, GridDocument, HistoricalRainfall, HotStartDocument, InterpolationDocument,
    LevelsDocument, ObservationOrigin, ObservedDocument, PrecipitationQcPolicy,
    PreparationDocument, ResolvedScenario, ResolvedScenarios, RoutingMode, ScenarioDocument,
    ScenarioGridEdit, ScenarioInputs,
};

mod history;
pub use self::history::HistoryPruneReport;
pub(crate) use self::history::prune_history;
pub(crate) use self::history::recover_history;

pub(crate) use self::operation::read_run_identity;

pub(crate) use self::run_cache::validate_cache_replacement;
pub use self::run_cache::{CacheReplacement, RetentionDecision, active_experiment_id};

mod chua_rainfall;
pub use self::chua_rainfall::read_chua_station_rainfall;
