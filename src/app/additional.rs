use super::request::ValidatedRequest;
use crate::store::{CalibrationDocument, ForcingDocument, PreparationDocument};
use crate::store::{
    IntervalAxis, ObservationInputs, ObservationReplacement, ObservationStore,
    PreparedAdditionalForcing, ReservoirSchedules, WindObservations, digest_file,
};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;

#[derive(Clone, Copy)]
pub enum CanonicalForcingKind {
    Reservoirs,
    Wind,
}

pub fn save_canonical_forcing(
    source: &Path,
    destination: &Path,
    kind: CanonicalForcingKind,
) -> Result<(), String> {
    let bytes = fs::read(source).map_err(|error| error.to_string())?;
    let parent = destination.parent().unwrap_or(Path::new("."));
    let temporary = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    match kind {
        CanonicalForcingKind::Reservoirs => {
            crate::store::write_reservoir_schedules(temporary.path(), &parse_reservoirs(&bytes)?)
                .map_err(|e| e.to_string())?
        }
        CanonicalForcingKind::Wind => {
            crate::store::write_wind_observations(temporary.path(), &parse_wind(&bytes)?)
                .map_err(|e| e.to_string())?
        }
    }
    let canonical = fs::read(temporary.path()).map_err(|e| e.to_string())?;
    if destination.try_exists().map_err(|e| e.to_string())? {
        if digest_file(destination)?
            == (
                format!("{:x}", Sha256::digest(&canonical)),
                canonical.len() as u64,
            )
        {
            return Ok(());
        }
        return Err(format!(
            "forcing destination already exists: {}",
            destination.display()
        ));
    }
    crate::store::write_new_atomic(destination, &canonical)
}

fn parse_reservoirs(bytes: &[u8]) -> Result<ReservoirSchedules, String> {
    let data: ReservoirSchedules = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    data.validate().map_err(|e| e.to_string())?;
    Ok(data)
}

fn parse_wind(bytes: &[u8]) -> Result<WindObservations, String> {
    let data: WindObservations = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    data.validate().map_err(|e| e.to_string())?;
    Ok(data)
}

fn flow_ids(doc: Option<&ForcingDocument>) -> Vec<&str> {
    doc.into_iter()
        .flat_map(|d| &d.mappings.sites)
        .filter_map(|s| match &s.source {
            crate::store::RiverSource::Observed { series_id, .. } => Some(series_id.as_str()),
            crate::store::RiverSource::Schedule { .. } => None,
        })
        .collect()
}
pub(super) fn extra_stations(
    store: &ObservationStore,
    doc: &PreparationDocument,
) -> Result<Vec<String>, String> {
    let mut stations = doc.levels.station_ids.clone();
    let choices = store.series_choices().map_err(|e| e.to_string())?;
    for id in flow_ids(doc.forcing.as_ref()) {
        let (_, station, _) = choices
            .iter()
            .find(|(s, _, _)| s == id)
            .ok_or_else(|| format!("unknown observed river series {id}"))?;
        if !stations.contains(station) {
            stations.push(station.clone());
        }
    }
    Ok(stations)
}
pub(super) fn validate_engine(doc: &PreparationDocument, _sha256: &str) -> Result<(), String> {
    crate::model::definition(&doc.engine.definition)?;
    if doc
        .hot_start
        .as_ref()
        .is_some_and(|s| s.use_bundle.is_some())
    {
        return Err(
            "restart is disabled pending Ops continuous/split qualification for mgb-core-river"
                .into(),
        );
    }
    Ok(())
}
pub(super) fn check_engine(doc: &PreparationDocument, _executable: &Path) -> Result<(), String> {
    validate_engine(doc, "")
}

/// River observations are instantaneous and include the run's initial and closing instants.
pub(super) fn observation_axis(request: &ValidatedRequest) -> IntervalAxis {
    let mut axis = request.historical.clone();
    axis.bounds.extend(request.forecast.bounds.iter().cloned());
    axis
}

pub(super) fn soil_identity(
    selection: Option<&CalibrationDocument>,
) -> Result<Option<(String, u64)>, String> {
    selection
        .and_then(|selection| selection.soil.as_ref())
        .map(|path| digest_file(path))
        .transpose()
}

pub(super) struct AdditionalInputs {
    pub prepared: PreparedAdditionalForcing,
}

pub(super) fn capture(
    staging: &Path,
    request: &ValidatedRequest,
    observations: &ObservationInputs,
    registered: &[ObservationReplacement],
) -> Result<Option<AdditionalInputs>, String> {
    let Some(doc) = request
        .document
        .forcing
        .as_ref()
        .filter(|doc| !doc.mappings.is_empty())
    else {
        return Ok(None);
    };
    let reservoirs = doc
        .reservoir_schedules
        .as_ref()
        .map(|_| {
            crate::store::read_reservoir_schedules(
                &staging.join("sources/reservoir-schedules.toml"),
            )
            .map_err(|e| e.to_string())
        })
        .transpose()?;
    let wind_values = doc
        .wind_observations
        .as_ref()
        .map(|_| {
            crate::store::read_wind_observations(&staging.join("sources/wind-observations.toml"))
                .map_err(|e| e.to_string())
        })
        .transpose()?;
    let mut timeline: IntervalAxis = request.historical.clone();
    timeline
        .bounds
        .extend(request.forecast.bounds.iter().cloned());
    let hourly = observations.clone();
    let _ = registered;
    let prepared = crate::analysis::prepare_additional_forcing(
        &timeline,
        &doc.mappings,
        &hourly,
        reservoirs.as_ref(),
        wind_values.as_ref(),
    )
    .map_err(|e| e.to_string())?;
    Ok(Some(AdditionalInputs { prepared }))
}
