mod files;
mod relational;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, File, OpenOptions};
use std::path::Path;
use std::path::PathBuf;

use chrono::{Datelike, NaiveDateTime, TimeZone, Timelike};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservationError(pub String);
impl std::fmt::Display for ObservationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ObservationError {}
fn error(message: impl Into<String>) -> ObservationError {
    ObservationError(message.into())
}
fn validate_time(value: NaiveDateTime, context: &str) -> Result<(), ObservationError> {
    if value.nanosecond() != 0 || value.year() < 0 || value.year() > 9999 {
        return Err(error(format!(
            "{context}: timestamp must have whole seconds and a four-digit year"
        )));
    }
    Ok(())
}
fn nonempty(value: &str, context: &str) -> Result<(), ObservationError> {
    if value.trim().is_empty() {
        Err(error(format!("{context}: empty value")))
    } else {
        Ok(())
    }
}
fn finite(value: f64, context: &str) -> Result<(), ObservationError> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(error(format!("{context}: nonfinite value")))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Station {
    pub station_id: String,
    pub provider_code: String,
    pub station_code: String,
    pub name: String,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ObservationSeries {
    pub series_id: String,
    pub station_id: String,
    pub variable: String,
    pub state: String,
    pub unit: String,
    pub interval_seconds: Option<i64>,
    pub created_at: NaiveDateTime,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum ObservationValue {
    RainMm(f64),
    FlowM3s(f64),
    LevelCm(i32),
}
pub(crate) type ProviderSamples = Vec<(NaiveDateTime, ObservationValue)>;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ObservationSample {
    pub series_id: String,
    pub observed_at: NaiveDateTime,
    pub value: Option<ObservationValue>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplacementKind {
    Point,
    Period,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(into = "ReplacementRecord", try_from = "ReplacementRecord")]
pub struct ObservationReplacement {
    pub replacement_id: String,
    pub station_id: String,
    pub variable: String,
    pub kind: ReplacementKind,
    pub start_at: NaiveDateTime,
    pub end_at: Option<NaiveDateTime>,
    pub value: Option<f64>,
    #[serde(default)]
    pub reason: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReplacementRecord {
    replacement_id: String,
    station_id: String,
    variable: String,
    kind: ReplacementKind,
    start_at: NaiveDateTime,
    end_at: Option<NaiveDateTime>,
    #[serde(default)]
    reason: String,
    action: ReplacementAction,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<f64>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ReplacementAction {
    Exclude,
    Replace,
}
impl From<ObservationReplacement> for ReplacementRecord {
    fn from(v: ObservationReplacement) -> Self {
        Self {
            replacement_id: v.replacement_id,
            station_id: v.station_id,
            variable: v.variable,
            kind: v.kind,
            start_at: v.start_at,
            end_at: v.end_at,
            reason: v.reason,
            action: if v.value.is_some() {
                ReplacementAction::Replace
            } else {
                ReplacementAction::Exclude
            },
            value: v.value,
        }
    }
}
impl TryFrom<ReplacementRecord> for ObservationReplacement {
    type Error = String;
    fn try_from(v: ReplacementRecord) -> Result<Self, String> {
        if !matches!(
            (&v.action, v.value),
            (ReplacementAction::Exclude, None) | (ReplacementAction::Replace, Some(_))
        ) {
            return Err("exclude must omit a value; replace requires a value".into());
        }
        Ok(Self {
            replacement_id: v.replacement_id,
            station_id: v.station_id,
            variable: v.variable,
            kind: v.kind,
            start_at: v.start_at,
            end_at: v.end_at,
            reason: v.reason,
            value: v.value,
        })
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StationOffset {
    pub station_id: String,
    pub mini_id: i64,
    pub offset_m: f64,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ObservationInputs {
    pub stations: Vec<Station>,
    pub series: Vec<ObservationSeries>,
    pub samples: Vec<ObservationSample>,
    pub replacements: Vec<ObservationReplacement>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub excluded_rain: std::collections::BTreeSet<(String, NaiveDateTime)>,
}
/// Source identity and request provenance associated with an observation registration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservationProvenance {
    pub provider: String,
    pub station_id: String,
    pub variables: Vec<String>,
    pub request_start: Option<chrono::NaiveDate>,
    pub request_end: Option<chrono::NaiveDate>,
    pub reference_time: String,
    pub source_kind: String,
    pub sha256: String,
    pub byte_length: u64,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ObservationBatch {
    pub stations: Vec<Station>,
    pub series: Vec<ObservationSeries>,
    pub samples: Vec<ObservationSample>,
    pub replacements: Vec<ObservationReplacement>,
    pub offsets: Vec<StationOffset>,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ObservationSelection {
    pub provider_codes: Vec<String>,
    pub station_ids: Vec<String>,
}

fn validate_station(s: &Station) -> Result<(), ObservationError> {
    for value in [&s.station_id, &s.provider_code, &s.station_code, &s.name] {
        nonempty(value, "station")?;
    }
    match (s.latitude, s.longitude) {
        (None, None) => Ok(()),
        (Some(lat), Some(lon))
            if lat.is_finite()
                && lon.is_finite()
                && (-90.0..=90.0).contains(&lat)
                && (-180.0..=180.0).contains(&lon) =>
        {
            Ok(())
        }
        _ => Err(error(format!(
            "station {}: invalid coordinates",
            s.station_id
        ))),
    }
}
fn validate_series(s: &ObservationSeries) -> Result<(), ObservationError> {
    validate_time(s.created_at, &s.series_id)?;
    nonempty(&s.series_id, "series ID")?;
    nonempty(&s.station_id, "series station")?;
    if !matches!(s.state.as_str(), "approved" | "curated" | "raw")
        || !matches!(
            (s.variable.as_str(), s.unit.as_str(), s.interval_seconds),
            ("rain", "mm", Some(3600)) | ("level", "cm", None) | ("flow", "m3/s", None)
        )
    {
        return Err(error(format!("series {}: invalid metadata", s.series_id)));
    }
    Ok(())
}
fn validate_sample(s: &ObservationSample, variable: &str) -> Result<(), ObservationError> {
    validate_time(s.observed_at, &s.series_id)?;
    nonempty(&s.series_id, "sample series")?;
    match (&s.value, variable) {
        (None, _) | (Some(ObservationValue::LevelCm(_)), "level") => Ok(()),
        (Some(ObservationValue::RainMm(v)), "rain")
        | (Some(ObservationValue::FlowM3s(v)), "flow") => {
            finite(*v, &format!("sample {} {}", s.series_id, s.observed_at))
        }
        _ => Err(error(format!(
            "sample {} {}: value disagrees with series variable",
            s.series_id, s.observed_at
        ))),
    }
}
pub fn validate_replacement(r: &ObservationReplacement) -> Result<(), ObservationError> {
    validate_time(r.start_at, &r.replacement_id)?;
    if let Some(end) = r.end_at {
        validate_time(end, &r.replacement_id)?;
    }
    nonempty(&r.replacement_id, "replacement ID")?;
    nonempty(&r.station_id, "replacement station")?;
    if !matches!(r.variable.as_str(), "rain" | "flow" | "level")
        || (r.kind == ReplacementKind::Point && r.end_at.is_some())
        || r.end_at.is_some_and(|end| end <= r.start_at)
    {
        return Err(error(format!(
            "replacement {}: invalid bounds or variable",
            r.replacement_id
        )));
    }
    if let Some(v) = r.value {
        finite(v, &format!("replacement {}", r.replacement_id))?;
    }
    Ok(())
}
fn validate_offset(o: &StationOffset) -> Result<(), ObservationError> {
    nonempty(&o.station_id, "offset station")?;
    finite(o.offset_m, "offset")?;
    if o.mini_id <= 0 {
        return Err(error(format!("offset {}: invalid mini ID", o.station_id)));
    }
    Ok(())
}

/// A reference line, in centimetres; it is independent of model offsets.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LevelReference {
    pub station_id: String,
    pub kind: String,
    pub date: Option<chrono::NaiveDate>,
    pub level_cm: f64,
}

/// A station and its explicitly supplied model offset, if present.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StationLocation {
    pub station: Station,
    pub offset: Option<StationOffset>,
}

fn validate_level_references(references: &[LevelReference]) -> Result<(), ObservationError> {
    let mut keys = HashSet::new();
    for r in references {
        nonempty(&r.station_id, "reference station")?;
        finite(r.level_cm, "reference level")?;
        let level_key = if r.kind == "historical" && r.level_cm != 0.0 {
            r.level_cm.to_bits()
        } else {
            0
        };
        if !keys.insert((r.station_id.clone(), r.kind.clone(), r.date, level_key)) {
            return Err(error("duplicate reference key"));
        }
        if !matches!(
            (r.kind.as_str(), r.date),
            ("attention" | "alert" | "flood" | "severe", None) | ("historical", Some(_))
        ) {
            return Err(error("invalid reference kind/date"));
        }
    }
    Ok(())
}

#[derive(Clone)]
struct Manifest {
    time_zone: String,
    revision: i64,
}
#[derive(Clone, PartialEq, Eq, Hash)]
struct InventoryVariable {
    station_id: String,
    variable: String,
}
#[derive(Clone, PartialEq, Eq, Hash)]
struct Coverage {
    station_id: String,
    variables_key: String,
    day: chrono::NaiveDate,
}
#[derive(Clone, PartialEq, Eq, Hash)]
struct Flag {
    series_id: String,
    observed_at: NaiveDateTime,
    reason: String,
}
#[derive(Clone, Default, PartialEq)]
struct Metadata {
    stations: Vec<Station>,
    series: Vec<ObservationSeries>,
    replacements: Vec<ObservationReplacement>,
    offsets: Vec<StationOffset>,
    references: Vec<LevelReference>,
    variables: Vec<InventoryVariable>,
    flags: Vec<Flag>,
    coverage: Vec<Coverage>,
    partial_coverage: super::AnaPartialCoverage,
    provenance: Vec<ObservationProvenance>,
}
impl Metadata {
    fn normalize(&mut self) {
        self.stations
            .sort_by(|a, b| a.station_id.cmp(&b.station_id));
        self.series.sort_by(|a, b| a.series_id.cmp(&b.series_id));
        self.offsets.sort_by(|a, b| a.station_id.cmp(&b.station_id));
        self.references.sort_by(|a, b| {
            (&a.station_id, &a.kind, a.date)
                .cmp(&(&b.station_id, &b.kind, b.date))
                .then_with(|| a.level_cm.total_cmp(&b.level_cm))
        });
        self.variables
            .sort_by(|a, b| (&a.station_id, &a.variable).cmp(&(&b.station_id, &b.variable)));
        self.flags.sort_by(|a, b| {
            (&a.series_id, a.observed_at, &a.reason).cmp(&(&b.series_id, b.observed_at, &b.reason))
        });
        self.coverage.sort_by(|a, b| {
            (&a.station_id, &a.variables_key, a.day).cmp(&(&b.station_id, &b.variables_key, b.day))
        });
        for source in &mut self.provenance {
            source.variables.sort();
            source.variables.dedup();
        }
    }
}
fn io_error(e: impl std::fmt::Display) -> ObservationError {
    error(e.to_string())
}

struct PendingSeries {
    original: Option<Vec<ObservationSample>>,
    rows: Vec<ObservationSample>,
}

// Each operation holds the external process lock until every database handle is dropped.
pub struct ObservationStore {
    path: PathBuf,
    writable: bool,
    selected_revision: Option<i64>,
}

struct RegistryLock(File);
impl Drop for RegistryLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

struct Db {
    conn: turso::Connection,
    _db: turso::Database,
}
impl Db {
    fn open(path: &Path, writable: bool) -> Result<Self, ObservationError> {
        pollster::block_on(async {
            let db = turso::Builder::new_local(
                path.to_str()
                    .ok_or_else(|| error("database path is not UTF-8"))?,
            )
            .read_only(!writable)
            .build()
            .await
            .map_err(io_error)?;
            let conn = db.connect().map_err(io_error)?;
            conn.execute("PRAGMA foreign_keys=ON", ())
                .await
                .map_err(io_error)?;
            if writable {
                conn.execute("PRAGMA synchronous=FULL", ())
                    .await
                    .map_err(io_error)?;
            }
            Ok(Self { conn, _db: db })
        })
    }
    async fn checkpoint(&self) -> Result<(), ObservationError> {
        let mut rows = self
            .conn
            .query("PRAGMA wal_checkpoint(TRUNCATE)", ())
            .await
            .map_err(io_error)?;
        let row = rows
            .next()
            .await
            .map_err(io_error)?
            .ok_or_else(|| error("checkpoint returned no status"))?;
        if row.get_value(0).map_err(io_error)? != turso::Value::Integer(0) {
            return Err(error("checkpoint was busy"));
        }
        Ok(())
    }
}
impl ObservationStore {
    pub(super) fn checkpoint_catalog(path: &Path) -> Result<(), String> {
        Self::with_catalog(path, true, |connection| {
            pollster::block_on(async {
                let mut rows = connection
                    .query("PRAGMA wal_checkpoint(TRUNCATE)", ())
                    .await
                    .map_err(|error| error.to_string())?;
                let row = rows
                    .next()
                    .await
                    .map_err(|error| error.to_string())?
                    .ok_or("checkpoint returned no status")?;
                if row.get_value(0).map_err(|error| error.to_string())? != turso::Value::Integer(0)
                {
                    return Err("portable catalog checkpoint was busy".into());
                }
                Ok(())
            })
        })
    }
    pub(super) fn with_catalog<T>(
        path: &Path,
        writable: bool,
        operation: impl FnOnce(&turso::Connection) -> Result<T, String>,
    ) -> Result<T, String> {
        let store = Self {
            path: path.canonicalize().map_err(|error| error.to_string())?,
            writable,
            selected_revision: None,
        };
        let _guard = if writable {
            store.lock()
        } else {
            store.read_lock()
        }
        .map_err(|error| error.to_string())?;
        let database = Db::open(&store.path, writable).map_err(|error| error.to_string())?;
        pollster::block_on(relational::validate_structure(&database.conn))
            .map_err(|error| error.to_string())?;
        let result = operation(&database.conn);
        if writable {
            // Checkpoint maintenance cannot invalidate an acknowledged commit.
            let _ = pollster::block_on(database.checkpoint());
        }
        result
    }

    fn lock_path(&self) -> PathBuf {
        let mut name = self.path.as_os_str().to_os_string();
        name.push(".lock");
        name.into()
    }
    fn read_lock(&self) -> Result<RegistryLock, ObservationError> {
        let file = if self.writable {
            OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(self.lock_path())
        } else {
            File::open(self.lock_path())
        }
        .map_err(io_error)?;
        file.lock().map_err(io_error)?;
        Ok(RegistryLock(file))
    }
    fn lock(&self) -> Result<RegistryLock, ObservationError> {
        if !self.writable || self.selected_revision.is_some() {
            return Err(error("observation store is read-only"));
        }
        let guard = self.read_lock()?;
        files::recover_snapshot(&self.path)?;
        files::recover(&self.path, &self.observed_objects())?;
        Ok(guard)
    }
    pub fn create(path: &Path, time_zone: &str) -> Result<Self, ObservationError> {
        time_zone.parse::<chrono_tz::Tz>().map_err(io_error)?;
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent).map_err(io_error)?;
        }
        let store = Self {
            path: path.into(),
            writable: true,
            selected_revision: None,
        };
        let guard = store.lock()?;
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(io_error)?;
        let result = (|| {
            let db = Db::open(path, true)?;
            pollster::block_on(async {
                relational::create(&db.conn).await?;
                let mut random = [0u8; 32];
                getrandom::fill(&mut random).map_err(io_error)?;
                let identity: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
                db.conn
                    .execute("INSERT INTO registry VALUES (?1,?2)", (identity, time_zone))
                    .await
                    .map_err(io_error)?;
                db.conn
                    .execute("INSERT INTO observation_revision VALUES (1)", ())
                    .await
                    .map_err(io_error)?;
                Ok::<_, ObservationError>(())
            })
        })();
        if result.is_err() {
            let _ = fs::remove_file(path);
        }
        result?;
        drop(guard);
        Ok(store)
    }
    pub fn open_read_only(path: &Path) -> Result<Self, ObservationError> {
        Self::open(path, false, None)
    }
    pub fn open_writable(path: &Path) -> Result<Self, ObservationError> {
        Self::open(path, true, None)
    }
    pub fn open_revision(path: &Path, revision: i64) -> Result<Self, ObservationError> {
        Self::open(path, false, Some(revision))
    }
    fn open(
        path: &Path,
        writable: bool,
        selected_revision: Option<i64>,
    ) -> Result<Self, ObservationError> {
        if !path.is_file() {
            return Err(error("observation database does not exist"));
        }
        let store = Self {
            path: path.canonicalize().map_err(io_error)?,
            writable,
            selected_revision,
        };
        let guard = store.read_lock()?;
        let m = store.manifest()?;
        store.metadata(&m)?;
        let db = Db::open(&store.path, false)?;
        pollster::block_on(relational::validate_structure(&db.conn))?;
        pollster::block_on(db.conn.query("SELECT object_id,series_id,revision,first_at,last_at,sha256,byte_length FROM observation_dataset LIMIT 0", ())).map_err(io_error)?;
        if writable {
            files::recover_snapshot(&store.path)?;
            files::recover(&store.path, &store.observed_objects())?;
        }
        drop(guard);
        Ok(store)
    }
    /// Stable identity shared by this registry and its independent snapshots.
    pub fn registry_id(&self) -> Result<String, ObservationError> {
        let _guard = self.read_lock()?;
        self.registry_id_locked()
    }
    fn registry_id_locked(&self) -> Result<String, ObservationError> {
        let db = Db::open(&self.path, false)?;
        pollster::block_on(async {
            let mut rows = db
                .conn
                .query("SELECT id FROM registry", ())
                .await
                .map_err(io_error)?;
            let row = rows
                .next()
                .await
                .map_err(io_error)?
                .ok_or_else(|| error("missing registry identity"))?;
            let id = match row.get_value(0).map_err(io_error)? {
                turso::Value::Text(id) => id,
                _ => return Err(error("invalid registry identity")),
            };
            if id.len() != 64
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                || rows.next().await.map_err(io_error)?.is_some()
            {
                return Err(error("invalid registry identity"));
            }
            Ok(id)
        })
    }
    pub fn revision(&self) -> Result<i64, ObservationError> {
        let _guard = self.read_lock()?;
        Ok(self.manifest()?.revision)
    }
    pub fn time_zone(&self) -> Result<String, ObservationError> {
        let _guard = self.read_lock()?;
        Ok(self.manifest()?.time_zone.clone())
    }
    fn manifest(&self) -> Result<std::sync::Arc<Manifest>, ObservationError> {
        let db = Db::open(&self.path, false)?;
        pollster::block_on(async {
            let mut rows = match self.selected_revision {
                Some(id) => db.conn.query("SELECT r.id,g.time_zone FROM observation_revision r CROSS JOIN registry g WHERE r.id=?1", [id]).await,
                None => db.conn.query("SELECT r.id,g.time_zone FROM observation_revision r CROSS JOIN registry g ORDER BY r.id DESC LIMIT 1", ()).await,
            }.map_err(io_error)?;
            let row = rows
                .next()
                .await
                .map_err(io_error)?
                .ok_or_else(|| error("observation revision not found"))?;
            let revision = match row.get_value(0).map_err(io_error)? {
                turso::Value::Integer(v) => v,
                _ => return Err(error("invalid revision")),
            };
            let time_zone = match row.get_value(1).map_err(io_error)? {
                turso::Value::Text(v) => v,
                _ => return Err(error("invalid time zone")),
            };
            time_zone.parse::<chrono_tz::Tz>().map_err(io_error)?;
            Ok(std::sync::Arc::new(Manifest {
                revision,
                time_zone,
            }))
        })
    }
    fn metadata(&self, m: &Manifest) -> Result<std::sync::Arc<Metadata>, ObservationError> {
        let db = Db::open(&self.path, false)?;
        let meta = pollster::block_on(relational::read_metadata(&db.conn, m.revision))?;
        Ok(std::sync::Arc::new(meta))
    }
    fn samples_range(
        &self,
        m: &Manifest,
        key: &str,
        start: NaiveDateTime,
        end: NaiveDateTime,
    ) -> Result<Vec<ObservationSample>, ObservationError> {
        let db = Db::open(&self.path, false)?;
        let datasets =
            pollster::block_on(relational::datasets(&db.conn, key, start, end, m.revision))?;
        let mut result = BTreeMap::new();
        for dataset in datasets {
            let path = self
                .observed_objects()
                .join(format!("{}.nc", dataset.object_id));
            if super::digest_file(&path).map_err(io_error)? != (dataset.sha256, dataset.byte_length)
            {
                return Err(error("canonical observation object checksum mismatch"));
            }
            let samples = super::station_netcdf::read_station_samples(
                &path,
                key,
                &dataset.variable,
                &m.time_zone,
            )
            .map_err(io_error)?;
            if samples.first().map(|s| s.observed_at) != Some(dataset.first)
                || samples.last().map(|s| s.observed_at) != Some(dataset.last)
            {
                return Err(error("station object bounds differ from catalog"));
            }
            let zone = m.time_zone.parse::<chrono_tz::Tz>().map_err(io_error)?;
            for sample in samples {
                validate_sample(&sample, &dataset.variable)?;
                local_time(zone, sample.observed_at, key)?;
                if sample.observed_at >= start && sample.observed_at <= end {
                    result.insert(sample.observed_at, sample);
                }
            }
        }
        Ok(result.into_values().collect())
    }
    fn observed_objects(&self) -> PathBuf {
        self.path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("objects/observed")
    }
    fn stage_samples(
        &self,
        meta: &Metadata,
        revision: i64,
        rows: BTreeMap<String, Vec<ObservationSample>>,
        timezone: &str,
    ) -> Result<(Vec<relational::DatasetRecord>, Option<files::Installation>), ObservationError>
    {
        let mut installation = if rows.values().any(|samples| !samples.is_empty()) {
            Some(files::Installation::new(
                &self.path,
                &self.observed_objects(),
            )?)
        } else {
            None
        };
        let mut records = Vec::new();
        let database = Db::open(&self.path, false)?;
        let reserved =
            pollster::block_on(super::file_names::registered(&database.conn, "observed"))
                .map_err(io_error)?;
        for (series_id, mut samples) in rows {
            samples.sort_by_key(|s| s.observed_at);
            let series = meta
                .series
                .iter()
                .find(|s| s.series_id == series_id)
                .ok_or_else(|| error("unknown object series"))?;
            for batch in samples.chunks(super::station_netcdf::STATION_BATCH_ROWS) {
                let directory = self.observed_objects();
                fs::create_dir_all(&directory).map_err(io_error)?;
                let label: String = series_id
                    .chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() || c == '-' {
                            c
                        } else {
                            '_'
                        }
                    })
                    .take(80)
                    .collect();
                let label = format!(
                    "{label}-{}-{}",
                    batch[0].observed_at.format("%Y%m%dT%H%M%S"),
                    batch[batch.len() - 1].observed_at.format("%Y%m%dT%H%M%S")
                );
                loop {
                    let filename =
                        super::file_names::available(&directory, &label, "nc", &reserved)
                            .map_err(io_error)?;
                    let object_id = filename
                        .strip_suffix(".nc")
                        .expect("station extension")
                        .to_owned();
                    let staging = installation
                        .as_ref()
                        .expect("nonempty sample installation")
                        .staging_path(&object_id);
                    super::station_netcdf::write_station_samples(
                        &staging,
                        &series_id,
                        &series.variable,
                        timezone,
                        batch,
                    )
                    .map_err(io_error)?;
                    let (sha256, byte_length) = super::digest_file(&staging).map_err(io_error)?;
                    File::open(&staging)
                        .and_then(|f| f.sync_all())
                        .map_err(io_error)?;
                    let installed = directory.join(format!("{object_id}.nc"));
                    installation
                        .as_mut()
                        .expect("nonempty sample installation")
                        .before_install(&object_id)?;
                    match fs::hard_link(&staging, &installed) {
                        Ok(()) => (),
                        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                        Err(error) => return Err(io_error(error)),
                    }
                    super::sync_directory(&directory).map_err(io_error)?;
                    #[cfg(test)]
                    crash_at_revision(revision, "file");
                    records.push(relational::DatasetRecord {
                        object_id,
                        series_id: series_id.clone(),
                        variable: series.variable.clone(),
                        first: batch[0].observed_at,
                        last: batch[batch.len() - 1].observed_at,
                        revision,
                        sha256,
                        byte_length,
                    });
                    break;
                }
            }
        }
        Ok((records, installation))
    }

    fn samples(&self, m: &Manifest, key: &str) -> Result<Vec<ObservationSample>, ObservationError> {
        let start = chrono::NaiveDate::from_ymd_opt(0, 1, 1)
            .expect("valid")
            .and_hms_opt(0, 0, 0)
            .expect("valid");
        let end = chrono::NaiveDate::from_ymd_opt(9999, 12, 31)
            .expect("valid")
            .and_hms_opt(23, 59, 59)
            .expect("valid");
        self.samples_range(m, key, start, end)
    }
    fn publish(
        &self,
        m: &mut Manifest,
        meta: &Metadata,
        old: Option<&Metadata>,
        changed: BTreeMap<String, PendingSeries>,
        deltas: BTreeMap<String, Vec<ObservationSample>>,
    ) -> Result<(), ObservationError> {
        let revision = m
            .revision
            .checked_add(1)
            .ok_or_else(|| error("revision overflow"))?;
        let mut rows = deltas;
        for (key, pending) in changed {
            let prior: BTreeMap<_, _> = pending
                .original
                .unwrap_or_default()
                .into_iter()
                .map(|s| (s.observed_at, s))
                .collect();
            rows.entry(key).or_default().extend(
                pending
                    .rows
                    .into_iter()
                    .filter(|s| prior.get(&s.observed_at) != Some(s)),
            );
        }
        let (objects, _installation) = self.stage_samples(meta, revision, rows, &m.time_zone)?;
        let db = Db::open(&self.path, true)?;
        pollster::block_on(async {
            db.conn
                .execute("BEGIN IMMEDIATE", ())
                .await
                .map_err(io_error)?;
            let result = async {
                db.conn
                    .execute("INSERT INTO observation_revision VALUES (?1)", [revision])
                    .await
                    .map_err(io_error)?;
                relational::write_metadata(&db.conn, meta, old, revision).await?;
                #[cfg(test)]
                crash_at_revision(revision, "metadata");
                for object in &objects {
                    relational::write_dataset(&db.conn, object).await?;
                }
                #[cfg(test)]
                crash_at_revision(revision, "samples");
                db.conn.execute("COMMIT", ()).await.map_err(io_error)?;
                #[cfg(test)]
                crash_at_revision(revision, "committed");
                Ok::<_, ObservationError>(())
            }
            .await;
            if result.is_err() {
                let _ = db.conn.execute("ROLLBACK", ()).await;
            }
            result
        })?;
        // Fresh handles otherwise replay an accumulating WAL. The commit is
        // durable already; maintenance failure must not report it as rolled back.
        let _ = pollster::block_on(db.checkpoint());
        m.revision = revision;
        Ok(())
    }
    fn mutate<T>(
        &mut self,
        f: impl FnOnce(
            &Self,
            &Manifest,
            &mut Metadata,
            &mut BTreeMap<String, PendingSeries>,
        ) -> Result<T, ObservationError>,
    ) -> Result<T, ObservationError> {
        self.mutate_revision(f).map(|(value, _)| value)
    }
    fn mutate_revision<T>(
        &mut self,
        f: impl FnOnce(
            &Self,
            &Manifest,
            &mut Metadata,
            &mut BTreeMap<String, PendingSeries>,
        ) -> Result<T, ObservationError>,
    ) -> Result<(T, i64), ObservationError> {
        let _lock = self.lock()?;
        let mut m = (*self.manifest()?).clone();
        let mut meta = (*self.metadata(&m)?).clone();
        let old = meta.clone();
        let mut changed = BTreeMap::new();
        let result = f(self, &m, &mut meta, &mut changed)?;
        changed.retain(|_, p| p.original.as_ref().is_none_or(|old| old != &p.rows));
        meta.normalize();
        if meta != old || !changed.is_empty() {
            self.publish(&mut m, &meta, Some(&old), changed, BTreeMap::new())?;
        }
        Ok((result, m.revision))
    }
    fn pending_samples<'a>(
        &self,
        m: &Manifest,
        changed: &'a mut BTreeMap<String, PendingSeries>,
        id: &str,
        range: (NaiveDateTime, NaiveDateTime),
    ) -> Result<&'a mut Vec<ObservationSample>, ObservationError> {
        let key = id.to_owned();
        if !changed.contains_key(&key) {
            let rows = self.samples_range(m, &key, range.0, range.1)?;
            changed.insert(
                key.clone(),
                PendingSeries {
                    original: Some(rows.clone()),
                    rows,
                },
            );
        }
        Ok(&mut changed.get_mut(&key).expect("inserted partition").rows)
    }
}

fn insert_unique<T: Clone + PartialEq>(
    items: &mut Vec<T>,
    item: &T,
    idempotent: bool,
    key: impl Fn(&T) -> bool,
    label: &str,
) -> Result<(), ObservationError> {
    if let Some(existing) = items.iter().find(|v| key(v)) {
        if idempotent && existing == item {
            return Ok(());
        }
        return Err(error(format!("conflicting {label}")));
    }
    items.push(item.clone());
    Ok(())
}
fn register_value<T: Clone + PartialEq>(
    items: &mut Vec<T>,
    item: &T,
    idempotent: bool,
    revise: bool,
    key: impl Fn(&T) -> bool,
    label: &str,
) -> Result<(), ObservationError> {
    if revise && let Some(previous) = items.iter_mut().find(|value| key(value)) {
        *previous = item.clone();
        return Ok(());
    }
    insert_unique(items, item, idempotent, key, label)
}

fn local_time(
    zone: chrono_tz::Tz,
    at: NaiveDateTime,
    context: &str,
) -> Result<(), ObservationError> {
    validate_time(at, context)?;
    if zone.from_local_datetime(&at).single().is_none() {
        return Err(error(format!(
            "{context}: ambiguous or nonexistent local time {at}"
        )));
    }
    Ok(())
}
fn selected_replacements(
    meta: &Metadata,
    ids: &[String],
) -> Result<Vec<ObservationReplacement>, ObservationError> {
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    for id in ids {
        if !seen.insert(id) {
            return Err(error(format!("duplicate replacement {id}")));
        }
        result.push(
            meta.replacements
                .iter()
                .find(|r| r.replacement_id == *id)
                .ok_or_else(|| error(format!("unknown replacement {id}")))?
                .clone(),
        );
    }
    Ok(result)
}
impl ObservationStore {
    pub fn write_batch(&mut self, batch: &ObservationBatch) -> Result<(), ObservationError> {
        self.write_batch_inner(batch, false, false, false, &[])
    }
    pub fn ingest_batch(&mut self, batch: &ObservationBatch) -> Result<(), ObservationError> {
        self.write_batch_inner(batch, true, false, false, &[])
    }
    pub fn register_replacements(
        &mut self,
        replacements: Vec<ObservationReplacement>,
    ) -> Result<(), ObservationError> {
        self.write_batch_inner(
            &ObservationBatch {
                replacements,
                ..Default::default()
            },
            true,
            false,
            false,
            &[],
        )
    }
    pub(crate) fn replace_replacements(
        &mut self,
        replacements: Vec<ObservationReplacement>,
    ) -> Result<(), ObservationError> {
        self.write_batch_inner(
            &ObservationBatch {
                replacements,
                ..Default::default()
            },
            false,
            true,
            false,
            &[],
        )
    }
    /// Register a new scientific revision from canonical normalized values.
    /// Ordinary JSON intake retains its conflict-rejection semantics.
    pub fn register_canonical_batch(
        &mut self,
        batch: &ObservationBatch,
        sources: &[ObservationProvenance],
    ) -> Result<i64, ObservationError> {
        let mut keys = HashSet::new();
        if batch
            .samples
            .iter()
            .any(|sample| !keys.insert((&sample.series_id, sample.observed_at)))
        {
            return Err(error("duplicate normalized observation sample"));
        }
        self.write_batch_inner(batch, true, false, true, sources)?;
        self.revision()
    }
    fn write_batch_inner(
        &mut self,
        batch: &ObservationBatch,
        idempotent: bool,
        replace: bool,
        revise: bool,
        sources: &[ObservationProvenance],
    ) -> Result<(), ObservationError> {
        self.mutate(|store, m, meta, changed| {
            let zone = m.time_zone.parse::<chrono_tz::Tz>().map_err(io_error)?;
            if replace {
                meta.replacements.clear();
            }
            for s in &batch.stations {
                validate_station(s)?;
                if meta.stations.iter().any(|old| {
                    old.station_id == s.station_id
                        && (old.provider_code != s.provider_code
                            || old.station_code != s.station_code)
                }) {
                    return Err(error("station identity cannot be revised"));
                }
                if meta.stations.iter().any(|v| {
                    v.provider_code == s.provider_code
                        && v.station_code == s.station_code
                        && v.station_id != s.station_id
                }) {
                    return Err(error("duplicate provider station"));
                }
                register_value(
                    &mut meta.stations,
                    s,
                    idempotent,
                    revise,
                    |v| v.station_id == s.station_id,
                    "station",
                )?;
            }
            for s in &batch.series {
                validate_series(s)?;
                if meta
                    .series
                    .iter()
                    .any(|old| old.series_id == s.series_id && old != s)
                {
                    return Err(error("series identity and declaration cannot be revised"));
                }
                if !meta.stations.iter().any(|v| v.station_id == s.station_id) {
                    return Err(error("unknown series station"));
                }
                register_value(
                    &mut meta.series,
                    s,
                    idempotent,
                    revise,
                    |v| v.series_id == s.series_id,
                    "series",
                )?;
            }
            let mut ranges = BTreeMap::new();
            for sample in &batch.samples {
                let bounds = ranges
                    .entry(&sample.series_id)
                    .or_insert((sample.observed_at, sample.observed_at));
                bounds.0 = bounds.0.min(sample.observed_at);
                bounds.1 = bounds.1.max(sample.observed_at);
            }
            for s in &batch.samples {
                let series = meta
                    .series
                    .iter()
                    .find(|v| v.series_id == s.series_id)
                    .ok_or_else(|| error("unknown sample series"))?;
                validate_sample(s, &series.variable)?;
                let rain = series.variable == "rain";
                local_time(zone, s.observed_at, &s.series_id)?;
                let part = store.pending_samples(m, changed, &s.series_id, ranges[&s.series_id])?;
                match part.binary_search_by_key(&s.observed_at, |v| v.observed_at) {
                    Ok(i) if idempotent && part[i] == *s => {}
                    Ok(index) if revise => {
                        part[index] = s.clone();
                        if rain {
                            meta.flags.retain(|flag| {
                                flag.series_id != s.series_id || flag.observed_at != s.observed_at
                            });
                        }
                    }
                    Ok(_) => return Err(error("conflicting sample")),
                    Err(i) => part.insert(i, s.clone()),
                }
            }
            for r in &batch.replacements {
                validate_replacement(r)?;
                local_time(zone, r.start_at, &r.replacement_id)?;
                if let Some(end) = r.end_at {
                    local_time(zone, end, &r.replacement_id)?;
                }
                if !meta.stations.iter().any(|s| s.station_id == r.station_id) {
                    return Err(error("unknown replacement station"));
                }
                register_value(
                    &mut meta.replacements,
                    r,
                    idempotent,
                    revise,
                    |v| v.replacement_id == r.replacement_id,
                    "replacement",
                )?;
            }
            for o in &batch.offsets {
                validate_offset(o)?;
                if !meta.stations.iter().any(|s| s.station_id == o.station_id) {
                    return Err(error("unknown offset station"));
                }
                register_value(
                    &mut meta.offsets,
                    o,
                    idempotent,
                    revise,
                    |v| v.station_id == o.station_id,
                    "offset",
                )?;
            }
            for source in sources {
                let station = meta
                    .stations
                    .iter()
                    .find(|station| station.station_id == source.station_id)
                    .ok_or_else(|| error("unknown provenance station"))?;
                if source.provider != station.provider_code
                    || source.variables.is_empty()
                    || source
                        .variables
                        .iter()
                        .any(|variable| !matches!(variable.as_str(), "rain" | "flow" | "level"))
                    || source.request_start.is_some() != source.request_end.is_some()
                    || source
                        .request_start
                        .zip(source.request_end)
                        .is_some_and(|(a, b)| a > b)
                    || source.source_kind.trim().is_empty()
                    || source.byte_length == 0
                    || source.sha256.len() != 64
                    || source
                        .sha256
                        .bytes()
                        .any(|byte| !byte.is_ascii_hexdigit() || byte.is_ascii_uppercase())
                    || chrono::DateTime::parse_from_rfc3339(&source.reference_time).is_err()
                {
                    return Err(error("invalid canonical observation provenance"));
                }
                if !meta.provenance.contains(source) {
                    meta.provenance.push(source.clone());
                }
            }
            Ok(())
        })
    }
    pub fn read_station_offsets(
        &self,
        ids: &[String],
    ) -> Result<Vec<StationOffset>, ObservationError> {
        let _guard = self.read_lock()?;
        let meta = self.metadata(self.manifest()?.as_ref())?;
        Ok(ids
            .iter()
            .filter_map(|id| meta.offsets.iter().find(|v| v.station_id == *id).cloned())
            .collect())
    }
    pub fn load_replacements(
        &self,
        ids: &[String],
    ) -> Result<Vec<ObservationReplacement>, ObservationError> {
        let _guard = self.read_lock()?;
        selected_replacements(self.metadata(self.manifest()?.as_ref())?.as_ref(), ids)
    }
    pub(crate) fn read_station_selection(
        path: &Path,
        station: &str,
        interval: &super::IntervalAxis,
        ids: &[String],
    ) -> Result<(ObservationInputs, Vec<StationOffset>), ObservationError> {
        let store = Self::open_read_only(path)?;
        let selection = ObservationSelection {
            provider_codes: Vec::new(),
            station_ids: vec![station.to_owned()],
        };
        store.read_selection_inner(&selection, interval, ids, &[], Some(station))
    }
    pub fn read_selection(
        &self,
        selection: &ObservationSelection,
        interval: &super::IntervalAxis,
        ids: &[String],
    ) -> Result<(ObservationInputs, Vec<StationOffset>), ObservationError> {
        self.read_selection_with_stations(selection, interval, ids, &[])
    }
    pub fn read_selection_with_stations(
        &self,
        selection: &ObservationSelection,
        interval: &super::IntervalAxis,
        ids: &[String],
        extra: &[String],
    ) -> Result<(ObservationInputs, Vec<StationOffset>), ObservationError> {
        self.read_selection_inner(selection, interval, ids, extra, None)
    }
    fn read_selection_inner(
        &self,
        selection: &ObservationSelection,
        interval: &super::IntervalAxis,
        ids: &[String],
        extra: &[String],
        projected: Option<&str>,
    ) -> Result<(ObservationInputs, Vec<StationOffset>), ObservationError> {
        let _guard = self.read_lock()?;
        if selection.provider_codes.is_empty() && selection.station_ids.is_empty() {
            return Err(error("selection requires providers or stations"));
        }
        let _ = projected;
        interval.validate().map_err(io_error)?;
        let m = self.manifest()?;
        let meta = self.metadata(&m)?;
        if m.time_zone != interval.time_zone {
            return Err(error("observation and request time zones differ"));
        }
        let mut stations = meta
            .stations
            .iter()
            .filter(|s| {
                selection.provider_codes.contains(&s.provider_code)
                    || selection.station_ids.contains(&s.station_id)
                    || extra.contains(&s.station_id)
            })
            .cloned()
            .collect::<Vec<_>>();
        stations.sort_by(|a, b| a.station_id.cmp(&b.station_id));
        for id in selection.station_ids.iter().chain(extra) {
            if !stations.iter().any(|s| s.station_id == *id) {
                return Err(error(format!("unknown station {id}")));
            }
        }
        for id in &selection.provider_codes {
            if !stations.iter().any(|s| s.provider_code == *id) {
                return Err(error(format!("unknown provider {id}")));
            }
        }
        let mut series = meta
            .series
            .iter()
            .filter(|v| stations.iter().any(|s| s.station_id == v.station_id))
            .cloned()
            .collect::<Vec<_>>();
        series.sort_by(|a, b| a.series_id.cmp(&b.series_id));
        let start = interval.bounds.first().expect("valid interval").start;
        let end = interval.bounds.last().expect("valid interval").end;
        let mut samples = Vec::new();
        let mut excluded_rain = BTreeSet::new();
        let flags = meta
            .flags
            .iter()
            .map(|f| (f.series_id.as_str(), f.observed_at))
            .collect::<HashSet<_>>();
        for s in &series {
            validate_series(s)?;
            for sample in self.samples_range(&m, &s.series_id, start, end)? {
                validate_sample(&sample, &s.variable)?;
                if sample.observed_at >= start
                    && sample.observed_at <= end
                    && !(s.variable == "rain" && sample.observed_at == start)
                {
                    if sample.value.is_some()
                        && flags.contains(&(s.series_id.as_str(), sample.observed_at))
                    {
                        excluded_rain.insert((s.series_id.clone(), sample.observed_at));
                    }
                    samples.push(sample);
                }
            }
        }
        let offsets = stations
            .iter()
            .filter_map(|s| {
                meta.offsets
                    .iter()
                    .find(|o| o.station_id == s.station_id)
                    .cloned()
            })
            .collect();
        Ok((
            ObservationInputs {
                stations,
                series,
                samples,
                replacements: selected_replacements(&meta, ids)?,
                excluded_rain,
            },
            offsets,
        ))
    }
    pub fn update_station_inventory(
        &mut self,
        stations: &[Station],
    ) -> Result<(), ObservationError> {
        self.mutate(|_, _, meta, _| {
            let mut seen = HashSet::new();
            for s in stations {
                validate_station(s)?;
                if !seen.insert(&s.station_id) {
                    return Err(error("duplicate station"));
                }
                let old = meta
                    .stations
                    .iter_mut()
                    .find(|v| {
                        v.station_id == s.station_id
                            && v.provider_code == s.provider_code
                            && v.station_code == s.station_code
                    })
                    .ok_or_else(|| error("unknown or changed station identity"))?;
                *old = s.clone();
            }
            Ok(())
        })
    }
    pub fn station_locations(&self) -> Result<Vec<StationLocation>, ObservationError> {
        let _guard = self.read_lock()?;
        let meta = self.metadata(self.manifest()?.as_ref())?;
        let mut result = meta
            .stations
            .iter()
            .map(|s| StationLocation {
                station: s.clone(),
                offset: meta
                    .offsets
                    .iter()
                    .find(|o| o.station_id == s.station_id)
                    .cloned(),
            })
            .collect::<Vec<_>>();
        result.sort_by(|a, b| a.station.station_id.cmp(&b.station.station_id));
        Ok(result)
    }
    pub fn series_choices(&self) -> Result<Vec<(String, String, String)>, ObservationError> {
        let _guard = self.read_lock()?;
        let meta = self.metadata(self.manifest()?.as_ref())?;
        let mut v = meta
            .series
            .iter()
            .map(|s| {
                (
                    s.series_id.clone(),
                    s.station_id.clone(),
                    s.variable.clone(),
                )
            })
            .collect::<Vec<_>>();
        v.sort();
        Ok(v)
    }
    pub fn replacement_choices(&self) -> Result<Vec<String>, ObservationError> {
        let _guard = self.read_lock()?;
        Ok(self
            .metadata(self.manifest()?.as_ref())?
            .replacements
            .iter()
            .map(|r| r.replacement_id.clone())
            .collect())
    }
    pub fn read_level_references(&self) -> Result<Vec<LevelReference>, ObservationError> {
        let _guard = self.read_lock()?;
        let mut refs = self.metadata(self.manifest()?.as_ref())?.references.clone();
        validate_level_references(&refs)?;
        refs.sort_by(|a, b| {
            (&a.station_id, &a.kind, a.date)
                .cmp(&(&b.station_id, &b.kind, b.date))
                .then_with(|| a.level_cm.total_cmp(&b.level_cm))
        });
        Ok(refs)
    }
    pub fn replace_level_references(
        &mut self,
        refs: &[LevelReference],
    ) -> Result<(), ObservationError> {
        validate_level_references(refs)?;
        self.mutate(|_, _, meta, _| {
            if refs
                .iter()
                .any(|r| !meta.stations.iter().any(|s| s.station_id == r.station_id))
            {
                return Err(error("unknown reference station"));
            }
            meta.references = refs.to_vec();
            Ok(())
        })
    }
}

fn raw_series(
    meta: &Metadata,
    station: &str,
    variable: &str,
) -> Result<Option<String>, ObservationError> {
    let matches = meta
        .series
        .iter()
        .filter(|s| s.station_id == station && s.variable == variable && s.state == "raw")
        .collect::<Vec<_>>();
    if matches.len() > 1 {
        return Err(error(format!(
            "multiple raw {variable} series for ANA station {station}"
        )));
    }
    Ok(matches.first().map(|s| s.series_id.clone()))
}
impl ObservationStore {
    pub(crate) fn register_provider_observations(
        &mut self,
        provider: &str,
        code: &str,
        variable: &str,
        rows: &[(NaiveDateTime, Option<ObservationValue>)],
        sources: &[super::DatasetSource],
    ) -> Result<i64, ObservationError> {
        let meta = {
            let _guard = self.read_lock()?;
            self.metadata(self.manifest()?.as_ref())?
        };
        let station = meta
            .stations
            .iter()
            .find(|s| s.provider_code == provider && s.station_code == code)
            .cloned()
            .unwrap_or_else(|| Station {
                station_id: format!("{provider}:{code}"),
                provider_code: provider.into(),
                station_code: code.into(),
                name: code.into(),
                latitude: None,
                longitude: None,
            });
        let id = raw_series(&meta, &station.station_id, variable)?;
        let series = match id {
            Some(id) => meta
                .series
                .iter()
                .find(|s| s.series_id == id)
                .expect("selected series")
                .clone(),
            None => ObservationSeries {
                series_id: format!("{}.{variable}.raw", station.station_id),
                station_id: station.station_id.clone(),
                variable: variable.into(),
                state: "raw".into(),
                unit: match variable {
                    "rain" => "mm",
                    "flow" => "m3/s",
                    "level" => "cm",
                    _ => return Err(error("unsupported provider observation variable")),
                }
                .into(),
                interval_seconds: (variable == "rain").then_some(3600),
                created_at: chrono::Utc::now()
                    .naive_utc()
                    .with_nanosecond(0)
                    .ok_or_else(|| error("invalid creation time"))?,
            },
        };
        let provenance = sources
            .iter()
            .map(|source| {
                Ok(ObservationProvenance {
                    provider: provider.into(),
                    station_id: station.station_id.clone(),
                    variables: vec![variable.into()],
                    request_start: source
                        .request_start
                        .as_deref()
                        .map(str::parse)
                        .transpose()
                        .map_err(io_error)?,
                    request_end: source
                        .request_end
                        .as_deref()
                        .map(str::parse)
                        .transpose()
                        .map_err(io_error)?,
                    reference_time: chrono::Utc::now().to_rfc3339(),
                    source_kind: source.source_id.clone(),
                    sha256: source.sha256.clone(),
                    byte_length: source.byte_length,
                })
            })
            .collect::<Result<Vec<_>, ObservationError>>()?;
        let batch = ObservationBatch {
            stations: vec![station],
            samples: rows
                .iter()
                .map(|(observed_at, value)| ObservationSample {
                    series_id: series.series_id.clone(),
                    observed_at: *observed_at,
                    value: *value,
                })
                .collect(),
            series: vec![series],
            ..ObservationBatch::default()
        };
        self.register_canonical_batch(&batch, &provenance)
    }

    pub(crate) fn station_inventory(
        &self,
    ) -> Result<Vec<(Station, Vec<String>)>, ObservationError> {
        let _guard = self.read_lock()?;
        let m = self.manifest()?;
        let metadata = self.metadata(&m)?;
        let mut indexed: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for item in &metadata.variables {
            indexed
                .entry(&item.station_id)
                .or_default()
                .push(item.variable.clone());
        }
        let mut rows = metadata
            .stations
            .iter()
            .map(|station| {
                let mut variables = indexed
                    .remove(station.station_id.as_str())
                    .unwrap_or_default();
                variables.sort();
                (station.clone(), variables)
            })
            .collect::<Vec<_>>();
        rows.sort_by(|a, b| a.0.station_id.cmp(&b.0.station_id));
        Ok(rows)
    }
    pub fn observed_variables(&self, station_id: &str) -> Result<Vec<String>, ObservationError> {
        let _guard = self.read_lock()?;
        let meta = self.metadata(self.manifest()?.as_ref())?;
        let mut result = meta
            .variables
            .iter()
            .filter(|v| v.station_id == station_id)
            .map(|v| v.variable.clone())
            .collect::<Vec<_>>();
        result.sort();
        Ok(result)
    }
    pub(crate) fn import_ana_inventory(
        &mut self,
        stations: &[Station],
        entries: &[(String, Vec<String>)],
    ) -> Result<(), ObservationError> {
        self.mutate(|_, _, meta, _| {
            for station in stations {
                validate_station(station)?;
                if station.provider_code != "ana" {
                    return Err(error("invalid ANA provider"));
                }
                if meta.stations.iter().any(|s| {
                    s.provider_code == station.provider_code
                        && s.station_code == station.station_code
                        && s.station_id != station.station_id
                }) {
                    return Err(error("conflicting ANA station identity"));
                }
                if let Some(s) = meta
                    .stations
                    .iter_mut()
                    .find(|s| s.station_id == station.station_id)
                {
                    if s.provider_code != station.provider_code
                        || s.station_code != station.station_code
                    {
                        return Err(error("conflicting ANA station identity"));
                    }
                    *s = station.clone();
                } else {
                    meta.stations.push(station.clone());
                }
            }
            for (station, variables) in entries {
                if !meta.stations.iter().any(|s| s.station_id == *station) {
                    return Err(error("unknown inventory station"));
                }
                meta.variables.retain(|v| v.station_id != *station);
                let mut seen = HashSet::new();
                for variable in variables {
                    if !matches!(variable.as_str(), "rain" | "level" | "flow")
                        || !seen.insert(variable)
                    {
                        return Err(error("invalid inventory variable"));
                    }
                    meta.variables.push(InventoryVariable {
                        station_id: station.clone(),
                        variable: variable.clone(),
                    });
                }
            }
            Ok(())
        })
    }
    #[cfg(test)]
    pub(crate) fn ana_raw_times(
        &self,
        station: &str,
        variable: &str,
        start: NaiveDateTime,
        end: NaiveDateTime,
    ) -> Result<Vec<NaiveDateTime>, ObservationError> {
        let _guard = self.read_lock()?;
        let m = self.manifest()?;
        let meta = self.metadata(&m)?;
        let Some(id) = raw_series(&meta, station, variable)? else {
            return Ok(Vec::new());
        };
        Ok(self
            .samples_range(&m, &id, start, end)?
            .into_iter()
            .filter(|s| s.observed_at >= start && s.observed_at < end && s.value.is_some())
            .map(|s| s.observed_at)
            .collect())
    }
    #[cfg(test)]
    pub(crate) fn upsert_ana_raw(
        &mut self,
        station: &str,
        created_at: NaiveDateTime,
        variables: &[(&str, ProviderSamples)],
    ) -> Result<usize, ObservationError> {
        self.upsert_ana_raw_with_coverage(station, created_at, variables, &[], &[], None, &[])
    }
    /// Source records visible at this selected revision; unknown provenance stays absent.
    pub fn acquisition_provenance(&self) -> Result<Vec<ObservationProvenance>, ObservationError> {
        let _guard = self.read_lock()?;
        let manifest = self.manifest()?;
        Ok(self.metadata(&manifest)?.provenance.clone())
    }
    pub(crate) fn ana_partial_coverage(
        &self,
    ) -> Result<super::AnaPartialCoverage, ObservationError> {
        let _guard = self.read_lock()?;
        let manifest = self.manifest()?;
        let meta = self.metadata(&manifest)?;
        Ok(meta.partial_coverage.clone())
    }
    #[allow(clippy::too_many_arguments)] // The registration groups data, coverage and retained source evidence.
    pub(crate) fn upsert_ana_raw_with_coverage(
        &mut self,
        station: &str,
        created_at: NaiveDateTime,
        variables: &[(&str, ProviderSamples)],
        coverage_variables: &[String],
        full_days: &[chrono::NaiveDate],
        partial: Option<(chrono::NaiveDate, i64)>,
        provenance: &[ObservationProvenance],
    ) -> Result<usize, ObservationError> {
        let _lock = self.lock()?;
        let mut m = (*self.manifest()?).clone();
        let mut meta = (*self.metadata(&m)?).clone();
        let old = meta.clone();
        let zone = m.time_zone.parse::<chrono_tz::Tz>().map_err(io_error)?;
        if !meta
            .stations
            .iter()
            .any(|s| s.station_id == station && s.provider_code == "ana")
        {
            return Err(error(format!("unknown ANA station {station}")));
        }
        let mut written = 0;
        let mut updates: BTreeMap<String, BTreeMap<NaiveDateTime, ObservationSample>> =
            BTreeMap::new();
        for (variable, values) in variables {
            let (unit, interval) = match *variable {
                "rain" => ("mm", Some(3600)),
                "level" => ("cm", None),
                "flow" => ("m3/s", None),
                _ => return Err(error("unsupported ANA raw variable")),
            };
            let id = if let Some(id) = raw_series(&meta, station, variable)? {
                id
            } else {
                let series = ObservationSeries {
                    series_id: format!("{station}.{variable}.raw"),
                    station_id: station.into(),
                    variable: (*variable).into(),
                    state: "raw".into(),
                    unit: unit.into(),
                    interval_seconds: interval,
                    created_at,
                };
                validate_series(&series)?;
                if meta.series.iter().any(|s| s.series_id == series.series_id) {
                    return Err(error("conflicting ANA series"));
                }
                let id = series.series_id.clone();
                meta.series.push(series);
                id
            };
            if values.is_empty() {
                continue;
            }
            let start = values.iter().map(|(at, _)| *at).min().expect("not empty");
            let end = values.iter().map(|(at, _)| *at).max().expect("not empty");
            let key = id.clone();
            let mut current = self
                .samples_range(&m, &key, start, end)?
                .into_iter()
                .map(|s| (s.observed_at, s))
                .collect::<BTreeMap<_, _>>();
            if let Some(prior) = updates.get(&key) {
                current.extend(prior.clone());
            }
            for (at, value) in values {
                local_time(zone, *at, &id)?;
                let sample = ObservationSample {
                    series_id: id.clone(),
                    observed_at: *at,
                    value: Some(*value),
                };
                validate_sample(&sample, variable)?;
                if !current.get(at).is_some_and(|p| *p == sample) {
                    current.insert(*at, sample.clone());
                    updates.entry(key.clone()).or_default().insert(*at, sample);
                    written += 1;
                    if *variable == "rain" {
                        meta.flags
                            .retain(|f| f.series_id != id || f.observed_at != *at);
                    }
                }
            }
        }
        for source in provenance {
            let mut source = source.clone();
            source.variables.sort();
            source.variables.dedup();
            if source.provider != "ana"
                || source.station_id != station
                || source.variables.is_empty()
                || coverage_key(&source.variables).is_err()
                || !matches!(source.source_kind.as_str(), "ana_xml" | "ana_csv")
                || source.sha256.len() != 64
                || !source
                    .sha256
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                || chrono::DateTime::parse_from_rfc3339(&source.reference_time).is_err()
                || source
                    .request_start
                    .zip(source.request_end)
                    .is_some_and(|(a, b)| a > b)
                || source.request_start.is_some() != source.request_end.is_some()
            {
                return Err(error("invalid acquisition provenance"));
            }
            if !meta.provenance.iter().any(|existing| {
                existing.provider == source.provider
                    && existing.station_id == source.station_id
                    && existing.variables == source.variables
                    && existing.request_start == source.request_start
                    && existing.request_end == source.request_end
                    && existing.reference_time == source.reference_time
                    && existing.source_kind == source.source_kind
                    && existing.sha256 == source.sha256
                    && existing.byte_length == source.byte_length
            }) {
                meta.provenance.push(source.clone());
            }
        }
        if !full_days.is_empty() || partial.is_some() {
            let key = coverage_key(coverage_variables)?;
            for day in full_days {
                if !meta
                    .coverage
                    .iter()
                    .any(|c| c.station_id == station && c.variables_key == key && c.day == *day)
                {
                    meta.coverage.push(Coverage {
                        station_id: station.into(),
                        variables_key: key.clone(),
                        day: *day,
                    });
                }
            }
            if let Some((day, through_utc)) = partial {
                meta.partial_coverage
                    .record(station, coverage_variables, day, through_utc)
                    .map_err(io_error)?;
            }
        }
        let deltas = updates
            .into_iter()
            .map(|(key, rows)| (key, rows.into_values().collect()))
            .collect::<BTreeMap<_, Vec<_>>>();
        meta.normalize();
        if meta != old || !deltas.is_empty() {
            self.publish(&mut m, &meta, Some(&old), BTreeMap::new(), deltas)?;
        }
        Ok(written)
    }
    pub(crate) fn read_precipitation_flags(
        &self,
        series_ids: &[String],
        window: &super::IntervalAxis,
    ) -> Result<Vec<(String, NaiveDateTime, String)>, ObservationError> {
        let _guard = self.read_lock()?;
        window.validate().map_err(io_error)?;
        let manifest = self.manifest()?;
        if manifest.time_zone != window.time_zone {
            return Err(error("observation and request time zones differ"));
        }
        let start = window.bounds.first().expect("valid window").start;
        let end = window.bounds.last().expect("valid window").end;
        let metadata = self.metadata(&manifest)?;
        Ok(metadata
            .flags
            .iter()
            .filter(|f| {
                series_ids.contains(&f.series_id) && f.observed_at > start && f.observed_at <= end
            })
            .map(|f| (f.series_id.clone(), f.observed_at, f.reason.clone()))
            .collect())
    }
    pub(crate) fn replace_precipitation_flags_for_revision(
        &mut self,
        expected_revision: i64,
        series_ids: &[String],
        window: &super::IntervalAxis,
        flags: &[(String, NaiveDateTime, String)],
        expected: &[ObservationSample],
    ) -> Result<(BTreeSet<(String, NaiveDateTime)>, i64), ObservationError> {
        self.replace_precipitation_flags_inner(
            Some(expected_revision),
            series_ids,
            window,
            flags,
            Some(expected),
        )
    }
    fn replace_precipitation_flags_inner(
        &mut self,
        expected_revision: Option<i64>,
        series_ids: &[String],
        window: &super::IntervalAxis,
        flags: &[(String, NaiveDateTime, String)],
        expected: Option<&[ObservationSample]>,
    ) -> Result<(BTreeSet<(String, NaiveDateTime)>, i64), ObservationError> {
        window.validate().map_err(io_error)?;
        let start = window.bounds.first().expect("valid window").start;
        let end = window.bounds.last().expect("valid window").end;
        self.mutate_revision(|store, m, meta, changed| {
            if m.time_zone != window.time_zone {
                return Err(error("observation and request time zones differ"));
            }
            if expected_revision.is_some_and(|revision| revision != m.revision) {
                return Err(error("observations changed while evaluating exclusions"));
            }
            if let Some(expected) = expected {
                for id in series_ids {
                    let mut current = BTreeMap::new();
                    let key = id.clone();
                    let samples = match changed.get(&key) {
                        Some(v) => v.rows.clone(),
                        None => store.samples_range(m, &key, start, end)?,
                    };
                    for sample in samples {
                        if sample.observed_at > start && sample.observed_at <= end {
                            current.insert(sample.observed_at, sample.value);
                        }
                    }
                    let expected = expected
                        .iter()
                        .filter(|s| s.series_id == *id)
                        .map(|s| (s.observed_at, s.value))
                        .collect::<BTreeMap<_, _>>();
                    if current != expected {
                        return Err(error(format!(
                            "{id}: rain changed while evaluating exclusions"
                        )));
                    }
                }
            }
            meta.flags.retain(|f| {
                !series_ids.contains(&f.series_id) || f.observed_at <= start || f.observed_at > end
            });
            let mut excluded = BTreeSet::new();
            for (id, at, reason) in flags {
                if !matches!(reason.as_str(), "threshold" | "sequence") {
                    return Err(error("invalid precipitation flag reason"));
                }
                let key = id.clone();
                let samples = match changed.get(&key) {
                    Some(v) => v.rows.clone(),
                    None => store.samples_range(m, &key, *at, *at)?,
                };
                let sample = samples
                    .iter()
                    .find(|s| s.observed_at == *at)
                    .ok_or_else(|| error("flag references unknown sample"))?;
                if meta
                    .flags
                    .iter()
                    .any(|f| f.series_id == *id && f.observed_at == *at && f.reason == *reason)
                {
                    return Err(error("duplicate precipitation flag"));
                }
                if sample.value.is_some() {
                    excluded.insert((id.clone(), *at));
                }
                meta.flags.push(Flag {
                    series_id: id.clone(),
                    observed_at: *at,
                    reason: reason.clone(),
                });
            }
            Ok(excluded)
        })
    }
}

fn coverage_key(variables: &[String]) -> Result<String, ObservationError> {
    let mut values = variables.to_vec();
    values.sort();
    values.dedup();
    if values.is_empty()
        || values
            .iter()
            .any(|v| !matches!(v.as_str(), "rain" | "level" | "flow"))
    {
        return Err(error("invalid ANA coverage variables"));
    }
    Ok(values.join(","))
}
impl ObservationStore {
    pub(crate) fn ana_coverage(
        &self,
        station: &str,
        variables: &[String],
    ) -> Result<BTreeSet<chrono::NaiveDate>, ObservationError> {
        let _guard = self.read_lock()?;
        let key = coverage_key(variables)?;
        let meta = self.metadata(self.manifest()?.as_ref())?;
        Ok(meta
            .coverage
            .iter()
            .filter(|c| c.station_id == station && c.variables_key == key)
            .map(|c| c.day)
            .collect())
    }
    #[cfg(test)]
    pub(crate) fn mark_ana_coverage(
        &mut self,
        station: &str,
        variables: &[String],
        days: &[chrono::NaiveDate],
    ) -> Result<(), ObservationError> {
        let key = coverage_key(variables)?;
        self.mutate(|_, _, meta, _| {
            if !meta
                .stations
                .iter()
                .any(|s| s.station_id == station && s.provider_code == "ana")
            {
                return Err(error("unknown ANA station"));
            }
            for day in days {
                if !meta
                    .coverage
                    .iter()
                    .any(|c| c.station_id == station && c.variables_key == key && c.day == *day)
                {
                    meta.coverage.push(Coverage {
                        station_id: station.into(),
                        variables_key: key.clone(),
                        day: *day,
                    });
                }
            }
            Ok(())
        })
    }
}

impl ObservationStore {
    fn replace_initial(
        &self,
        meta: &Metadata,
        samples: &[ObservationSample],
        revision: i64,
        identity: Option<&str>,
    ) -> Result<(), ObservationError> {
        let _guard = self.lock()?;
        let mut rows: BTreeMap<String, Vec<ObservationSample>> = BTreeMap::new();
        for sample in samples {
            rows.entry(sample.series_id.clone())
                .or_default()
                .push(sample.clone());
        }
        let timezone = self.manifest()?.time_zone.clone();
        let (objects, _installation) = self.stage_samples(meta, revision, rows, &timezone)?;
        let db = Db::open(&self.path, true)?;
        pollster::block_on(async {
            db.conn
                .execute("BEGIN IMMEDIATE", ())
                .await
                .map_err(io_error)?;
            let result = async {
                if let Some(identity) = identity {
                    db.conn
                        .execute("UPDATE registry SET id=?1", [identity])
                        .await
                        .map_err(io_error)?;
                }
                db.conn
                    .execute("DELETE FROM observation_revision", ())
                    .await
                    .map_err(io_error)?;
                db.conn
                    .execute("INSERT INTO observation_revision VALUES (?1)", [revision])
                    .await
                    .map_err(io_error)?;
                relational::write_metadata(&db.conn, meta, None, revision).await?;
                for object in &objects {
                    relational::write_dataset(&db.conn, object).await?;
                }
                db.conn.execute("COMMIT", ()).await.map_err(io_error)?;
                Ok::<_, ObservationError>(())
            }
            .await;
            if result.is_err() {
                let _ = db.conn.execute("ROLLBACK", ()).await;
            }
            result
        })
    }
    fn finish_export(&self) -> Result<(), ObservationError> {
        let guard = self.lock()?;
        {
            let db = Db::open(&self.path, true)?;
            pollster::block_on(db.checkpoint())?;
        }
        File::open(&self.path)
            .and_then(|file| file.sync_all())
            .map_err(io_error)?;
        for suffix in ["-wal", "-shm"] {
            let mut name = self.path.as_os_str().to_os_string();
            name.push(suffix);
            match fs::remove_file(PathBuf::from(name)) {
                Ok(()) => (),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(io_error(e)),
            }
        }
        if let Some(parent) = self.path.parent() {
            super::sync_directory(parent).map_err(io_error)?;
        }
        drop(guard);
        Ok(())
    }
    fn independent_export(&self, destination: &Path) -> Result<(), ObservationError> {
        let parent = destination
            .parent()
            .ok_or_else(|| error("snapshot needs a parent directory"))?;
        fs::create_dir_all(parent).map_err(io_error)?;
        let parent = parent.canonicalize().map_err(io_error)?;
        let source = self.path.canonicalize().map_err(io_error)?;
        if source.parent() == Some(parent.as_path()) || parent.join("objects").exists() {
            return Err(error(
                "export to a dedicated directory without an existing objects directory; move the complete directory together",
            ));
        }
        Ok(())
    }
    fn publish_snapshot(
        &self,
        destination: &Path,
        build: impl FnOnce(&Path) -> Result<(), ObservationError>,
    ) -> Result<(), ObservationError> {
        let parent = destination
            .parent()
            .ok_or_else(|| error("snapshot needs a parent"))?;
        fs::create_dir_all(parent).map_err(io_error)?;
        let parent = parent.canonicalize().map_err(io_error)?;
        let destination = parent.join(
            destination
                .file_name()
                .ok_or_else(|| error("snapshot needs a filename"))?,
        );
        let reservation = Self {
            path: destination.clone(),
            writable: true,
            selected_revision: None,
        };
        let _guard = reservation.read_lock()?;
        files::recover_snapshot(&destination)?;
        self.independent_export(&destination)?;
        if destination.exists() {
            return Err(error("snapshot destination already exists"));
        }
        let stage = tempfile::Builder::new()
            .prefix(".observation-snapshot-")
            .tempdir_in(&parent)
            .map_err(io_error)?;
        let database = stage.path().join("registry.sqlite");
        build(&database)?;
        let objects = stage.path().join("objects");
        fs::create_dir_all(&objects).map_err(io_error)?;
        super::sync_tree(stage.path()).map_err(io_error)?;
        let published_objects = parent.join("objects");
        if published_objects.exists() {
            return Err(error("snapshot object directory already exists"));
        }
        let _publication = files::SnapshotPublication::new(&destination, stage.path())?;
        fs::rename(&objects, &published_objects).map_err(io_error)?;
        super::sync_directory(&parent).map_err(io_error)?;
        #[cfg(test)]
        crash_at_revision(self.selected_revision.unwrap_or(0), "snapshot_objects");
        if let Err(e) = fs::hard_link(&database, &destination) {
            return Err(io_error(e));
        }
        #[cfg(test)]
        crash_at_revision(self.selected_revision.unwrap_or(0), "snapshot_catalog");
        super::sync_directory(&parent).map_err(io_error)?;
        #[cfg(test)]
        crash_at_revision(self.selected_revision.unwrap_or(0), "snapshot_synced");
        Ok(())
    }
    /// Export a pinned catalog and adjacent objects into a dedicated directory.
    pub fn export_revision(&self, destination: &Path) -> Result<(), ObservationError> {
        self.publish_snapshot(destination, |path| self.export_revision_into(path))
    }
    fn export_revision_into(&self, destination: &Path) -> Result<(), ObservationError> {
        let revision = self
            .selected_revision
            .ok_or_else(|| error("export requires a pinned revision"))?;
        let guard = self.read_lock()?;
        let manifest = self.manifest()?;
        let metadata = self.metadata(&manifest)?;
        let time_zone = manifest.time_zone.clone();
        let identity = self.registry_id_locked()?;
        let target = Self::create(destination, &time_zone)?;
        target.replace_initial(&metadata, &[], revision, Some(&identity))?;
        for series in &metadata.series {
            let rows = BTreeMap::from([(
                series.series_id.clone(),
                self.samples(&manifest, &series.series_id)?,
            )]);
            let (objects, _installation) =
                target.stage_samples(&metadata, revision, rows, &time_zone)?;
            let db = Db::open(&target.path, true)?;
            pollster::block_on(async {
                for object in &objects {
                    relational::write_dataset(&db.conn, object).await?;
                }
                Ok::<_, ObservationError>(())
            })?;
        }
        drop(guard);
        target.finish_export()
    }
    /// Materialize a pinned revision's selected values for a portable input set.
    pub fn snapshot_revision(
        &self,
        destination: &Path,
        selection: &ObservationSelection,
        interval: &super::IntervalAxis,
        replacement_ids: &[String],
        extra_stations: &[String],
    ) -> Result<(), ObservationError> {
        self.publish_snapshot(destination, |path| {
            self.snapshot_revision_into(path, selection, interval, replacement_ids, extra_stations)
        })
    }
    fn snapshot_revision_into(
        &self,
        destination: &Path,
        selection: &ObservationSelection,
        interval: &super::IntervalAxis,
        replacement_ids: &[String],
        extra_stations: &[String],
    ) -> Result<(), ObservationError> {
        let revision = self
            .selected_revision
            .ok_or_else(|| error("snapshot requires a pinned revision"))?;
        let (inputs, offsets) = self.read_selection_with_stations(
            selection,
            interval,
            replacement_ids,
            extra_stations,
        )?;
        let _guard = self.read_lock()?;
        let m = self.manifest()?;
        let original = self.metadata(&m)?;
        let identity = self.registry_id_locked()?;
        let station_ids: HashSet<_> = inputs
            .stations
            .iter()
            .map(|s| s.station_id.as_str())
            .collect();
        let series_ids: HashSet<_> = inputs.series.iter().map(|s| s.series_id.as_str()).collect();
        let metadata = Metadata {
            stations: inputs.stations.clone(),
            series: inputs.series.clone(),
            replacements: inputs.replacements.clone(),
            offsets,
            references: original
                .references
                .iter()
                .filter(|r| station_ids.contains(r.station_id.as_str()))
                .cloned()
                .collect(),
            variables: original
                .variables
                .iter()
                .filter(|r| station_ids.contains(r.station_id.as_str()))
                .cloned()
                .collect(),
            flags: original
                .flags
                .iter()
                .filter(|r| {
                    series_ids.contains(r.series_id.as_str())
                        && inputs
                            .samples
                            .iter()
                            .any(|s| s.series_id == r.series_id && s.observed_at == r.observed_at)
                })
                .cloned()
                .collect(),
            coverage: original
                .coverage
                .iter()
                .filter(|r| station_ids.contains(r.station_id.as_str()))
                .cloned()
                .collect(),
            partial_coverage: super::AnaPartialCoverage {
                stations: original
                    .partial_coverage
                    .stations
                    .iter()
                    .filter(|((station, _), _)| station_ids.contains(station.as_str()))
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
            },
            provenance: original
                .provenance
                .iter()
                .filter(|source| station_ids.contains(source.station_id.as_str()))
                .cloned()
                .collect(),
        };
        drop(original);
        drop(m);
        drop(_guard);
        let destination_store = Self::create(destination, &interval.time_zone)?;
        destination_store.replace_initial(&metadata, &inputs.samples, revision, Some(&identity))?;
        destination_store.finish_export()
    }
}

#[cfg(test)]
fn crash_at_revision(revision: i64, phase: &str) {
    let expected = format!("{revision}:{phase}");
    if std::env::var("MGB_REGISTRY_TEST_CRASH").ok().as_deref() == Some(expected.as_str()) {
        std::process::exit(73);
    }
}

#[cfg(test)]
mod sqlite_tests {
    use super::*;
    #[test]
    fn empty_incompatible_forecast_layouts_fail_at_every_registry_entry_point() {
        for mutation in [
            "DROP TABLE forecast_source_interval",
            "ALTER TABLE forecast_source_file RENAME COLUMN lead_hours TO obsolete_lead",
            "ALTER TABLE forecast_asset ADD COLUMN source_sha256 TEXT",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("assets/registry.sqlite");
            drop(ObservationStore::create(&path, "UTC").unwrap());
            fs::create_dir_all(dir.path().join("assets/objects/forecast")).unwrap();
            let db = Db::open(&path, true).unwrap();
            pollster::block_on(db.conn.execute(mutation, ())).unwrap();
            pollster::block_on(db.checkpoint()).unwrap();
            drop(db);
            let before = fs::read(&path).unwrap();
            let errors = [
                ObservationStore::open_read_only(&path)
                    .err()
                    .unwrap()
                    .to_string(),
                ObservationStore::open_writable(&path)
                    .err()
                    .unwrap()
                    .to_string(),
                crate::store::ForecastCatalog::open_read_only(
                    dir.path(),
                    Path::new("assets/registry.sqlite"),
                )
                .err()
                .unwrap()
                .to_string(),
                crate::store::ForecastCatalog::open_writable(
                    dir.path(),
                    Path::new("assets/registry.sqlite"),
                )
                .err()
                .unwrap()
                .to_string(),
                crate::store::ForecastCatalog::open(
                    dir.path(),
                    Path::new("assets/registry.sqlite"),
                    Path::new("assets/objects/forecast"),
                )
                .err()
                .unwrap()
                .to_string(),
            ];
            for error in errors {
                assert!(
                    error.contains("incompatible observation registry"),
                    "{error}"
                );
            }
            assert_eq!(fs::read(&path).unwrap(), before);
        }
    }
    #[test]
    fn stage_edits_persist_and_incompatible_constraints_fail_without_conversion() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("observations");
        let mut store = ObservationStore::create(&path, "UTC").unwrap();
        let at: NaiveDateTime = "2026-01-01T00:00:00".parse().unwrap();
        store
            .write_batch(&ObservationBatch {
                stations: vec![Station {
                    station_id: "s".into(),
                    provider_code: "fixture".into(),
                    station_code: "s".into(),
                    name: "stage".into(),
                    latitude: None,
                    longitude: None,
                }],
                series: vec![ObservationSeries {
                    series_id: "level".into(),
                    station_id: "s".into(),
                    variable: "level".into(),
                    state: "raw".into(),
                    unit: "cm".into(),
                    interval_seconds: None,
                    created_at: at,
                }],
                samples: vec![ObservationSample {
                    series_id: "level".into(),
                    observed_at: at,
                    value: Some(ObservationValue::LevelCm(0)),
                }],
                replacements: vec![ObservationReplacement {
                    replacement_id: "stage-edit".into(),
                    station_id: "s".into(),
                    variable: "level".into(),
                    kind: ReplacementKind::Point,
                    start_at: at,
                    end_at: None,
                    value: Some(-12.25),
                    reason: "datum review".into(),
                }],
                ..Default::default()
            })
            .unwrap();
        drop(store);
        let store = ObservationStore::open_read_only(&path).unwrap();
        let axis = crate::store::IntervalAxis {
            time_zone: "UTC".into(),
            bounds: vec![crate::store::TimeInterval {
                start: at,
                end: at + chrono::Duration::hours(1),
            }],
        };
        let (values, _) = store
            .read_selection(
                &ObservationSelection {
                    provider_codes: vec![],
                    station_ids: vec!["s".into()],
                },
                &axis,
                &["stage-edit".into()],
            )
            .unwrap();
        assert_eq!(values.replacements[0].value, Some(-12.25));
        drop(store);
        let old = dir.path().join("incompatible");
        File::create(&old).unwrap();
        File::create(dir.path().join("incompatible.lock")).unwrap();
        let db = Db::open(&old, true).unwrap();
        pollster::block_on(async {
            let sql = relational::SCHEMA.replace(
                "variable IN ('rain', 'flow', 'level')",
                "variable IN ('rain', 'flow')",
            );
            db.conn.execute_batch(sql).await.unwrap();
            db.conn
                .execute("INSERT INTO registry VALUES (?1,'UTC')", ["0".repeat(64)])
                .await
                .unwrap();
            db.conn
                .execute("INSERT INTO observation_revision VALUES (1)", ())
                .await
                .unwrap();
        });
        drop(db);
        let before = fs::read(&old).unwrap();
        let err = ObservationStore::open_read_only(&old).err().unwrap();
        assert!(
            err.to_string()
                .contains("incompatible observation registry"),
            "{err}"
        );
        assert_eq!(fs::read(old).unwrap(), before);
    }
    #[test]
    fn snapshot_crash_child() {
        let Ok(path) = std::env::var("MGB_REGISTRY_TEST_EXPORT_SOURCE") else {
            return;
        };
        let destination = std::env::var("MGB_REGISTRY_TEST_EXPORT_DESTINATION").unwrap();
        ObservationStore::open_revision(Path::new(&path), 2)
            .unwrap()
            .export_revision(Path::new(&destination))
            .unwrap();
    }
    #[test]
    fn interrupted_snapshot_publication_can_retry_and_preserves_committed_data() {
        for phase in ["snapshot_objects", "snapshot_catalog", "snapshot_synced"] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("source/registry.sqlite");
            let mut store = ObservationStore::create(&path, "UTC").unwrap();
            let at = "2026-01-01T01:00:00".parse().unwrap();
            store
                .write_batch(&ObservationBatch {
                    stations: vec![Station {
                        station_id: "s".into(),
                        provider_code: "ana".into(),
                        station_code: "1".into(),
                        name: "Station".into(),
                        latitude: None,
                        longitude: None,
                    }],
                    series: vec![ObservationSeries {
                        series_id: "rain".into(),
                        station_id: "s".into(),
                        variable: "rain".into(),
                        state: "raw".into(),
                        unit: "mm".into(),
                        interval_seconds: Some(3600),
                        created_at: at,
                    }],
                    samples: vec![ObservationSample {
                        series_id: "rain".into(),
                        observed_at: at,
                        value: Some(ObservationValue::RainMm(1.0)),
                    }],
                    ..Default::default()
                })
                .unwrap();
            let destination = dir.path().join("snapshot/registry.sqlite");
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "store::observations::sqlite_tests::snapshot_crash_child",
                    "--nocapture",
                ])
                .env("MGB_REGISTRY_TEST_EXPORT_SOURCE", &path)
                .env("MGB_REGISTRY_TEST_EXPORT_DESTINATION", &destination)
                .env("MGB_REGISTRY_TEST_CRASH", format!("2:{phase}"))
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap();
            assert_eq!(status.code(), Some(73));
            let pinned = ObservationStore::open_revision(&path, 2).unwrap();
            let retry = pinned.export_revision(&destination);
            if phase == "snapshot_objects" {
                retry.unwrap();
            } else {
                assert!(retry.is_err());
            }
            let exported = ObservationStore::open_revision(&destination, 2).unwrap();
            let guard = exported.read_lock().unwrap();
            assert_eq!(
                exported
                    .samples(&exported.manifest().unwrap(), "rain")
                    .unwrap()[0]
                    .value,
                Some(ObservationValue::RainMm(1.0))
            );
            drop(guard);
            let remaining: Vec<_> = fs::read_dir(destination.parent().unwrap())
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            let cleaned = remaining.iter().all(|name| {
                !name.starts_with(".observation-snapshot-") && !name.ends_with(".publication.toml")
            });
            assert!(cleaned);
        }
    }
    #[test]
    fn transaction_crash_child() {
        let Ok(path) = std::env::var("MGB_REGISTRY_TEST_PATH") else {
            return;
        };
        let mut store = ObservationStore::open_writable(Path::new(&path)).unwrap();
        let at = "2026-01-01T01:00:00".parse().unwrap();
        let source = ObservationProvenance {
            provider: "ana".into(),
            station_id: "s".into(),
            variables: vec!["rain".into()],
            request_start: Some(chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap()),
            request_end: Some(chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap()),
            reference_time: "2026-01-01T01:00:00Z".into(),
            source_kind: "ana_csv".into(),
            sha256: "0".repeat(64),
            byte_length: 1,
        };
        store
            .upsert_ana_raw_with_coverage(
                "s",
                at,
                &[("rain", vec![(at, ObservationValue::RainMm(-0.0))])],
                &["rain".into()],
                &[at.date()],
                None,
                &[source],
            )
            .unwrap();
    }
    #[test]
    fn real_registry_process_crashes_preserve_atomic_data_coverage_and_provenance() {
        for phase in ["file", "metadata", "samples", "committed"] {
            let dir = tempfile::tempdir().unwrap();
            let mut path = dir.path().join("workspace/registry.sqlite");
            let mut store = ObservationStore::create(&path, "UTC").unwrap();
            let at = "2026-01-01T01:00:00".parse().unwrap();
            store
                .write_batch(&ObservationBatch {
                    stations: vec![Station {
                        station_id: "s".into(),
                        provider_code: "ana".into(),
                        station_code: "1".into(),
                        name: "Station".into(),
                        latitude: None,
                        longitude: None,
                    }],
                    series: vec![ObservationSeries {
                        series_id: "s.rain.raw".into(),
                        station_id: "s".into(),
                        variable: "rain".into(),
                        state: "raw".into(),
                        unit: "mm".into(),
                        interval_seconds: Some(3600),
                        created_at: at,
                    }],
                    samples: vec![ObservationSample {
                        series_id: "s.rain.raw".into(),
                        observed_at: at,
                        value: Some(ObservationValue::RainMm(1.0)),
                    }],
                    ..Default::default()
                })
                .unwrap();
            drop(store);
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "store::observations::sqlite_tests::transaction_crash_child",
                    "--nocapture",
                ])
                .env("MGB_REGISTRY_TEST_PATH", &path)
                .env("MGB_REGISTRY_TEST_CRASH", format!("3:{phase}"))
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap();
            assert_eq!(status.code(), Some(73));
            let store = ObservationStore::open_read_only(&path).unwrap();
            let committed = phase == "committed";
            assert_eq!(store.revision().unwrap(), if committed { 3 } else { 2 });
            assert_eq!(
                store.acquisition_provenance().unwrap().len(),
                usize::from(committed)
            );
            assert_eq!(
                store
                    .ana_coverage("s", &["rain".into()])
                    .unwrap()
                    .contains(&at.date()),
                committed
            );
            let guard = store.read_lock().unwrap();
            let manifest = store.manifest().unwrap();
            let samples = store.samples(&manifest, "s.rain.raw").unwrap();
            assert_eq!(
                samples[0].value,
                Some(ObservationValue::RainMm(if committed { -0.0 } else { 1.0 }))
            );
            drop(guard);
            drop(store);
            if phase == "file" {
                let relocated = dir.path().join("relocated");
                fs::rename(path.parent().unwrap(), &relocated).unwrap();
                path = relocated.join("registry.sqlite");
            }
            let recovered = ObservationStore::open_writable(&path).unwrap();
            assert_eq!(recovered.revision().unwrap(), if committed { 3 } else { 2 });
            let objects: Vec<_> = fs::read_dir(path.parent().unwrap().join("objects/observed"))
                .unwrap()
                .map(|e| e.unwrap().path())
                .collect();
            assert_eq!(objects.len(), if committed { 2 } else { 1 });
            assert!(
                objects
                    .iter()
                    .all(|p| p.extension().is_some_and(|e| e == "nc"))
            );
        }
    }
    #[cfg(unix)]
    #[test]
    fn symlink_aliases_share_the_same_operation_guard() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("registry.sqlite");
        let store = ObservationStore::create(&path, "UTC").unwrap();
        let link = directory.path().join("alias.sqlite");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        let alias = ObservationStore::open_read_only(&link).unwrap();
        let guard = store.read_lock().unwrap();
        let (ready, started) = std::sync::mpsc::sync_channel(0);
        let (done, finished) = std::sync::mpsc::sync_channel(1);
        let worker = std::thread::spawn(move || {
            ready.send(()).unwrap();
            done.send(alias.revision()).unwrap();
        });
        started
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        let blocked = finished
            .recv_timeout(std::time::Duration::from_millis(100))
            .is_err();
        drop(guard);
        assert!(blocked);
        assert_eq!(
            finished
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap()
                .unwrap(),
            1
        );
        worker.join().unwrap();
    }

    #[test]
    fn flag_revision_compare_and_swap_is_atomic() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("observations.sqlite");
        let mut store = ObservationStore::create(&path, "UTC").unwrap();
        let at = chrono::NaiveDate::from_ymd_opt(2026, 1, 1)
            .unwrap()
            .and_hms_opt(1, 0, 0)
            .unwrap();
        let station = Station {
            station_id: "s".into(),
            provider_code: "ana".into(),
            station_code: "1".into(),
            name: "old".into(),
            latitude: None,
            longitude: None,
        };
        let sample = ObservationSample {
            series_id: "rain".into(),
            observed_at: at,
            value: Some(ObservationValue::RainMm(1.0)),
        };
        store
            .write_batch(&ObservationBatch {
                stations: vec![station.clone()],
                series: vec![ObservationSeries {
                    series_id: "rain".into(),
                    station_id: "s".into(),
                    variable: "rain".into(),
                    state: "raw".into(),
                    unit: "mm".into(),
                    interval_seconds: Some(3600),
                    created_at: at,
                }],
                samples: vec![sample.clone()],
                ..Default::default()
            })
            .unwrap();
        let old_revision = store.revision().unwrap();
        let mut changed = station;
        changed.name = "new".into();
        store.update_station_inventory(&[changed]).unwrap();
        let current = store.revision().unwrap();
        let window = super::super::IntervalAxis {
            time_zone: "UTC".into(),
            bounds: vec![super::super::TimeInterval {
                start: at - chrono::TimeDelta::hours(1),
                end: at,
            }],
        };
        let flags = vec![("rain".into(), at, "threshold".into())];
        assert!(
            store
                .replace_precipitation_flags_for_revision(
                    old_revision,
                    &["rain".into()],
                    &window,
                    &flags,
                    std::slice::from_ref(&sample)
                )
                .is_err()
        );
        assert_eq!(store.revision().unwrap(), current);
        let (excluded, revised) = store
            .replace_precipitation_flags_for_revision(
                current,
                &["rain".into()],
                &window,
                &flags,
                std::slice::from_ref(&sample),
            )
            .unwrap();
        assert_eq!(excluded, BTreeSet::from([("rain".into(), at)]));
        assert_eq!(store.revision().unwrap(), revised);
        assert!(revised > current);
        let prior = ObservationStore::open_revision(&path, current).unwrap();
        assert!(
            prior
                .read_precipitation_flags(&["rain".into()], &window)
                .unwrap()
                .is_empty()
        );
        let (unchanged, same) = store
            .replace_precipitation_flags_for_revision(
                revised,
                &["rain".into()],
                &window,
                &flags,
                &[sample],
            )
            .unwrap();
        assert_eq!(unchanged, excluded);
        assert_eq!(same, revised);
    }
    #[test]
    fn revisions_keep_prior_values_and_skip_identical_ingest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("observations.sqlite");
        let mut store = ObservationStore::create(&path, "UTC").unwrap();
        let identity = store.registry_id().unwrap();
        let unrelated =
            ObservationStore::create(&dir.path().join("unrelated.sqlite"), "UTC").unwrap();
        assert_ne!(identity, unrelated.registry_id().unwrap());
        let at = chrono::NaiveDate::from_ymd_opt(2026, 1, 1)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap();
        let station = Station {
            station_id: "ana:1".into(),
            provider_code: "ana".into(),
            station_code: "1".into(),
            name: "old".into(),
            latitude: None,
            longitude: None,
        };
        let sample = ObservationSample {
            series_id: "rain".into(),
            observed_at: at,
            value: Some(ObservationValue::RainMm(0.0)),
        };
        let batch = ObservationBatch {
            stations: vec![station.clone()],
            series: vec![ObservationSeries {
                series_id: "rain".into(),
                station_id: station.station_id.clone(),
                variable: "rain".into(),
                state: "raw".into(),
                unit: "mm".into(),
                interval_seconds: Some(3600),
                created_at: at,
            }],
            samples: vec![sample.clone()],
            ..Default::default()
        };
        store.ingest_batch(&batch).unwrap();
        let original = store.revision().unwrap();
        store.ingest_batch(&batch).unwrap();
        assert_eq!(store.revision().unwrap(), original);
        let mut changed = station;
        changed.name = "new".into();
        store.update_station_inventory(&[changed]).unwrap();
        store
            .upsert_ana_raw_with_coverage(
                "ana:1",
                at,
                &[("rain", vec![(at, ObservationValue::RainMm(7.0))])],
                &["rain".into()],
                &[at.date()],
                Some((at.date(), 42)),
                &[ObservationProvenance {
                    provider: "ana".into(),
                    station_id: "ana:1".into(),
                    variables: vec!["rain".into()],
                    request_start: Some(at.date()),
                    request_end: Some(at.date()),
                    reference_time: "2026-01-01T00:00:00Z".into(),
                    source_kind: "ana_xml".into(),
                    sha256: "a".repeat(64),
                    byte_length: 42,
                }],
            )
            .unwrap();
        assert_eq!(
            store.samples(&store.manifest().unwrap(), "rain").unwrap()[0].value,
            Some(ObservationValue::RainMm(7.0))
        );
        assert!(
            store
                .ana_coverage("ana:1", &["rain".into()])
                .unwrap()
                .contains(&at.date())
        );
        assert!(
            store
                .ana_partial_coverage()
                .unwrap()
                .covers("ana:1", &["rain".into()], at.date(), 42)
                .unwrap()
        );
        assert_eq!(store.acquisition_provenance().unwrap().len(), 1);
        let old = ObservationStore::open_revision(&path, original).unwrap();
        assert!(old.acquisition_provenance().unwrap().is_empty());
        assert!(
            old.ana_coverage("ana:1", &["rain".into()])
                .unwrap()
                .is_empty()
        );
        let old_partial = old
            .ana_partial_coverage()
            .unwrap()
            .covers("ana:1", &["rain".into()], at.date(), 42)
            .unwrap();
        assert_eq!(old_partial, bool::default());
        assert_eq!(old.station_locations().unwrap()[0].station.name, "old");
        assert_eq!(store.station_locations().unwrap()[0].station.name, "new");
        let expected_samples = vec![sample];
        assert_eq!(
            old.samples(&old.manifest().unwrap(), "rain").unwrap(),
            expected_samples
        );
        let copy = dir.path().join("copy/registry.sqlite");
        old.export_revision(&copy).unwrap();
        assert_eq!(
            ObservationStore::open_revision(&copy, original)
                .unwrap()
                .registry_id()
                .unwrap(),
            identity
        );
        assert_eq!(
            ObservationStore::open_revision(&copy, original)
                .unwrap()
                .station_locations()
                .unwrap()[0]
                .station
                .name,
            "old"
        );
    }

    #[test]
    fn repeated_acquisitions_bound_wal_and_keep_pinned_values() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("registry.sqlite");
        let mut store = ObservationStore::create(&path, "UTC").unwrap();
        store
            .write_batch(&ObservationBatch {
                stations: vec![Station {
                    station_id: "s".into(),
                    provider_code: "ana".into(),
                    station_code: "1".into(),
                    name: "Station".into(),
                    latitude: None,
                    longitude: None,
                }],
                ..Default::default()
            })
            .unwrap();
        let at: NaiveDateTime = "2026-01-01T01:00:00".parse().unwrap();
        let mut first_revision = 0;
        let mut first_log_bytes = 0;
        let wal = path.with_extension("sqlite-wal");
        for update in 0..5 {
            let values = (0..3000)
                .map(|hour| {
                    (
                        at + chrono::TimeDelta::hours(hour),
                        ObservationValue::RainMm(f64::from(update)),
                    )
                })
                .collect();
            assert_eq!(
                store.upsert_ana_raw("s", at, &[("rain", values)]).unwrap(),
                3000
            );
            let log_bytes = fs::metadata(&wal).map(|m| m.len()).unwrap_or(0);
            if update == 0 {
                first_revision = store.revision().unwrap();
                first_log_bytes = log_bytes;
            } else {
                assert!(
                    log_bytes <= first_log_bytes * 2 + 4096,
                    "repeated acquisition grew the replay log to {log_bytes} bytes"
                );
            }
        }
        let pinned = ObservationStore::open_revision(&path, first_revision).unwrap();
        let before = pinned
            .samples(&pinned.manifest().unwrap(), "s.rain.raw")
            .unwrap();
        let latest = store
            .samples(&store.manifest().unwrap(), "s.rain.raw")
            .unwrap();
        assert_eq!(before.len(), 3000);
        assert_eq!(latest.len(), 3000);
        assert_eq!(before[0].value, Some(ObservationValue::RainMm(0.0)));
        assert_eq!(latest[0].value, Some(ObservationValue::RainMm(4.0)));
    }

    #[test]
    fn historical_reviews_keep_removed_edits_references_and_flags() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("registry.sqlite");
        let mut store = ObservationStore::create(&path, "UTC").unwrap();
        let at: NaiveDateTime = "2026-01-01T01:00:00".parse().unwrap();
        let sample = ObservationSample {
            series_id: "rain".into(),
            observed_at: at,
            value: Some(ObservationValue::RainMm(0.0)),
        };
        let edit = |id: &str, value| ObservationReplacement {
            replacement_id: id.into(),
            station_id: "s".into(),
            variable: "rain".into(),
            kind: ReplacementKind::Point,
            start_at: at,
            end_at: None,
            value,
            reason: String::new(),
        };
        let edits = vec![edit("replace", Some(2.0)), edit("exclude", None)];
        store
            .write_batch(&ObservationBatch {
                stations: vec![Station {
                    station_id: "s".into(),
                    provider_code: "ana".into(),
                    station_code: "1".into(),
                    name: "Station".into(),
                    latitude: None,
                    longitude: None,
                }],
                series: vec![ObservationSeries {
                    series_id: "rain".into(),
                    station_id: "s".into(),
                    variable: "rain".into(),
                    state: "raw".into(),
                    unit: "mm".into(),
                    interval_seconds: Some(3600),
                    created_at: at,
                }],
                samples: vec![sample.clone()],
                replacements: edits.clone(),
                ..Default::default()
            })
            .unwrap();
        let references = vec![
            LevelReference {
                station_id: "s".into(),
                kind: "flood".into(),
                date: None,
                level_cm: 10.0,
            },
            LevelReference {
                station_id: "s".into(),
                kind: "historical".into(),
                date: Some(at.date()),
                level_cm: 50.0,
            },
            LevelReference {
                station_id: "s".into(),
                kind: "historical".into(),
                date: Some(at.date()),
                level_cm: 75.0,
            },
        ];
        store.replace_level_references(&references).unwrap();
        let window = super::super::IntervalAxis {
            time_zone: "UTC".into(),
            bounds: vec![super::super::TimeInterval {
                start: at - chrono::TimeDelta::hours(1),
                end: at,
            }],
        };
        store
            .replace_precipitation_flags_for_revision(
                store.revision().unwrap(),
                &["rain".into()],
                &window,
                &[("rain".into(), at, "threshold".into())],
                std::slice::from_ref(&sample),
            )
            .unwrap();
        let pinned = ObservationStore::open_revision(&path, store.revision().unwrap()).unwrap();
        store
            .replace_replacements(vec![edits[1].clone(), edits[0].clone()])
            .unwrap();
        assert_eq!(store.replacement_choices().unwrap(), ["exclude", "replace"]);
        store.replace_replacements(vec![edits[1].clone()]).unwrap();
        store.replace_level_references(&[]).unwrap();
        store
            .replace_precipitation_flags_for_revision(
                store.revision().unwrap(),
                &["rain".into()],
                &window,
                &[],
                &[sample],
            )
            .unwrap();
        assert_eq!(store.replacement_choices().unwrap(), ["exclude"]);
        assert!(store.read_level_references().unwrap().is_empty());
        assert!(
            store
                .read_precipitation_flags(&["rain".into()], &window)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            pinned
                .load_replacements(&["replace".into(), "exclude".into()])
                .unwrap(),
            edits
        );
        assert_eq!(pinned.read_level_references().unwrap(), references);
        assert_eq!(
            pinned
                .read_precipitation_flags(&["rain".into()], &window)
                .unwrap()
                .len(),
            1
        );
        assert!(ObservationStore::open_revision(&path, store.revision().unwrap() + 1).is_err());
    }
}
