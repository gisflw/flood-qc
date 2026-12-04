mod relational;
use super::{
    ForecastCorrection, ForecastSource, GridSeries, StoreError, read_grid_series, write_grid_series,
};
use chrono::{DateTime, SecondsFormat, Timelike, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Component, Path, PathBuf},
};

#[derive(Debug, Clone)]
pub struct ForecastAssetChoice {
    pub asset_id: String,
    pub provider: String,
    pub model: String,
    pub product: String,
    pub cycle_utc: String,
    pub registered_at: String,
}
#[derive(Debug, Clone)]
pub struct ForecastAsset {
    pub asset_id: String,
    pub source_id: String,
    pub native_artifact: PathBuf,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CanonicalForecastMetadata {
    pub provider: String,
    pub model: String,
    pub product: String,
    pub cycle_utc: DateTime<Utc>,
}
impl CanonicalForecastMetadata {
    fn cycle(&self) -> String {
        self.cycle_utc.to_rfc3339_opts(SecondsFormat::Secs, true)
    }

    fn validate(&self, native: &GridSeries) -> Result<(), StoreError> {
        if [&self.provider, &self.model, &self.product]
            .iter()
            .any(|text| text.trim().is_empty())
            || self.cycle_utc.nanosecond() != 0
        {
            return Err(invalid(
                "forecast metadata requires nonempty provider, model, product and a whole-second UTC cycle",
            ));
        }
        if native
            .values
            .iter()
            .zip(&native.valid)
            .any(|(value, valid)| *valid && *value < 0.0)
        {
            return Err(invalid("negative forecast rainfall"));
        }
        if native
            .timeline
            .bounds
            .iter()
            .any(|interval| (interval.end - interval.start).num_seconds() % 3600 != 0)
        {
            return Err(invalid(
                "canonical forecast intervals must span whole hours",
            ));
        }
        Ok(())
    }
}
fn new_revision_id() -> Result<String, StoreError> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| std::io::Error::other(error.to_string()))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}
fn valid_revision_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}
fn new_forecast_asset_id(identity: &ForecastIdentity) -> Result<String, StoreError> {
    Ok(format!(
        "{}-{}",
        forecast_label(identity)?,
        new_revision_id()?
    ))
}
fn forecast_label(identity: &ForecastIdentity) -> Result<String, StoreError> {
    let label = |key: &str| -> Result<String, StoreError> {
        let text = match key {
            "provider" => &identity.provider,
            "model" => &identity.model,
            "product" => &identity.product,
            _ => return Err(invalid("unknown identity label")),
        };
        let label: String = text
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .take(24)
            .collect();
        if label.is_empty() {
            return Err(invalid("empty forecast identity field"));
        }
        Ok(label)
    };
    let cycle = &identity.cycle_utc;
    let cycle = DateTime::parse_from_rfc3339(cycle)
        .map_err(|e| invalid(e.to_string()))?
        .with_timezone(&Utc)
        .format("%Y%m%dT%H%M%SZ");
    Ok(format!(
        "{}-{}-{}-{}",
        label("provider")?,
        label("model")?,
        label("product")?,
        cycle,
    ))
}
fn valid_asset_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 160
        && id.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'T' || b == b'Z'
        })
}
pub(super) fn valid_forecast_filename(filename: &str) -> bool {
    filename.strip_suffix(".nc").is_some_and(valid_asset_id)
}
fn logical_identity(
    provider: &str,
    model: &str,
    product: &str,
    cycle: &str,
    native: &GridSeries,
) -> ForecastIdentity {
    ForecastIdentity {
        provider: provider.into(),
        model: model.into(),
        product: product.into(),
        cycle_utc: cycle.into(),
        grid: ForecastGridIdentity {
            resolution_degrees: native.grid.resolution_degrees,
            latitudes: native.grid.latitudes.clone(),
            longitudes: native.grid.longitudes.clone(),
        },
        operation_timezone: native.timeline.time_zone.clone(),
    }
}
fn same_physical_grid(left: &super::RegularGridSpec, right: &super::RegularGridSpec) -> bool {
    left.resolution_degrees == right.resolution_degrees
        && left.latitudes == right.latitudes
        && left.longitudes == right.longitudes
}
pub struct ForecastSnapshotSelection {
    pub asset_id: String,
}
pub struct ForecastCatalog {
    workspace: PathBuf,
    root: PathBuf,
    database: PathBuf,
    writable: bool,
}
fn invalid(s: impl Into<String>) -> StoreError {
    StoreError::InvalidValue(s.into())
}
fn relative(p: &Path) -> Result<(), StoreError> {
    if p.as_os_str().is_empty() || p.components().any(|c| !matches!(c, Component::Normal(_))) {
        Err(StoreError::InvalidPath(format!(
            "invalid workspace-relative path {}",
            p.display()
        )))
    } else {
        Ok(())
    }
}
fn resolve(workspace: &Path, p: &Path) -> Result<PathBuf, StoreError> {
    relative(p)?;
    let joined = workspace.join(p);
    let canonical = joined.canonicalize()?;
    if !canonical.starts_with(workspace) {
        return Err(StoreError::InvalidPath("path escapes workspace".into()));
    }
    Ok(canonical)
}
pub(crate) fn create_workspace_dir(
    workspace: &Path,
    relative_path: &Path,
) -> Result<(), StoreError> {
    relative(relative_path)?;
    let mut path = PathBuf::new();
    for component in relative_path.components() {
        path.push(component.as_os_str());
        let full = workspace.join(&path);
        if let Err(err) = fs::create_dir(&full)
            && err.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(err.into());
        }
        let verified = resolve(workspace, &path)?;
        if !verified.is_dir() {
            return Err(StoreError::InvalidPath(
                "artifact component is not a directory".into(),
            ));
        }
    }
    Ok(())
}
fn digest(path: &Path) -> Result<(String, u64), StoreError> {
    if !fs::metadata(path)?.is_file() {
        return Err(invalid("forecast artifact must be a regular file"));
    }
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    let count = std::io::copy(&mut file, &mut hash)?;
    Ok((format!("{:x}", hash.finalize()), count))
}
fn copy_source(source: &Path, dest: &Path) -> Result<(), StoreError> {
    let mut input = File::open(source)?;
    let mut out = OpenOptions::new().write(true).create_new(true).open(dest)?;
    std::io::copy(&mut input, &mut out)?;
    out.flush()?;
    out.sync_all()?;
    Ok(())
}
fn check_source(source: &ForecastSource, native: &GridSeries) -> Result<(), StoreError> {
    native.validate().map_err(|e| invalid(e.to_string()))?;
    if native.provenance.source_ids.as_slice() != [source.source_id.as_str()] {
        return Err(StoreError::Integrity(
            "native source identity mismatch".into(),
        ));
    }
    if !valid_revision_id(&source.source_id) {
        return Err(invalid("invalid source identity"));
    }
    if !source
        .files
        .iter()
        .any(|file| file.kind == super::ForecastFileKind::Data)
    {
        return Err(invalid("forecast requires a data source receipt"));
    }
    for file in &source.files {
        let provider = match source.provider {
            super::ForecastProvider::Ecmwf => "ecmwf",
            super::ForecastProvider::Noaa => "noaa",
        };
        if file.source.provider != provider
            || file.source.sha256.len() != 64
            || !file
                .source
                .sha256
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            || file.source.byte_length == 0
            || file.source.source_id.trim().is_empty()
            || file.intervals.iter().any(|i| i.start > i.end)
            || file.lead_hours.is_some_and(|lead| lead < 0)
            || file
                .request_bbox
                .is_some_and(|b| !b.iter().all(|v| v.is_finite()) || b[0] >= b[2] || b[1] >= b[3])
        {
            return Err(invalid("invalid forecast source receipt"));
        }
    }
    if native.provenance.processing.get("normalization") != Some(&source.normalization_json) {
        return Err(StoreError::Integrity(
            "source normalization settings differ".into(),
        ));
    }
    if native
        .values
        .iter()
        .zip(&native.valid)
        .any(|(value, valid)| *valid && *value < 0.0)
    {
        return Err(invalid("negative forecast rainfall"));
    }
    let settings = &source.normalization_json;
    let provider = match source.provider {
        super::ForecastProvider::Ecmwf => "ecmwf",
        super::ForecastProvider::Noaa => "noaa",
    };
    let cycle = source
        .cycle_utc
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let bbox: [f64; 4] = serde_json::from_value(
        settings
            .get("crop_bbox")
            .cloned()
            .ok_or_else(|| invalid("missing crop bbox"))?,
    )
    .map_err(|e| invalid(e.to_string()))?;
    if settings.get("provider").and_then(serde_json::Value::as_str) != Some(provider)
        || settings.get("model").and_then(serde_json::Value::as_str) != Some(source.model.as_str())
        || settings.get("product").and_then(serde_json::Value::as_str)
            != Some(source.product.as_str())
        || settings
            .get("cycle_utc")
            .and_then(serde_json::Value::as_str)
            != Some(cycle.as_str())
        || settings
            .get("operation_timezone")
            .and_then(serde_json::Value::as_str)
            != Some(native.timeline.time_zone.as_str())
        || bbox != native.grid.requested_bbox
        || !matches!(
            (provider, source.model.as_str(), source.product.as_str()),
            ("ecmwf", "ifs", "fc") | ("noaa", "gfs", "fc")
        )
    {
        return Err(StoreError::Integrity(
            "normalization metadata mismatch".into(),
        ));
    }
    Ok(())
}
fn bounds(native: &GridSeries) -> (String, String) {
    let first = native.timeline.bounds.first().unwrap().start;
    let last = native.timeline.bounds.last().unwrap().end;
    (
        first.format("%Y-%m-%dT%H:%M:%S").to_string(),
        last.format("%Y-%m-%dT%H:%M:%S").to_string(),
    )
}
pub fn check_correction(c: &ForecastCorrection) -> Result<(), StoreError> {
    if c.correction_id.is_empty()
        || c.asset_id.is_empty()
        || chrono::DateTime::parse_from_rfc3339(&c.created_at).is_err()
        || c.t0_hour < 0
        || c.t1_hour < c.t0_hour
        || ![
            c.shift_lat_pixels,
            c.shift_lon_pixels,
            c.rotation_deg,
            c.multiplication_factor,
        ]
        .iter()
        .all(|x| x.is_finite())
        || c.multiplication_factor <= 0.
    {
        return Err(invalid("invalid correction"));
    }
    Ok(())
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ForecastIdentity {
    provider: String,
    model: String,
    product: String,
    cycle_utc: String,
    grid: ForecastGridIdentity,
    operation_timezone: String,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ForecastGridIdentity {
    resolution_degrees: f64,
    latitudes: Vec<f64>,
    longitudes: Vec<f64>,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum ForecastNormalization {
    Canonical(CanonicalForecastMetadata),
    Grib(GribNormalization),
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GribNormalization {
    provider: super::ForecastProvider,
    model: String,
    product: String,
    cycle_utc: DateTime<Utc>,
    operation_timezone: chrono_tz::Tz,
    crop_bbox: [f64; 4],
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AssetRecord {
    asset_id: String,
    source_id: String,
    logical_identity: ForecastIdentity,
    registered_at: String,
    provider: String,
    model: String,
    product: String,
    cycle_utc: String,
    native_artifact: PathBuf,
    native_sha256: String,
    native_byte_length: u64,
    source_format: String,
    source_files: Vec<super::ForecastSourceFile>,
    normalization: ForecastNormalization,
    operation_timezone: String,
    valid_from: String,
    valid_to: String,
}

impl AssetRecord {
    fn same_source_as(&self, other: &Self) -> bool {
        self.source_format == other.source_format
            && self.logical_identity == other.logical_identity
            && self.source_files == other.source_files
            && self.normalization == other.normalization
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Registration {
    Source,
    Selection,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ForecastInstall {
    asset_id: String,
    filename: String,
    staging: String,
}

impl ForecastCatalog {
    pub(super) fn access_lock(&self, exclusive: bool) -> Result<File, StoreError> {
        let path = self
            .workspace
            .join(&self.database)
            .with_extension("forecast.lock");
        if path
            .symlink_metadata()
            .is_ok_and(|metadata| metadata.is_symlink())
        {
            return Err(invalid("symlink in forecast catalog lock"));
        }
        let file = if exclusive {
            OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(path)?
        } else {
            File::open(path)?
        };
        if exclusive {
            file.lock()?;
        } else {
            file.lock_shared()?;
        }
        Ok(file)
    }
    fn record(&self, id: &str) -> Result<AssetRecord, StoreError> {
        if !valid_asset_id(id) {
            return Err(invalid("invalid asset ID"));
        }
        let record = relational::record(self, id)?;
        let prefix = format!("{}-", forecast_label(&record.logical_identity)?);
        if id
            .strip_prefix(&prefix)
            .is_none_or(|revision| !valid_revision_id(revision))
            || !valid_revision_id(&record.source_id)
        {
            return Err(StoreError::Integrity("forecast identity mismatch".into()));
        }
        Ok(record)
    }
    fn records(&self) -> Result<Vec<AssetRecord>, StoreError> {
        let _guard = self.access_lock(false)?;
        self.records_unlocked()
    }
    fn records_unlocked(&self) -> Result<Vec<AssetRecord>, StoreError> {
        relational::ids(&self.workspace.join(&self.database))?
            .iter()
            .map(|id| self.record(id))
            .collect()
    }
    fn choice(r: &AssetRecord) -> ForecastAssetChoice {
        ForecastAssetChoice {
            asset_id: r.asset_id.clone(),
            provider: r.provider.clone(),
            model: r.model.clone(),
            product: r.product.clone(),
            cycle_utc: r.cycle_utc.clone(),
            registered_at: r.registered_at.clone(),
        }
    }
    pub fn asset_choices(&self) -> Result<Vec<ForecastAssetChoice>, StoreError> {
        let _objects =
            super::input_sets::input_read_lock(&self.workspace).map_err(StoreError::Integrity)?;
        let _guard = self.access_lock(false)?;
        self.asset_choices_unlocked()
    }
    pub(super) fn asset_choices_unlocked(&self) -> Result<Vec<ForecastAssetChoice>, StoreError> {
        let mut result: Vec<_> = self.records_unlocked()?.iter().map(Self::choice).collect();
        result.sort_by(|a, b| {
            b.cycle_utc
                .cmp(&a.cycle_utc)
                .then(b.registered_at.cmp(&a.registered_at))
                .then(a.asset_id.cmp(&b.asset_id))
        });
        Ok(result)
    }
    pub(crate) fn covering_assets(
        &self,
        cycle_at_or_before: DateTime<Utc>,
        start: chrono::NaiveDateTime,
        end: chrono::NaiveDateTime,
        zone: &str,
    ) -> Result<Vec<ForecastAssetChoice>, StoreError> {
        let cycle = cycle_at_or_before.to_rfc3339_opts(SecondsFormat::Secs, true);
        let start = start.format("%Y-%m-%dT%H:%M:%S").to_string();
        let end = end.format("%Y-%m-%dT%H:%M:%S").to_string();
        let mut result: Vec<_> = self
            .records()?
            .iter()
            .filter(|r| {
                r.cycle_utc <= cycle
                    && r.valid_from <= start
                    && r.valid_to >= end
                    && r.operation_timezone == zone
            })
            .map(Self::choice)
            .collect();
        result.sort_by(|a, b| {
            (&a.provider, &a.model, &a.product)
                .cmp(&(&b.provider, &b.model, &b.product))
                .then(b.cycle_utc.cmp(&a.cycle_utc))
                .then(b.registered_at.cmp(&a.registered_at))
                .then(a.asset_id.cmp(&b.asset_id))
        });
        Ok(result)
    }
    pub fn open_read_only(workspace: &Path, catalog: &Path) -> Result<Self, StoreError> {
        Self::open_existing(workspace, catalog, false)
    }
    pub fn open_writable(workspace: &Path, catalog: &Path) -> Result<Self, StoreError> {
        Self::open_existing(workspace, catalog, true)
    }
    fn open_existing(workspace: &Path, catalog: &Path, writable: bool) -> Result<Self, StoreError> {
        let result = Self::location(workspace, catalog, writable)?;
        let path = resolve(&result.workspace, &result.database)?;
        if !path.is_file() {
            return Err(invalid("forecast catalog must be a SQLite registry"));
        }
        relational::ids(&path)?;
        if writable {
            let _guard = result.access_lock(true)?;
            result.recover_install()?;
        }
        Ok(result)
    }
    fn location(workspace: &Path, catalog: &Path, writable: bool) -> Result<Self, StoreError> {
        let workspace = workspace.canonicalize()?;
        let database = if catalog.is_absolute() {
            catalog
                .strip_prefix(&workspace)
                .map_err(|_| invalid("catalog outside workspace"))?
                .to_path_buf()
        } else {
            catalog.to_path_buf()
        };
        relative(&database)?;
        if database
            .extension()
            .is_none_or(|extension| extension != "sqlite")
        {
            return Err(invalid("forecast catalog must name the SQLite registry"));
        }
        let parent = database
            .parent()
            .ok_or_else(|| invalid("registry needs a parent directory"))?;
        let root = parent.join("objects/forecast");
        Ok(Self {
            workspace,
            root,
            database,
            writable,
        })
    }
    pub fn open(
        workspace: &Path,
        catalog: &Path,
        artifact_root: &Path,
    ) -> Result<Self, StoreError> {
        let result = Self::location(workspace, catalog, true)?;
        let artifacts = if artifact_root.is_absolute() {
            artifact_root
                .strip_prefix(&result.workspace)
                .map_err(|_| invalid("artifacts outside workspace"))?
        } else {
            artifact_root
        };
        if artifacts != result.root {
            return Err(invalid(
                "forecast objects must be adjacent to the registry under objects/forecast",
            ));
        }
        create_workspace_dir(&result.workspace, &result.root)?;
        if result.workspace.join(&result.database).exists() {
            relational::ids(&result.workspace.join(&result.database))?;
        }
        {
            let _guard = result.access_lock(true)?;
            result.recover_install()?;
        }
        Ok(result)
    }
    fn intent_path(&self) -> PathBuf {
        self.workspace
            .join(&self.database)
            .with_extension("forecast-publication.toml")
    }
    pub(super) fn recover_install(&self) -> Result<(), StoreError> {
        let path = self.intent_path();
        if !path.exists() {
            return self.clean_staging();
        }
        let intent: ForecastInstall = super::read_draft(&path).map_err(StoreError::Integrity)?;
        if !valid_asset_id(&intent.asset_id)
            || !valid_forecast_filename(&intent.filename)
            || !intent.staging.starts_with(".forecast-")
            || Path::new(&intent.staging).components().count() != 1
        {
            return Err(invalid("invalid forecast installation intent"));
        }
        let root = self.workspace.join(&self.root);
        let target = root.join(&intent.filename);
        let committed =
            relational::ids(&self.workspace.join(&self.database))?.contains(&intent.asset_id);
        let payload = root.join(&intent.staging).join("native.nc");
        if !committed
            && target.exists()
            && payload.exists()
            && same_file::is_same_file(&target, &payload)?
        {
            fs::remove_file(target)?;
        }
        let stage = root.join(intent.staging);
        if stage.exists() {
            if stage.symlink_metadata()?.is_symlink() {
                return Err(invalid("symlink in forecast stage"));
            }
            fs::remove_dir_all(stage)?;
        }
        super::sync_directory(&root).map_err(StoreError::Integrity)?;
        fs::remove_file(path)?;
        super::sync_directory(
            self.workspace
                .join(&self.database)
                .parent()
                .ok_or_else(|| invalid("registry needs a parent"))?,
        )
        .map_err(StoreError::Integrity)?;
        self.clean_staging()
    }
    fn clean_staging(&self) -> Result<(), StoreError> {
        let root = self.workspace.join(&self.root);
        if !root.exists() {
            return Ok(());
        }
        for entry in fs::read_dir(&root)? {
            let entry = entry?;
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with(".forecast-")
            {
                if !entry.file_type()?.is_dir() {
                    return Err(invalid("invalid abandoned forecast stage"));
                }
                fs::remove_dir_all(entry.path())?;
            }
        }
        super::sync_directory(&root).map_err(StoreError::Integrity)
    }
    pub(crate) fn check_native_available(&self, id: &str) -> Result<(), StoreError> {
        let _guard = self.access_lock(false)?;
        self.check_native_available_unlocked(id)
    }
    pub(super) fn native_path_unlocked(&self, id: &str) -> Result<PathBuf, StoreError> {
        Ok(self.record(id)?.native_artifact)
    }
    pub(crate) fn native_path(&self, id: &str) -> Result<PathBuf, StoreError> {
        let _guard = self.access_lock(false)?;
        self.native_path_unlocked(id)
    }
    pub(super) fn check_native_available_unlocked(&self, id: &str) -> Result<(), StoreError> {
        let record = self.record(id)?;
        let path = resolve(&self.workspace, &record.native_artifact)?;
        if digest(&path)? != (record.native_sha256, record.native_byte_length) {
            return Err(StoreError::Integrity("native length mismatch".into()));
        }
        Ok(())
    }
    fn commit(
        &self,
        mut record: AssetRecord,
        source: &Path,
        series: &GridSeries,
        canonical: bool,
        registration: Registration,
    ) -> Result<ForecastAsset, StoreError> {
        if !self.writable {
            return Err(invalid("forecast catalog is read-only"));
        }
        let _objects =
            super::input_sets::input_read_lock(&self.workspace).map_err(StoreError::Integrity)?;
        if self
            .workspace
            .join("work/.prune-publication.toml")
            .try_exists()?
        {
            return Err(invalid(
                "pending history pruning must recover before forecast registration",
            ));
        }
        let _guard = self.access_lock(true)?;
        let root = resolve(&self.workspace, &self.root)?;
        self.recover_install()?;
        let database = self.workspace.join(&self.database);
        if !database.exists() {
            super::ObservationStore::create(&database, &series.timeline.time_zone)
                .map_err(|error| invalid(error.to_string()))?;
        }
        let ids = relational::ids(&database)?;
        if registration == Registration::Source {
            for id in &ids {
                let prior = self.record(id)?;
                if prior.same_source_as(&record) {
                    record.asset_id = prior.asset_id;
                    record.source_id = prior.source_id;
                    break;
                }
            }
        }
        if ids.contains(&record.asset_id) {
            let prior = self.record(&record.asset_id)?;
            if prior.source_id != record.source_id
                || !prior.same_source_as(&record)
                || registration == Registration::Selection
                    && (prior.native_sha256 != record.native_sha256
                        || prior.native_byte_length != record.native_byte_length
                        || prior.registered_at != record.registered_at)
            {
                return Err(StoreError::Integrity(
                    "retained forecast identity is bound to different source facts".into(),
                ));
            }
            let (asset, previous) = self.load_native_unlocked(&record.asset_id)?;
            if previous.timeline != series.timeline
                || !same_physical_grid(&previous.grid, &series.grid)
                || previous.valid != series.valid
                || previous
                    .values
                    .iter()
                    .zip(&series.values)
                    .zip(&series.valid)
                    .any(|((a, b), valid)| *valid && a != b)
            {
                return Err(StoreError::Integrity("retained native grid differs".into()));
            }
            return Ok(asset);
        }
        let stage = tempfile::Builder::new()
            .prefix(".forecast-")
            .tempdir_in(&root)?;
        let native = stage.path().join("native.nc");
        if canonical {
            copy_source(source, &native)?;
        } else {
            write_grid_series(&native, series)?;
        }
        File::open(&native)?.sync_all()?;
        super::file_catalog::publication_boundary("forecast_staged");
        let native_identity = digest(&native)?;
        if registration == Registration::Selection
            && native_identity != (record.native_sha256.clone(), record.native_byte_length)
        {
            return Err(StoreError::Integrity(
                "retained forecast bytes changed during import".into(),
            ));
        }
        (record.native_sha256, record.native_byte_length) = native_identity;
        if canonical
            && record.source_format == "netcdf"
            && (record.native_sha256.clone(), record.native_byte_length)
                != (
                    record.source_files[0].source.sha256.clone(),
                    record.source_files[0].source.byte_length,
                )
        {
            return Err(StoreError::Integrity(
                "source changed during canonical registration".into(),
            ));
        }
        let verified = read_grid_series(&native)?;
        if verified.timeline != series.timeline
            || !same_physical_grid(&verified.grid, &series.grid)
            || verified.valid != series.valid
            || verified
                .values
                .iter()
                .zip(&series.values)
                .zip(&series.valid)
                .any(|((left, right), valid)| *valid && left != right)
        {
            return Err(StoreError::Integrity(
                "normalized forecast differs after serialization".into(),
            ));
        }

        let reserved = super::ObservationStore::with_catalog(&database, false, |connection| {
            pollster::block_on(super::file_names::registered(connection, "forecast"))
        })
        .map_err(StoreError::Integrity)?;
        let filename = super::file_names::available(
            &root,
            &forecast_label(&record.logical_identity)?,
            "nc",
            &reserved,
        )
        .map_err(StoreError::Integrity)?;
        record.native_artifact = self.root.join(&filename);
        let intent = ForecastInstall {
            asset_id: record.asset_id.clone(),
            filename,
            staging: stage
                .path()
                .file_name()
                .ok_or_else(|| invalid("missing stage name"))?
                .to_string_lossy()
                .into_owned(),
        };
        super::write_draft(&self.intent_path(), &intent).map_err(StoreError::Integrity)?;
        super::sync_directory(
            self.intent_path()
                .parent()
                .ok_or_else(|| invalid("missing catalog parent"))?,
        )
        .map_err(StoreError::Integrity)?;
        super::file_catalog::publication_boundary("forecast_intent");
        let result = (|| {
            fs::hard_link(&native, self.workspace.join(&record.native_artifact))?;
            super::sync_directory(&root).map_err(StoreError::Integrity)?;
            super::file_catalog::publication_boundary("forecast_payload");
            relational::insert(&database, &record, series)?;
            super::file_catalog::publication_boundary("forecast_catalog");
            Ok::<_, StoreError>(())
        })();
        // Once the catalog commits, a surviving cleanup intent is recoverable
        // bookkeeping and does not invalidate the installed canonical dataset.
        let _recovered = self.recover_install();
        result?;
        let (asset, previous) = self.load_native_unlocked(&record.asset_id)?;
        if previous.timeline != series.timeline
            || !same_physical_grid(&previous.grid, &series.grid)
            || previous.valid != series.valid
            || previous
                .values
                .iter()
                .zip(&series.values)
                .zip(&series.valid)
                .any(|((a, b), valid)| *valid && a != b)
        {
            return Err(StoreError::Integrity("retained native grid differs".into()));
        }
        Ok(asset)
    }
    pub fn register_canonical(
        &mut self,
        source: &Path,
        metadata: &CanonicalForecastMetadata,
    ) -> Result<ForecastAsset, StoreError> {
        self.register_canonical_with_force(source, metadata, false)
    }
    pub fn register_canonical_force(
        &mut self,
        source: &Path,
        metadata: &CanonicalForecastMetadata,
    ) -> Result<ForecastAsset, StoreError> {
        self.register_canonical_with_force(source, metadata, true)
    }
    fn register_canonical_with_force(
        &mut self,
        source: &Path,
        metadata: &CanonicalForecastMetadata,
        _force: bool,
    ) -> Result<ForecastAsset, StoreError> {
        let (sha, len) = digest(source)?;
        let series = read_grid_series(source)?;
        metadata.validate(&series)?;
        let settings = serde_json::to_value(metadata).map_err(|e| invalid(e.to_string()))?;
        let source_id = new_revision_id()?;
        let (start, end) = bounds(&series);
        let logical_identity = logical_identity(
            &metadata.provider,
            &metadata.model,
            &metadata.product,
            &metadata.cycle(),
            &series,
        );
        let record = AssetRecord {
            asset_id: new_forecast_asset_id(&logical_identity)?,
            source_id,
            logical_identity,
            registered_at: Utc::now().to_rfc3339_opts(SecondsFormat::Nanos, true),
            provider: metadata.provider.clone(),
            model: metadata.model.clone(),
            product: metadata.product.clone(),
            cycle_utc: metadata.cycle(),
            native_artifact: PathBuf::new(),
            native_sha256: String::new(),
            native_byte_length: 0,
            source_format: "netcdf".into(),
            source_files: vec![super::ForecastSourceFile {
                source: super::DatasetSource {
                    provider: metadata.provider.clone(),
                    source_id: source
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("canonical-netcdf")
                        .into(),
                    sha256: sha,
                    byte_length: len,
                    request_start: None,
                    request_end: None,
                },
                lead_hours: None,
                intervals: Vec::new(),
                kind: super::ForecastFileKind::Data,
                request_bbox: None,
            }],
            normalization: serde_json::from_value(settings).map_err(|e| invalid(e.to_string()))?,
            operation_timezone: series.timeline.time_zone.clone(),
            valid_from: start,
            valid_to: end,
        };
        self.commit(record, source, &series, true, Registration::Source)
    }
    pub fn register_native(
        &mut self,
        source_path: &Path,
        source: &ForecastSource,
        native: &GridSeries,
    ) -> Result<ForecastAsset, StoreError> {
        self.register_native_with_force(source_path, source, native, false)
    }
    pub fn register_native_force(
        &mut self,
        source_path: &Path,
        source: &ForecastSource,
        native: &GridSeries,
    ) -> Result<ForecastAsset, StoreError> {
        self.register_native_with_force(source_path, source, native, true)
    }
    fn register_native_with_force(
        &mut self,
        source_path: &Path,
        source: &ForecastSource,
        native: &GridSeries,
        force: bool,
    ) -> Result<ForecastAsset, StoreError> {
        check_source(source, native)?;
        if source.files.len() != 1
            || digest(source_path)?
                != (
                    source.files[0].source.sha256.clone(),
                    source.files[0].source.byte_length,
                )
        {
            return Err(StoreError::Integrity(
                "source changed during normalization".into(),
            ));
        }
        self.register_native_sources(source, native, force)
    }
    /// Register already parsed native sources with their individual byte receipts.
    /// The immutable canonical dataset and all receipt rows publish together.
    pub fn register_native_sources(
        &mut self,
        source: &ForecastSource,
        native: &GridSeries,
        _force: bool,
    ) -> Result<ForecastAsset, StoreError> {
        check_source(source, native)?;
        let (start, end) = bounds(native);
        let provider = match source.provider {
            super::ForecastProvider::Ecmwf => "ecmwf",
            super::ForecastProvider::Noaa => "noaa",
        };
        let logical_identity = logical_identity(
            provider,
            &source.model,
            &source.product,
            &source.cycle_utc.to_rfc3339_opts(SecondsFormat::Secs, true),
            native,
        );
        let record = AssetRecord {
            asset_id: new_forecast_asset_id(&logical_identity)?,
            source_id: source.source_id.clone(),
            logical_identity,
            registered_at: Utc::now().to_rfc3339_opts(SecondsFormat::Nanos, true),
            provider: provider.into(),
            model: source.model.clone(),
            product: source.product.clone(),
            cycle_utc: source.cycle_utc.to_rfc3339_opts(SecondsFormat::Secs, true),
            native_artifact: PathBuf::new(),
            native_sha256: String::new(),
            native_byte_length: 0,
            source_format: "grib2".into(),
            source_files: source.files.clone(),
            normalization: serde_json::from_value(source.normalization_json.clone())
                .map_err(|e| invalid(e.to_string()))?,
            operation_timezone: native.timeline.time_zone.clone(),
            valid_from: start,
            valid_to: end,
        };
        self.commit(record, Path::new(""), native, false, Registration::Source)
    }
    /// Return the declared native content identity without reading the grid.
    /// Loading the native grid independently verifies these values against its bytes.
    /// Individual provider/import file receipts retained after raw-file disposal.
    pub fn source_files(
        &self,
        asset_id: &str,
    ) -> Result<Vec<super::ForecastSourceFile>, StoreError> {
        let _guard = self.access_lock(false)?;
        Ok(self.record(asset_id)?.source_files)
    }
    pub fn native_identity(&self, asset_id: &str) -> Result<(String, u64), StoreError> {
        let _guard = self.access_lock(false)?;
        let record = self.record(asset_id)?;
        Ok((record.native_sha256, record.native_byte_length))
    }
    pub fn load_native(&self, asset_id: &str) -> Result<(ForecastAsset, GridSeries), StoreError> {
        let _objects =
            super::input_sets::input_read_lock(&self.workspace).map_err(StoreError::Integrity)?;
        let _guard = self.access_lock(false)?;
        self.load_native_unlocked(asset_id)
    }
    fn load_native_unlocked(
        &self,
        asset_id: &str,
    ) -> Result<(ForecastAsset, GridSeries), StoreError> {
        let r = self.record(asset_id)?;
        if digest(&resolve(&self.workspace, &r.native_artifact)?)?
            != (r.native_sha256.clone(), r.native_byte_length)
        {
            return Err(StoreError::Integrity(
                "native forecast digest mismatch".into(),
            ));
        }
        let series = read_grid_series(&self.workspace.join(&r.native_artifact))?;
        if logical_identity(&r.provider, &r.model, &r.product, &r.cycle_utc, &series)
            != r.logical_identity
        {
            return Err(StoreError::Integrity(
                "forecast identity metadata mismatch".into(),
            ));
        }
        if series.timeline.time_zone != r.operation_timezone
            || bounds(&series) != (r.valid_from.clone(), r.valid_to.clone())
        {
            return Err(StoreError::Integrity("forecast metadata mismatch".into()));
        }
        if r.source_format == "netcdf" {
            let metadata: CanonicalForecastMetadata = serde_json::from_value(
                serde_json::to_value(&r.normalization).map_err(|e| invalid(e.to_string()))?,
            )
            .map_err(|e| StoreError::Integrity(e.to_string()))?;
            if r.source_files.len() != 1
                || metadata.provider != r.provider
                || metadata.model != r.model
                || metadata.product != r.product
                || metadata.cycle() != r.cycle_utc
                || r.source_files[0].kind != super::ForecastFileKind::Data
                || r.source_files[0].source.provider != r.provider
                || r.source_files[0].source.sha256 != r.native_sha256
                || r.source_files[0].source.byte_length != r.native_byte_length
            {
                return Err(StoreError::Integrity("forecast metadata mismatch".into()));
            }
            metadata.validate(&series)?;
        } else if r.source_format == "grib2" {
            let provider = match r.provider.as_str() {
                "ecmwf" => super::ForecastProvider::Ecmwf,
                "noaa" => super::ForecastProvider::Noaa,
                _ => return Err(invalid("unknown provider")),
            };
            let source = ForecastSource {
                source_id: r.source_id.clone(),
                provider,
                model: r.model.clone(),
                product: r.product.clone(),
                cycle_utc: DateTime::parse_from_rfc3339(&r.cycle_utc)
                    .map_err(|e| invalid(e.to_string()))?
                    .to_utc(),
                files: r.source_files.clone(),
                normalization_json: serde_json::to_value(&r.normalization)
                    .map_err(|e| invalid(e.to_string()))?,
            };
            check_source(&source, &series)?;
        } else {
            return Err(invalid("unknown forecast format"));
        }
        Ok((
            ForecastAsset {
                asset_id: r.asset_id,
                source_id: r.source_id,
                native_artifact: r.native_artifact,
            },
            series,
        ))
    }
    pub(crate) fn load_for_run(
        &self,
        asset_id: &str,
    ) -> Result<(ForecastAsset, GridSeries), StoreError> {
        let _guard = self.access_lock(false)?;
        let (asset, mut native) = self.load_native_unlocked(asset_id)?;
        self.selected_provenance(&asset, &mut native)?;
        Ok((asset, native))
    }
    fn selected_provenance(
        &self,
        asset: &ForecastAsset,
        native: &mut GridSeries,
    ) -> Result<(), StoreError> {
        let r = self.record(&asset.asset_id)?;
        let processing = &mut native.provenance.processing;
        if r.source_format == "netcdf" {
            *processing = serde_json::json!({"parent": std::mem::take(processing), "normalization": r.normalization, "asset_id": asset.asset_id});
        } else if let Some(map) = processing.as_object_mut() {
            map.insert("asset_id".into(), asset.asset_id.clone().into());
        }
        Ok(())
    }
    pub(super) fn remove_catalog_entry(&self, id: &str) -> Result<(), StoreError> {
        if !valid_asset_id(id) {
            return Err(invalid("invalid forecast identity"));
        }
        super::ObservationStore::with_catalog(
            &self.workspace.join(&self.database),
            true,
            |connection| {
                pollster::block_on(async {
                    connection
                        .execute(
                            "DELETE FROM forecast_source_interval WHERE asset_id=?1",
                            [id],
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                    connection
                        .execute("DELETE FROM forecast_source_file WHERE asset_id=?1", [id])
                        .await
                        .map_err(|e| e.to_string())?;
                    connection
                        .execute("DELETE FROM forecast_coordinate WHERE asset_id=?1", [id])
                        .await
                        .map_err(|e| e.to_string())?;
                    connection
                        .execute("DELETE FROM forecast_asset WHERE asset_id=?1", [id])
                        .await
                        .map_err(|error| error.to_string())?;
                    Ok(())
                })
            },
        )
        .map_err(StoreError::Integrity)
    }
    pub(crate) fn import_selected(&self, origin: &Self, ids: &[String]) -> Result<(), StoreError> {
        let _objects =
            super::input_sets::input_read_lock(&origin.workspace).map_err(StoreError::Integrity)?;
        for id in ids {
            let (asset, native) = origin.load_native(id)?;
            let record = origin.record(id)?;
            self.commit(
                record,
                &origin.workspace.join(asset.native_artifact),
                &native,
                true,
                Registration::Selection,
            )?;
        }
        Ok(())
    }

    pub fn snapshot_selected_values(
        &self,
        destination: &Path,
        selections: &[ForecastSnapshotSelection],
    ) -> Result<Vec<(ForecastAsset, GridSeries)>, StoreError> {
        self.snapshot_selected_named(destination, selections, &std::collections::BTreeMap::new())
    }
    pub(crate) fn snapshot_selected_named(
        &self,
        destination: &Path,
        selections: &[ForecastSnapshotSelection],
        filenames: &std::collections::BTreeMap<String, PathBuf>,
    ) -> Result<Vec<(ForecastAsset, GridSeries)>, StoreError> {
        let _objects =
            super::input_sets::input_read_lock(&self.workspace).map_err(StoreError::Integrity)?;
        let _guard = self.access_lock(false)?;
        fs::create_dir_all(destination)?;
        let snapshot = Self::open(
            destination,
            Path::new("registry.sqlite"),
            Path::new("objects/forecast"),
        )?;
        let mut selected = Vec::new();
        for selection in selections {
            let (asset, mut native) = self.load_native_unlocked(&selection.asset_id)?;
            let mut record = self.record(&selection.asset_id)?;
            let database = destination.join("registry.sqlite");
            if !database.exists() {
                super::ObservationStore::create(&database, &native.timeline.time_zone)
                    .map_err(|error| invalid(error.to_string()))?;
            }
            let filename = filenames
                .get(&asset.asset_id)
                .map(PathBuf::as_path)
                .unwrap_or(Path::new(
                    asset
                        .native_artifact
                        .file_name()
                        .ok_or_else(|| invalid("missing forecast filename"))?,
                ));
            if filename
                .to_str()
                .is_none_or(|name| !valid_forecast_filename(name))
            {
                return Err(invalid("invalid snapshot forecast filename"));
            }
            let target = destination.join("objects/forecast").join(filename);
            if !target.exists() {
                copy_source(&self.workspace.join(&asset.native_artifact), &target)?;
            }
            if digest(&target)? != (record.native_sha256.clone(), record.native_byte_length) {
                return Err(StoreError::Integrity("snapshot forecast changed".into()));
            }
            if !relational::ids(&database)?.contains(&asset.asset_id) {
                record.native_artifact = Path::new("objects/forecast").join(filename);
                relational::insert(&database, &record, &native)?;
            }
            self.selected_provenance(&asset, &mut native)?;
            snapshot.load_native(&asset.asset_id)?;
            selected.push((asset, native));
        }
        if !selected.is_empty() {
            super::ObservationStore::checkpoint_catalog(&destination.join("registry.sqlite"))
                .map_err(StoreError::Integrity)?;
        }
        Ok(selected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{IntervalAxis, Provenance, RegularGridSpec, TimeInterval};

    fn sample() -> GridSeries {
        let start = chrono::NaiveDate::from_ymd_opt(2026, 1, 1)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap();
        GridSeries {
            timeline: IntervalAxis {
                time_zone: "UTC".into(),
                bounds: vec![TimeInterval {
                    start,
                    end: start + chrono::Duration::hours(1),
                }],
            },
            grid: RegularGridSpec {
                requested_bbox: [0., 0., 1., 1.],
                resolution_degrees: 1.,
                latitudes: vec![0.5],
                longitudes: vec![0.5],
                effective_bbox: [0., 0., 1., 1.],
            },
            values: vec![3.],
            valid: vec![true],
            provenance: Provenance {
                source_ids: vec!["fixture".into()],
                processing: serde_json::json!({}),
            },
        }
    }

    #[test]
    fn selected_import_preserves_ids_when_matching_data_has_independent_local_ids() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("input.nc");
        let grid = sample();
        write_grid_series(&source, &grid).unwrap();
        let metadata = CanonicalForecastMetadata {
            provider: "fixture".into(),
            model: "model".into(),
            product: "rain".into(),
            cycle_utc: "2026-01-01T00:00:00Z".parse().unwrap(),
        };
        let origin = directory.path().join("origin");
        let receiver = directory.path().join("receiver");
        fs::create_dir(&origin).unwrap();
        fs::create_dir(&receiver).unwrap();
        let mut origin = ForecastCatalog::open(
            &origin,
            Path::new("assets/registry.sqlite"),
            Path::new("assets/objects/forecast"),
        )
        .unwrap();
        let mut receiver = ForecastCatalog::open(
            &receiver,
            Path::new("assets/registry.sqlite"),
            Path::new("assets/objects/forecast"),
        )
        .unwrap();
        let selected = origin.register_canonical(&source, &metadata).unwrap();
        let local = receiver.register_canonical(&source, &metadata).unwrap();
        assert_ne!(selected.asset_id, local.asset_id);
        let ids = std::slice::from_ref(&selected.asset_id);
        receiver.import_selected(&origin, ids).unwrap();
        let (imported, values) = receiver.load_native(&selected.asset_id).unwrap();
        assert_eq!(imported.source_id, selected.source_id);
        assert_eq!(values, grid);
        assert_eq!(
            receiver.native_identity(&selected.asset_id).unwrap(),
            origin.native_identity(&selected.asset_id).unwrap()
        );
        assert_eq!(receiver.load_native(&local.asset_id).unwrap().1, grid);
        assert_ne!(imported.native_artifact, local.native_artifact);
        receiver.import_selected(&origin, ids).unwrap();
        assert_eq!(receiver.asset_choices().unwrap().len(), 2);
        assert_eq!(
            receiver
                .load_native(&selected.asset_id)
                .unwrap()
                .0
                .native_artifact,
            imported.native_artifact
        );
    }

    #[test]
    fn canonical_asset_survives_original_removal_and_detects_grid_corruption() {
        fs::create_dir_all("runs").unwrap();
        let workspace = tempfile::tempdir_in("runs").unwrap();
        let workspace = workspace.path();
        let grid = sample();
        let input = workspace.join("input.nc");
        write_grid_series(&input, &grid).unwrap();
        let metadata = CanonicalForecastMetadata {
            provider: "fixture".into(),
            model: "model".into(),
            product: "rain".into(),
            cycle_utc: DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
                .unwrap()
                .to_utc(),
        };
        let mut catalog = ForecastCatalog::open(
            workspace,
            Path::new("assets/registry.sqlite"),
            Path::new("assets/objects/forecast"),
        )
        .unwrap();
        let asset = catalog.register_canonical(&input, &metadata).unwrap();
        fs::remove_file(input).unwrap();
        assert_eq!(catalog.load_native(&asset.asset_id).unwrap().1.values, [3.]);
        fs::write(workspace.join(&asset.native_artifact), b"corrupt").unwrap();
        assert!(catalog.load_native(&asset.asset_id).is_err());
    }
}
