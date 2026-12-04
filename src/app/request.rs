use crate::store::PrecipitationQcPolicy;
use crate::store::{IdwSettings, IntervalAxis, RegularGridSpec, TimeInterval};
use chrono::{Duration, NaiveDateTime, Timelike};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub(super) struct RequestError {
    pub field: String,
    pub message: String,
}
impl std::fmt::Display for RequestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.field, self.message)
    }
}
impl std::error::Error for RequestError {}
fn invalid(field: &str, message: impl Into<String>) -> RequestError {
    RequestError {
        field: field.into(),
        message: message.into(),
    }
}
use crate::store::{HistoricalRainfall, PreparationDocument};
pub(super) struct ValidatedRequest {
    pub document: PreparationDocument,
    pub historical: IntervalAxis,
    pub forecast: IntervalAxis,
    pub request_bytes: Vec<u8>,
    pub grid: RegularGridSpec,
    pub interpolation: IdwSettings,
    pub qc: PrecipitationQcPolicy,
}
pub(super) fn timestamp(field: &str, value: &str) -> Result<NaiveDateTime, RequestError> {
    let time = NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S")
        .map_err(|_| invalid(field, "expected local YYYY-MM-DDTHH:MM:SS"))?;
    if value.len() != 19
        || time.format("%Y-%m-%dT%H:%M:%S").to_string() != value
        || time.minute() != 0
        || time.second() != 0
        || time.nanosecond() != 0
    {
        return Err(invalid(field, "expected hour-aligned local timestamp"));
    }
    Ok(time)
}
pub(super) fn axis(
    first: NaiveDateTime,
    last: NaiveDateTime,
    zone: &str,
    field: &str,
) -> Result<IntervalAxis, RequestError> {
    if first > last {
        return Err(invalid(field, "first endpoint is after last"));
    }
    let count = usize::try_from((last - first).num_hours())
        .ok()
        .and_then(|v| v.checked_add(1))
        .ok_or_else(|| invalid(field, "timeline size overflow"))?;
    let mut bounds = Vec::new();
    bounds
        .try_reserve_exact(count)
        .map_err(|_| invalid(field, "timeline allocation failed"))?;
    for index in 0..count {
        let end = first
            .checked_add_signed(Duration::hours(index as i64))
            .ok_or_else(|| invalid(field, "timestamp overflow"))?;
        let start = end
            .checked_sub_signed(Duration::hours(1))
            .ok_or_else(|| invalid(field, "timestamp overflow"))?;
        bounds.push(TimeInterval { start, end });
    }
    let axis = IntervalAxis {
        time_zone: zone.into(),
        bounds,
    };
    axis.validate().map_err(|e| invalid(field, e.to_string()))?;
    Ok(axis)
}
fn identifiers(field: &str, ids: &[String]) -> Result<(), RequestError> {
    let mut seen = std::collections::HashSet::new();
    if ids
        .iter()
        .any(|id| id.trim().is_empty() || !seen.insert(id))
    {
        return Err(invalid(field, "IDs must be nonempty and unique"));
    }
    Ok(())
}
fn resolve_file(
    workspace: &Path,
    field: &str,
    path: &mut PathBuf,
    directory: bool,
) -> Result<(), RequestError> {
    if path.as_os_str().is_empty() || path.to_string_lossy().trim().is_empty() {
        return Err(invalid(field, "path must be nonempty"));
    }
    *path = super::absolute(workspace, path);
    let metadata = std::fs::metadata(&*path)
        .map_err(|e| invalid(field, format!("{}: {e}", path.display())))?;
    if if directory {
        !metadata.is_dir()
    } else {
        !metadata.is_file()
    } {
        return Err(invalid(field, "wrong source resource kind"));
    }
    Ok(())
}
/// Return retained operation day horizons when its frozen hourly boundaries round-trip exactly.
pub fn retained_day_horizons(manifest: &crate::store::OperationManifest) -> Option<(u32, u32)> {
    let mut document = serde_json::to_value(&manifest.recipe.document).ok()?;
    if !compact_period(&mut document) {
        return None;
    }
    Some((
        u32::try_from(document["observed_horizon_days"].as_u64()?).ok()?,
        u32::try_from(document["forecast_horizon_days"].as_u64()?).ok()?,
    ))
}

pub(super) fn compact_period(value: &mut serde_json::Value) -> bool {
    let Some(reference) = value
        .get("reference_time")
        .and_then(|v| v.as_str())
        .and_then(|v| timestamp("reference_time", v).ok())
    else {
        return false;
    };
    let Some(first) = value
        .get("historical_first_end")
        .and_then(|v| v.as_str())
        .and_then(|v| timestamp("historical_first_end", v).ok())
    else {
        return false;
    };
    let Some(last) = value
        .get("forecast_last_end")
        .and_then(|v| v.as_str())
        .and_then(|v| timestamp("forecast_last_end", v).ok())
    else {
        return false;
    };
    let history = reference
        .date()
        .signed_duration_since(first.date())
        .num_days();
    let forecast = (last - reference - Duration::hours(1)).num_seconds();
    if first.time() != chrono::NaiveTime::MIN
        || history < 0
        || forecast <= 0
        || forecast % 86400 != 0
    {
        return false;
    }
    let (Ok(history), Ok(forecast)) = (u32::try_from(history), u32::try_from(forecast / 86400))
    else {
        return false;
    };
    let mut compact = value.clone();
    let object = compact.as_object_mut().unwrap();
    for key in [
        "step_seconds",
        "historical_first_end",
        "historical_last_end",
        "forecast_first_end",
        "forecast_last_end",
    ] {
        object.remove(key);
    }
    object.insert("observed_horizon_days".into(), history.into());
    object.insert("forecast_horizon_days".into(), forecast.into());
    let mut expanded = compact.clone();
    if expand_period(&mut expanded).is_err() || expanded != *value {
        return false;
    }
    *value = compact;
    true
}

pub(super) fn historical_start(
    reference: NaiveDateTime,
    days: Duration,
) -> Result<NaiveDateTime, RequestError> {
    reference
        .date()
        .and_hms_opt(0, 0, 0)
        .unwrap()
        .checked_sub_signed(days)
        .ok_or_else(|| invalid("observed_horizon_days", "timestamp overflow"))
}

// Authoring periods expand once; retained recipes keep explicit hourly bounds.
pub(super) fn expand_period(value: &mut serde_json::Value) -> Result<(), RequestError> {
    let object = value
        .as_object_mut()
        .ok_or_else(|| invalid("request", "expected object"))?;
    if !object.contains_key("observed_horizon_days")
        && !object.contains_key("forecast_horizon_days")
    {
        return Ok(());
    }
    for key in [
        "step_seconds",
        "historical_first_end",
        "historical_last_end",
        "forecast_first_end",
        "forecast_last_end",
    ] {
        if object.get(key).is_some_and(|v| !v.is_null()) {
            return Err(invalid(
                key,
                "cannot combine explicit boundaries with day horizons",
            ));
        }
    }
    let reference = timestamp(
        "reference_time",
        object
            .get("reference_time")
            .and_then(|v| v.as_str())
            .ok_or_else(|| invalid("reference_time", "required"))?,
    )?;
    let days = |key: &str| -> Result<Duration, RequestError> {
        let count = object
            .get(key)
            .and_then(|v| v.as_u64())
            .and_then(|v| i64::try_from(v).ok())
            .ok_or_else(|| invalid(key, "expected nonnegative integer days"))?;
        Duration::try_days(count).ok_or_else(|| invalid(key, "day horizon overflow"))
    };
    let history = days("observed_horizon_days")?;
    let forecast = days("forecast_horizon_days")?;
    let hfirst = historical_start(reference, history)?;
    let ffirst = reference
        .checked_add_signed(Duration::hours(1))
        .ok_or_else(|| invalid("reference_time", "timestamp overflow"))?;
    let flast = ffirst
        .checked_add_signed(forecast)
        .ok_or_else(|| invalid("forecast_horizon_days", "timestamp overflow"))?;
    object.remove("observed_horizon_days");
    object.remove("forecast_horizon_days");
    object.insert("step_seconds".into(), 3600.into());
    for (key, time) in [
        ("historical_first_end", hfirst),
        ("historical_last_end", reference),
        ("forecast_first_end", ffirst),
        ("forecast_last_end", flast),
    ] {
        if forecast != Duration::zero() || key.starts_with("historical_") {
            object.insert(
                key.into(),
                time.format("%Y-%m-%dT%H:%M:%S").to_string().into(),
            );
        }
    }
    Ok(())
}

pub(super) fn parse_request(request_bytes: Vec<u8>) -> Result<ValidatedRequest, RequestError> {
    let document = decode_request(&request_bytes)?;
    validate_document(document, request_bytes)
}

pub(super) fn decode_request(request_bytes: &[u8]) -> Result<PreparationDocument, RequestError> {
    decode_request_value(request_value(request_bytes)?)
}

pub(super) fn request_value(request_bytes: &[u8]) -> Result<serde_json::Value, RequestError> {
    let text = std::str::from_utf8(request_bytes)
        .map_err(|_| invalid("request", "expected UTF-8 TOML"))?;
    let raw: toml::Value = toml::from_str(text).map_err(|e| invalid("request", e.message()))?;
    serde_json::to_value(raw).map_err(|e| invalid("request", e.to_string()))
}

pub(super) fn decode_request_value(
    mut value: serde_json::Value,
) -> Result<PreparationDocument, RequestError> {
    expand_period(&mut value)?;
    serde_json::from_value(value).map_err(|e| invalid("request", e.to_string()))
}

fn timeline_endpoints(
    reference: &str,
    hfirst: &str,
    hlast: &str,
    ffirst: &str,
    flast: &str,
) -> Result<[NaiveDateTime; 4], RequestError> {
    let reference = timestamp("reference_time", reference)?;
    let hfirst = timestamp("historical_first_end", hfirst)?;
    let hlast = timestamp("historical_last_end", hlast)?;
    let ffirst = timestamp("forecast_first_end", ffirst)?;
    let flast = timestamp("forecast_last_end", flast)?;
    if reference != hlast || hlast.checked_add_signed(Duration::hours(1)) != Some(ffirst) {
        return Err(invalid(
            "timeline",
            "reference must end history and forecast must immediately follow",
        ));
    }
    if hfirst > hlast || ffirst > flast {
        return Err(invalid("timeline", "first endpoint is after last"));
    }
    Ok([hfirst, hlast, ffirst, flast])
}

/// Inclusive hourly labels for observed and forecast rainfall.
pub(super) fn validate_document(
    mut document: PreparationDocument,
    request_bytes: Vec<u8>,
) -> Result<ValidatedRequest, RequestError> {
    if document.scenarios.iter().any(|s| s.inputs.is_some()) {
        let original = document.clone();
        let mut scenarios = original.scenarios.clone();
        let mut representative = None;
        for scenario in &mut scenarios {
            let mut resolved = original.clone();
            if let Some(inputs) = &scenario.inputs {
                inputs
                    .validate()
                    .map_err(|e| invalid("scenarios.inputs", e))?;
                inputs.apply(&mut resolved);
            }
            let replacements = scenario
                .inputs
                .as_ref()
                .and_then(|s| s.replacements.clone());
            scenario.inputs = Some(crate::store::ScenarioInputs::resolved(
                &resolved,
                replacements,
            ));
            if representative.is_none() {
                representative = Some(resolved);
            }
        }
        document =
            representative.ok_or_else(|| invalid("scenarios", "empty scenario selection"))?;
        document.scenarios = scenarios;
    }
    crate::model::definition(&document.engine.definition)
        .map_err(|e| invalid("engine.definition", e))?;
    if document.step_seconds != 3600 {
        return Err(invalid("step_seconds", "only hourly steps are qualified"));
    }
    document
        .time_zone
        .parse::<chrono_tz::Tz>()
        .map_err(|_| invalid("time_zone", "unknown IANA timezone"))?;
    let hfirst = timestamp("historical_first_end", &document.historical_first_end)?;
    let hlast = timestamp("historical_last_end", &document.historical_last_end)?;
    if document.reference_time != document.historical_last_end {
        return Err(invalid(
            "reference_time",
            "must end the historical interval",
        ));
    }
    let forecast_endpoints = match (&document.forecast_first_end, &document.forecast_last_end) {
        (Some(first), Some(last)) => {
            let [_, _, first, last] = timeline_endpoints(
                &document.reference_time,
                &document.historical_first_end,
                &document.historical_last_end,
                first,
                last,
            )?;
            Some((first, last))
        }
        (None, None) => None,
        _ => {
            return Err(invalid(
                "forecast",
                "supply both forecast interval endpoints or neither",
            ));
        }
    };
    if let Some(state) = &document.hot_start
        && let Some(value) = &state.save_at
    {
        let at = timestamp("hot_start.save_at", value)?;
        let final_end = document
            .forecast_last_end
            .as_deref()
            .map(|s| timestamp("forecast_last_end", s))
            .transpose()?
            .unwrap_or(hlast);
        if at <= hfirst - chrono::Duration::hours(1) || at > final_end {
            return Err(invalid(
                "hot_start.save_at",
                "state capture must follow a scenario interval; the committed engine overwrites its initial checkpoint",
            ));
        }
    }
    if let Some(forcing) = &document.forcing {
        forcing
            .mappings
            .validate()
            .map_err(|e| invalid("forcing.mappings", e.to_string()))?;
        if forcing
            .mappings
            .sites
            .iter()
            .any(|item| matches!(item.source, crate::store::RiverSource::Schedule { .. }))
            != forcing.reservoir_schedules.is_some()
            || forcing.mappings.wind.is_empty() == forcing.wind_observations.is_some()
        {
            return Err(invalid(
                "forcing",
                "select a canonical data file and matching mappings together",
            ));
        }
    }
    let historical = axis(hfirst, hlast, &document.time_zone, "historical")?;
    let forecast = if let Some((first, last)) = forecast_endpoints {
        axis(first, last, &document.time_zone, "forecast")?
    } else {
        IntervalAxis {
            time_zone: document.time_zone.clone(),
            bounds: Vec::new(),
        }
    };
    let mut combined = historical.clone();
    combined.bounds.extend(forecast.bounds.iter().cloned());
    combined
        .validate()
        .map_err(|e| invalid("timeline", e.to_string()))?;
    let grid = RegularGridSpec::new(document.grid.bbox, document.grid.resolution_degrees)
        .map_err(|e| invalid("grid", e.to_string()))?;
    let interpolation = IdwSettings {
        nearest_stations: document.interpolation.nearest_stations,
        power: document.interpolation.power,
    };
    interpolation
        .validate()
        .map_err(|e| invalid("interpolation", e.to_string()))?;
    let qc = document.qc.clone();
    if ![
        qc.high_threshold_mm,
        qc.sequence_lower_mm,
        qc.sequence_upper_mm,
    ]
    .iter()
    .all(|v| v.is_finite())
        || qc.high_threshold_mm < 0.
        || qc.sequence_lower_mm < 0.
        || qc.sequence_lower_mm >= qc.sequence_upper_mm
        || qc.sequence_min_length == 0
    {
        return Err(invalid(
            "qc",
            "invalid thresholds or minimum sequence length",
        ));
    }
    for (field, ids) in [
        ("observed.provider_codes", &document.observed.provider_codes),
        ("observed.station_ids", &document.observed.station_ids),
        ("observed.series_ids", &document.observed.series_ids),
        (
            "observed.replacement_ids",
            &document.observed.replacement_ids,
        ),
        ("levels.station_ids", &document.levels.station_ids),
    ] {
        identifiers(field, ids)?;
    }
    if matches!(
        document.observed.historical_rainfall,
        HistoricalRainfall::Stations
    ) && document.observed.provider_codes.is_empty()
        && document.observed.station_ids.is_empty()
    {
        return Err(invalid(
            "observed",
            "select at least one provider or station",
        ));
    }
    if let HistoricalRainfall::ChuaStations {
        collection,
        datasets,
    } = &document.observed.historical_rainfall
    {
        identifiers("observed.historical_rainfall.datasets", datasets)?;
        if collection.as_os_str().is_empty() || datasets.is_empty() {
            return Err(invalid(
                "observed.historical_rainfall",
                "select a Chua collection and rainfall datasets",
            ));
        }
        if !document.observed.provider_codes.is_empty()
            || !document.observed.station_ids.is_empty()
            || !document.observed.series_ids.is_empty()
            || !document.observed.replacement_ids.is_empty()
            || document.observed.revision.is_some()
            || !document.levels.station_ids.is_empty()
            || document
                .forcing
                .as_ref()
                .is_some_and(|f| !f.mappings.is_empty())
        {
            return Err(invalid(
                "observed",
                "Chua station rainfall uses dataset selectors and run edits; hydraulic observation/reference selections are not supported in this slice",
            ));
        }
    }
    if let HistoricalRainfall::Imerg { object_ids } = &document.observed.historical_rainfall {
        identifiers("observed.historical_rainfall.object_ids", object_ids)?;
        if object_ids.iter().any(|id| {
            id.len() > 128
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        }) {
            return Err(invalid(
                "observed.historical_rainfall.object_ids",
                "invalid registered object ID",
            ));
        }
        if object_ids.is_empty() {
            return Err(invalid(
                "observed.historical_rainfall",
                "select at least one IMERG object",
            ));
        }
    }
    if document.engine.omp_threads == 0 {
        return Err(invalid(
            "engine.omp_threads",
            "thread count must be positive",
        ));
    }
    if document.scenarios.is_empty() {
        return Err(invalid("scenarios", "select at least one scenario"));
    }
    let mut scenario_ids = std::collections::HashSet::new();
    for scenario in &document.scenarios {
        let id = scenario.id.as_bytes();
        if id.is_empty()
            || id.len() > 64
            || !id[0].is_ascii_alphanumeric()
            || id
                .iter()
                .any(|c| !c.is_ascii_alphanumeric() && *c != b'_' && *c != b'-')
            || !scenario_ids.insert(&scenario.id)
        {
            return Err(invalid(
                "scenarios.id",
                "IDs must be unique and match [A-Za-z0-9][A-Za-z0-9_-]{0,63}",
            ));
        }
        if scenario
            .asset_id
            .as_ref()
            .is_some_and(|id| id.trim().is_empty())
            || (scenario.asset_id.is_some() && scenario.base.is_some())
        {
            return Err(invalid(
                "scenarios",
                "select zero, one forecast asset or one earlier scenario",
            ));
        }
        if let Some(base) = &scenario.base
            && (base == &scenario.id || !scenario_ids.contains(base))
        {
            return Err(invalid(
                "scenarios.base",
                "base must name an earlier scenario",
            ));
        }
        for edit in &scenario.edits {
            edit.validate().map_err(|e| invalid("scenarios.edits", e))?;
        }
    }
    Ok(ValidatedRequest {
        document,
        historical,
        forecast,
        request_bytes,
        grid,
        interpolation,
        qc,
    })
}

pub(super) fn read_request(
    workspace: &Path,
    request_file: &Path,
) -> Result<ValidatedRequest, RequestError> {
    let request_bytes =
        std::fs::read(request_file).map_err(|e| invalid("request", e.to_string()))?;
    resolve_request(workspace, parse_request(request_bytes)?)
}

pub(super) fn resolve_request(
    workspace: &Path,
    mut accepted: ValidatedRequest,
) -> Result<ValidatedRequest, RequestError> {
    if accepted
        .document
        .scenarios
        .iter()
        .all(|s| s.inputs.is_some())
        && !accepted.document.scenarios.is_empty()
    {
        let original = accepted.document.clone();
        let mut scenarios = original.scenarios.clone();
        for scenario in &mut scenarios {
            let overrides = scenario.inputs.take().expect("resolved scenario overrides");
            let mut doc = original.clone();
            overrides.apply(&mut doc);
            let mut selected = scenario.clone();
            selected.inputs = None;
            selected.base = None;
            doc.scenarios = vec![selected];
            let resolved = resolve_request(workspace, validate_document(doc, Vec::new())?)?;
            scenario.inputs = Some(crate::store::ScenarioInputs::resolved(
                &resolved.document,
                overrides.replacements,
            ));
        }
        let mut representative = original;
        scenarios[0]
            .inputs
            .as_ref()
            .expect("resolved input")
            .apply(&mut representative);
        representative.scenarios = scenarios;
        return validate_document(representative, accepted.request_bytes);
    }
    let document = &mut accepted.document;
    if let HistoricalRainfall::ChuaStations { collection, .. } =
        &mut document.observed.historical_rainfall
    {
        resolve_file(
            workspace,
            "observed.historical_rainfall.collection",
            collection,
            true,
        )?;
    } else {
        resolve_file(
            workspace,
            "observed.path",
            &mut document.observed.path,
            false,
        )?;
    }
    resolve_file(
        workspace,
        "geometry.mini_gtp",
        &mut document.geometry.mini_gtp,
        false,
    )?;
    resolve_file(
        workspace,
        "engine.executable",
        &mut document.engine.executable,
        false,
    )?;
    resolve_file(
        workspace,
        "engine.input_dir",
        &mut document.engine.input_dir,
        true,
    )?;
    if let Some(forcing) = &mut document.forcing {
        for (field, path) in [
            (
                "forcing.reservoir_schedules",
                &mut forcing.reservoir_schedules,
            ),
            ("forcing.wind_observations", &mut forcing.wind_observations),
        ] {
            if let Some(path) = path {
                resolve_file(workspace, field, path, false)?;
            }
        }
    }
    if let Some(soil) = document
        .calibration
        .as_mut()
        .and_then(|value| value.soil.as_mut())
    {
        resolve_file(workspace, "calibration.soil", soil, false)?;
    }
    if let Some(state) = document
        .hot_start
        .as_mut()
        .and_then(|value| value.use_bundle.as_mut())
    {
        resolve_file(workspace, "hot_start.use_bundle", state, true)?;
    }
    if document
        .scenarios
        .iter()
        .any(|scenario| scenario.asset_id.is_some())
    {
        resolve_file(
            workspace,
            "forecasts.catalog",
            &mut document.forecasts.catalog,
            false,
        )?;
    } else {
        if document.forecasts.catalog.as_os_str().is_empty()
            || document
                .forecasts
                .catalog
                .to_string_lossy()
                .trim()
                .is_empty()
        {
            return Err(invalid("forecasts.catalog", "path must be nonempty"));
        }
        document.forecasts.catalog = super::absolute(workspace, &document.forecasts.catalog);
    }
    Ok(accepted)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request_text() -> String {
        r#"time_zone = "America/Sao_Paulo"
reference_time = "2026-07-20T00:00:00"
step_seconds = 3600
historical_first_end = "2026-07-10T00:00:00"
historical_last_end = "2026-07-20T00:00:00"
forecast_first_end = "2026-07-20T01:00:00"
forecast_last_end = "2026-07-25T01:00:00"
[observed]
path = "observations"
provider_codes = ["ana"]
station_ids = []
replacement_ids = []
[geometry]
mini_gtp = "MINI.gtp"
[grid]
bbox = [-58.95016,-34.40217,-48.85759,-26.29721]
resolution_degrees = 0.1
[interpolation]
nearest_stations = 5
power = 2.0
[qc]
high_threshold_mm = 50.0
sequence_lower_mm = 0.0
sequence_upper_mm = 1.0
sequence_min_length = 5
[levels]
station_ids = []
[engine]
executable = "engine"
input_dir = "Input"
omp_threads = 1
[forecasts]
catalog = "missing-forecast-assets"
[[scenarios]]
id = "zero"
"#
        .into()
    }
    fn v2_text() -> String {
        let mut text = request_text();
        for line in request_text().lines().filter(|line| {
            line.starts_with("step_seconds")
                || line.starts_with("historical_")
                || line.starts_with("forecast_")
        }) {
            text = text.replace(&format!("{line}\n"), "");
        }
        text.replacen(
            "[observed]",
            "observed_horizon_days = 10\nforecast_horizon_days = 5\n[observed]",
            1,
        )
    }
    #[test]
    fn reference_horizons_preserve_legacy_labels_and_reject_invalid_periods() {
        let valid = parse_request(v2_text().into_bytes()).unwrap();
        let legacy = parse_request(request_text().into_bytes()).unwrap();
        assert_eq!(valid.historical, legacy.historical);
        assert_eq!(valid.forecast, legacy.forecast);
        assert_eq!(
            serde_json::to_value(&valid.document).unwrap(),
            serde_json::to_value(&legacy.document).unwrap()
        );
        assert_eq!(valid.historical.bounds.len(), 241);
        assert_eq!(valid.forecast.bounds.len(), 121);
        let nonmidnight = parse_request(
            v2_text()
                .replace("2026-07-20T00:00:00", "2026-07-20T06:00:00")
                .into_bytes(),
        )
        .unwrap();
        assert_eq!(nonmidnight.historical.bounds.len(), 247);
        assert_eq!(nonmidnight.forecast.bounds.len(), 121);
        let zero_history = parse_request(
            v2_text()
                .replace("observed_horizon_days = 10", "observed_horizon_days = 0")
                .into_bytes(),
        )
        .unwrap();
        assert_eq!(zero_history.historical.bounds.len(), 1);
        for text in [
            v2_text().replace("observed_horizon_days = 10", "observed_horizon_days = -1"),
            v2_text().replace(
                "observed_horizon_days = 10",
                "observed_horizon_days = 9223372036854775807",
            ),
            v2_text().replace(
                "forecast_horizon_days = 5",
                "forecast_horizon_days = 9223372036854775807",
            ),
            v2_text().replace("[observed]", "step_seconds = 3600\n[observed]"),
            v2_text().replace(
                "[observed]",
                "historical_first_end = \"2026-07-10T00:00:00\"\n[observed]",
            ),
        ] {
            assert!(parse_request(text.into_bytes()).is_err());
        }
        for reference in [
            "2026-03-08T02:00:00",
            "2026-11-01T01:00:00",
            "2026-03-09T00:00:00",
        ] {
            let text = v2_text()
                .replace("America/Sao_Paulo", "America/New_York")
                .replace("2026-07-20T00:00:00", reference);
            assert!(parse_request(text.into_bytes()).is_err());
        }
        let mut value = serde_json::to_value(valid.document).unwrap();
        assert!(compact_period(&mut value));
        assert_eq!(value["observed_horizon_days"], 10);
        let mut arbitrary = serde_json::to_value(nonmidnight.document).unwrap();
        arbitrary["historical_first_end"] = "2026-07-10T01:00:00".into();
        let original = arbitrary.clone();
        let remained_explicit = !compact_period(&mut arbitrary);
        assert!(remained_explicit);
        assert_eq!(arbitrary, original);
    }
    #[test]
    fn historical_rainfall_selection_is_explicit_and_requires_unique_imerg_objects() {
        let stations = parse_request(request_text().into_bytes()).unwrap();
        assert_eq!(
            stations.document.observed.historical_rainfall,
            HistoricalRainfall::Stations
        );
        let text = request_text().replace("[observed]", "[observed]\nhistorical_rainfall = { kind = \"imerg\", object_ids = [\"day-1\", \"day-2\"] }");
        let imerg = parse_request(text.clone().into_bytes()).unwrap();
        let expected = HistoricalRainfall::Imerg {
            object_ids: vec!["day-1".into(), "day-2".into()],
        };
        assert_eq!(imerg.document.observed.historical_rainfall, expected);
        assert!(parse_request(text.replace("[\"day-1\", \"day-2\"]", "[]").into_bytes()).is_err());
        assert!(parse_request(text.replace("\"day-2\"", "\"day-1\"").into_bytes()).is_err());
    }
    #[test]
    fn retained_day_horizons_require_exact_frozen_hourly_boundaries() {
        let preparation = decode_request(v2_text().as_bytes()).unwrap();
        let mut manifest = crate::store::OperationManifest {
            preparation_sha256: None,
            state: "completed".into(),
            recipe: {
                let mut recipe: crate::store::ExecutionRecipe = toml::from_str(
                    &std::fs::read_to_string("tests/fixtures/recipe.toml").expect("recipe fixture"),
                )
                .unwrap();
                recipe.document = preparation;
                recipe
            },
            inputs: vec![],
            scenarios: vec![],
            created_at: String::new(),
            finished_at: None,
            error: None,
        };
        assert_eq!(retained_day_horizons(&manifest), Some((10, 5)));
        manifest.recipe.document.forecast_last_end = Some("2026-07-25T00:00:00".into());
        assert_eq!(retained_day_horizons(&manifest), None);
        manifest.recipe.document.reference_time = "invalid".into();
        assert_eq!(retained_day_horizons(&manifest), None);
    }
    #[test]
    fn saved_axis_and_paths_are_explicit_and_zero_needs_no_forecast_catalog() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("observations"), b"fixture").unwrap();
        for file in ["MINI.gtp", "engine"] {
            std::fs::write(dir.path().join(file), b"fixture").unwrap();
        }
        std::fs::create_dir(dir.path().join("Input")).unwrap();
        let path = dir.path().join("request.toml");
        std::fs::write(&path, request_text()).unwrap();
        let valid = read_request(dir.path(), &path).unwrap();
        assert_eq!(valid.historical.bounds.len(), 241);
        assert_eq!(valid.forecast.bounds.len(), 121);
        assert_eq!(
            valid.historical.bounds.last().unwrap().end,
            valid.forecast.bounds[0].start
        );
        assert_eq!(valid.document.engine.executable, dir.path().join("engine"));
        if valid.document.forecasts.catalog.exists() {
            panic!("zero forecast created a catalog");
        }
        assert!(valid.document.observed.series_ids.is_empty());
        for text in [
            request_text().replace("step_seconds = 3600", "step_seconds = 1800"),
            request_text().replace(
                "reference_time = \"2026-07-20T00:00:00\"",
                "reference_time = \"2026-07-20T01:00:00\"",
            ),
            request_text().replace(
                "forecast_first_end = \"2026-07-20T01:00:00\"",
                "forecast_first_end = \"2026-07-20T02:00:00\"",
            ),
            request_text().replace(
                "resolution_degrees = 0.1",
                "resolution_degrees = 0.1\nfuture_key = 1",
            ),
            request_text().replace("replacement_ids = []\n", ""),
            request_text().replace("replacement_ids = []", "replacement_ids = [\"r\",\"r\"]"),
            request_text().replace("id = \"zero\"", "id = \"../escape\""),
            request_text().replace("id = \"zero\"", "id = \"zero\"\nbase = \"zero\""),
            request_text().replace(
                "id = \"zero\"",
                "id = \"zero\"\nasset_id = \"x\"\nbase = \"other\"",
            ),
            request_text().replace("sequence_upper_mm = 1.0", "sequence_upper_mm = 0.0"),
            request_text().replace("omp_threads = 1", "omp_threads = 0"),
            request_text().replace("power = 2.0", "power = nan"),
        ] {
            std::fs::write(&path, text).unwrap();
            assert!(read_request(dir.path(), &path).is_err());
        }
        if dir.path().join("missing-forecast-assets").exists() {
            panic!("invalid requests created a catalog");
        }
    }
    #[test]
    fn initial_state_capture_is_rejected_during_request_validation() {
        let base = request_text();
        let initial = format!("{base}\n[hot_start]\nsave_at=\"2026-07-09T23:00:00\"\n");
        let error = parse_request(initial.into_bytes()).err().unwrap();
        assert_eq!(error.field, "hot_start.save_at");
        assert!(error.message.contains("overwrites its initial"));
        let first_end = format!("{base}\n[hot_start]\nsave_at=\"2026-07-10T00:00:00\"\n");
        assert!(parse_request(first_end.into_bytes()).is_ok());
    }
}
