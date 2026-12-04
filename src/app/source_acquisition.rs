use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use chrono::{DateTime, Datelike, Days, Months, NaiveDate, TimeDelta, Timelike, Utc};
use chrono_tz::Tz;
use serde::Serialize;

use super::OperationControl;
use crate::adapters::{
    BndmetProduct, NormalizedImerg, ProviderError, SourceClient, hourly_bndmet_rain,
    hourly_bndmet_wind, native_bndmet, native_ons, normalize_native_imerg,
};
use crate::store::{
    DatasetSource, IntervalAxis, ObservationStore, ObservationValue, TimeInterval,
    WindObservations, write_grid_series,
};

#[derive(Clone, Debug)]
pub struct SourceAcquisitionRequest {
    pub source: AcquisitionSource,
    pub workspace: PathBuf,
    pub time_zone: Tz,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "provider", rename_all = "snake_case")]
pub enum AcquisitionSource {
    Bndmet {
        first_date: NaiveDate,
        last_date: NaiveDate,
        stations: Vec<String>,
        wind: bool,
    },
    OnsHourly {
        first_date: NaiveDate,
        last_date: NaiveDate,
        reservoirs: Vec<String>,
    },
    ImergEarly {
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        bbox: [f64; 4],
    },
}

#[derive(Debug, Default, Serialize)]
pub struct SourceAcquisitionReport {
    pub registered: Vec<PathBuf>,
    pub revisions: Vec<i64>,
    pub issues: Vec<String>,
    pub cancelled: bool,
    pub error: Option<String>,
}

fn codes(input: &[String]) -> Result<BTreeSet<String>, String> {
    let output = input
        .iter()
        .map(|s| s.trim().to_ascii_uppercase())
        .collect::<BTreeSet<_>>();
    if output.is_empty()
        || output.len() != input.len()
        || output.iter().any(|code| {
            code.is_empty()
                || code.len() > 24
                || !code.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
    {
        return Err(
            "supply distinct nonempty source IDs containing letters, digits or hyphens".into(),
        );
    }
    Ok(output)
}

fn check_dates(first: NaiveDate, last: NaiveDate) -> Result<(), String> {
    if first > last || !(1..=9999).contains(&first.year()) || !(1..=9999).contains(&last.year()) {
        Err("dates must be in ascending order within years 0001–9999".into())
    } else {
        Ok(())
    }
}

fn secret(name: &str) -> Result<String, String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("Set {name} to enable acquisition"))
}

struct Attempt<'a> {
    output: PathBuf,
    workspace: &'a Path,
    sources: Vec<DatasetSource>,
    source_artifacts: Vec<chua::acquisition::SourceArtifact>,
    zone: Tz,
    control: &'a OperationControl,
    client: SourceClient,
    report: SourceAcquisitionReport,
    _temporary: tempfile::TempDir,
}

impl<'a> Attempt<'a> {
    fn new(
        request: &'a SourceAcquisitionRequest,
        control: &'a OperationControl,
    ) -> Result<Self, String> {
        control.check().map_err(|e| e.to_string())?;
        let client = SourceClient::new().map_err(|e| e.to_string())?;
        super::workspace::initialize_assets(&request.workspace, request.time_zone)?;
        fs::create_dir_all(request.workspace.join("downloads")).map_err(|e| e.to_string())?;
        for entry in fs::read_dir(request.workspace.join("downloads")).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry.file_name().to_string_lossy().starts_with(".source-")
                && entry.file_type().map_err(|e| e.to_string())?.is_dir()
            {
                fs::remove_dir_all(entry.path()).map_err(|e| e.to_string())?;
            }
        }
        let temporary = tempfile::Builder::new()
            .prefix(".source-")
            .tempdir_in(request.workspace.join("downloads"))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            output: temporary.path().into(),
            workspace: &request.workspace,
            _temporary: temporary,
            sources: Vec::new(),
            source_artifacts: Vec::new(),
            zone: request.time_zone,
            control,
            client,
            report: SourceAcquisitionReport::default(),
        })
    }

    fn fetch<T>(&self, mut request: impl FnMut() -> Result<T, ProviderError>) -> Result<T, String> {
        let mut retry = 0;
        loop {
            self.control.check().map_err(|e| e.to_string())?;
            match request() {
                Err(ProviderError::Unavailable(_)) if retry < 2 => {
                    retry += 1;
                    for _ in 0..10 {
                        self.control.check().map_err(|e| e.to_string())?;
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
                result => return result.map_err(|e| e.to_string()),
            }
        }
    }

    fn receipt(&mut self, source: &chua::acquisition::NativeSource, provider: &str) {
        self.source_artifacts
            .extend(source.source_artifacts.iter().cloned());
        let receipt = &source.receipt;
        self.sources.push(DatasetSource {
            provider: provider.into(),
            source_id: receipt.identity.clone(),
            sha256: receipt.sha256.clone(),
            byte_length: receipt.byte_length,
            request_start: Some(receipt.request_range.start.to_string()),
            request_end: Some(receipt.request_range.end.to_string()),
        });
    }
    fn register_observations(
        &mut self,
        provider: &str,
        code: &str,
        variable: &str,
        rows: &[(chrono::NaiveDateTime, Option<ObservationValue>)],
        sources: &[DatasetSource],
    ) -> Result<(), String> {
        self.control.check().map_err(|e| e.to_string())?;
        let mut store = ObservationStore::open_writable(&super::observation_assets(self.workspace))
            .map_err(|e| e.to_string())?;
        let revision = store
            .register_provider_observations(provider, code, variable, rows, sources)
            .map_err(|e| e.to_string())?;
        self.report.revisions.push(revision);
        Ok(())
    }

    fn bndmet(
        &mut self,
        key: &str,
        first: NaiveDate,
        last: NaiveDate,
        stations: BTreeSet<String>,
        wind: bool,
    ) -> Result<(), String> {
        let products: &[_] = if wind {
            &[BndmetProduct::Speed, BndmetProduct::Direction]
        } else {
            &[BndmetProduct::Rain]
        };
        for station in stations {
            let source_start = self.sources.len();
            let mut conflict = false;
            let mut readings = [BTreeMap::new(), BTreeMap::new()];
            let mut start = first;
            loop {
                self.control.check().map_err(|e| e.to_string())?;
                let end = start
                    .checked_add_days(Days::new(29))
                    .map_or(last, |date| date.min(last));
                for (index, product) in products.iter().copied().enumerate() {
                    let source_before = self.sources.len();
                    let code = product.code();
                    let mut request = chua::acquisition::Request::new(
                        chua::acquisition::Source::Bndmet,
                        chua::acquisition::DateRange::new(start, end).map_err(|e| e.to_string())?,
                    );
                    request.stations = vec![station.clone()];
                    request.variables = vec![product.variable().into()];
                    request.source_timezone = Some(
                        chrono_tz::America::Sao_Paulo
                            .name()
                            .parse()
                            .map_err(|e| format!("{e}"))?,
                    );
                    let cancelled = || self.control.is_cancelled();
                    let options = chua::acquisition::NativeOptions {
                        timeout: Duration::from_secs(60),
                        inmet_api_key: Some(key),
                        source_timezone_is_default: true,
                        cancelled: Some(&cancelled),
                        ..Default::default()
                    };
                    let data = self.fetch(|| self.client.fetch(&request, &options, &self.output));
                    let result = match data {
                        Ok(sources) => {
                            let mut batches = vec![];
                            for source in &sources {
                                self.receipt(source, "inmet");
                                batches.extend(source.batches.clone());
                            }
                            native_bndmet(&batches, &station, product)
                        }
                        Err(error) => Err(error),
                    };
                    match result {
                        Ok(values) => {
                            for (at, value) in values {
                                if readings[index]
                                    .insert(at, value)
                                    .is_some_and(|prior| prior != value)
                                {
                                    conflict = true;
                                    self.report.issues.push(format!(
                                        "BNDMET {station} {code}: conflicting duplicate {at}"
                                    ));
                                }
                            }
                        }
                        Err(error) => {
                            self.sources.truncate(source_before);
                            self.report
                                .issues
                                .push(format!("BNDMET {station} {code} {start}..{end}: {error}"));
                        }
                    }
                }
                if end == last {
                    break;
                }
                start = end.succ_opt().ok_or("BNDMET date overflow")?;
            }
            if conflict {
                continue;
            }
            let sources = self.sources[source_start..].to_vec();
            let result = if wind {
                self.save_wind(&station, &readings[0], &readings[1], sources)
            } else {
                let [rain, _] = readings;
                self.save_rain(&station, rain, &sources)
            };
            if let Err(error) = result {
                self.report
                    .issues
                    .push(format!("BNDMET {station}: {error}"));
            }
        }
        Ok(())
    }

    fn save_wind(
        &mut self,
        station: &str,
        speed: &BTreeMap<DateTime<Utc>, Option<f64>>,
        direction: &BTreeMap<DateTime<Utc>, Option<f64>>,
        sources: Vec<DatasetSource>,
    ) -> Result<(), String> {
        let samples = hourly_bndmet_wind(station, speed, direction, self.zone)?;
        if !samples.iter().any(|sample| sample.wind.is_some()) {
            return Err("no complete wind observations in the requested range".into());
        }
        let wind = WindObservations {
            time_zone: self.zone.name().into(),
            samples,
        };
        wind.validate().map_err(|e| e.to_string())?;
        self.control.check().map_err(|e| e.to_string())?;
        let path = crate::store::register_station_wind(
            self.workspace,
            &format!("inmet:{station}"),
            &wind,
            sources,
        )?;
        self.report.registered.push(path);
        Ok(())
    }
    fn save_rain(
        &mut self,
        station: &str,
        readings: BTreeMap<DateTime<Utc>, Option<f64>>,
        sources: &[DatasetSource],
    ) -> Result<(), String> {
        let rows = hourly_bndmet_rain(readings, self.zone)?;
        if !rows.iter().any(|(_, v)| v.is_some()) {
            return Err("no rainfall observations in requested range".into());
        }
        let rows = rows
            .into_iter()
            .map(|(at, v)| (at, v.map(ObservationValue::RainMm)))
            .collect::<Vec<_>>();
        self.register_observations("inmet", station, "rain", &rows, sources)
    }

    fn ons(
        &mut self,
        first: NaiveDate,
        last: NaiveDate,
        reservoirs: BTreeSet<String>,
    ) -> Result<(), String> {
        let mut month = first.with_day(1).unwrap();
        let last_month = last.with_day(1).unwrap();
        let mut selected = BTreeMap::new();
        let mut conflicted = BTreeSet::new();
        loop {
            self.control.check().map_err(|e| e.to_string())?;
            let source_before = self.sources.len();
            let range_end = (month
                .checked_add_months(Months::new(1))
                .ok_or("ONS month overflow")?
                - TimeDelta::days(1))
            .min(last);
            let mut request = chua::acquisition::Request::new(
                chua::acquisition::Source::Ons,
                chua::acquisition::DateRange::new(month.max(first), range_end)
                    .map_err(|e| e.to_string())?,
            );
            request.stations = reservoirs.iter().cloned().collect();
            let cancelled = || self.control.is_cancelled();
            let options = chua::acquisition::NativeOptions {
                timeout: Duration::from_secs(60),
                cancelled: Some(&cancelled),
                ons_record_policy:
                    chua::acquisition::providers::ons::hourly::OnsRecordPolicy::Review,
                ..Default::default()
            };
            let result = match self.fetch(|| self.client.fetch(&request, &options, &self.output)) {
                Ok(sources) => {
                    let mut batches = vec![];
                    let mut invalid_measurements = vec![];
                    for source in &sources {
                        self.receipt(source, "ons");
                        batches.extend(source.batches.clone());
                        invalid_measurements.extend(source.invalid_measurements.iter().cloned());
                    }
                    native_ons(
                        &batches,
                        &invalid_measurements,
                        &reservoirs,
                        first,
                        last,
                        self.zone,
                    )
                }
                Err(error) => Err(error),
            };
            match result {
                Ok(data) => {
                    conflicted.extend(data.conflicting_hours);
                    if data.non_hourly > 0 {
                        self.report.issues.push(format!(
                            "ONS {}: skipped {} unexpected non-hourly labels",
                            month.format("%Y-%m"),
                            data.non_hourly
                        ));
                    }
                    for (id, count) in data.invalid_flows {
                        self.report.issues.push(format!(
                            "ONS {id} {}: marked {count} invalid flow measurements missing",
                            month.format("%Y-%m")
                        ));
                    }
                    for (id, hours) in data.reservoirs {
                        for hour in hours {
                            let key = (id.clone(), hour.local_hour);
                            let values = (hour.inflow, hour.outflow);
                            if selected
                                .insert(key.clone(), values)
                                .is_some_and(|prior| prior != values)
                            {
                                conflicted.insert(key);
                            }
                        }
                    }
                }
                Err(error) => {
                    self.sources.truncate(source_before);
                    self.report
                        .issues
                        .push(format!("ONS {}: {error}", month.format("%Y-%m")));
                }
            }
            if month == last_month {
                break;
            }
            month = month
                .checked_add_months(Months::new(1))
                .ok_or("ONS month overflow")?;
        }
        for (id, at) in &conflicted {
            selected.remove(&(id.clone(), *at));
            self.report
                .issues
                .push(format!("ONS {id}: conflicting readings at {at}; omitted"));
        }
        for id in reservoirs {
            let rows: Vec<_> = selected.iter().filter(|((key, _), _)| key == &id).collect();
            if !rows
                .iter()
                .any(|(_, (inflow, outflow))| inflow.is_some() || outflow.is_some())
            {
                self.report.issues.push(format!(
                    "ONS {id}: no flow observations in the requested range"
                ));
                continue;
            }
            let sources = self.sources.clone();
            for (component, index) in [("inflow", 0), ("outflow", 1)] {
                let samples = rows
                    .iter()
                    .map(|((_, at), (inflow, outflow))| {
                        (*at, if index == 0 { *inflow } else { *outflow })
                    })
                    .map(|(at, v)| (at, v.map(ObservationValue::FlowM3s)))
                    .collect::<Vec<_>>();
                if let Err(error) = self.register_observations(
                    "ons",
                    &format!("{id}:{component}"),
                    "flow",
                    &samples,
                    &sources,
                ) {
                    self.report
                        .issues
                        .push(format!("ONS {id} {component}: {error}"));
                }
            }
        }
        Ok(())
    }

    fn imerg(
        &mut self,
        key: &str,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        bbox: [f64; 4],
    ) -> Result<(), String> {
        if start.time().num_seconds_from_midnight() != 0
            || end.time().num_seconds_from_midnight() != 0
        {
            return Err("IMERG registration requires complete UTC days".into());
        }
        let mut at = start;
        while at < end {
            self.control.check().map_err(|e| e.to_string())?;
            let next = at + TimeDelta::days(1);
            let timeline = imerg_timeline(at, next, bbox, chrono_tz::UTC)?;
            if let Err(error) = self.imerg_day(key, at, next, bbox, timeline) {
                self.control.check().map_err(|e| e.to_string())?;
                self.report
                    .issues
                    .push(format!("IMERG {}: {error}", at.date_naive()));
            }
            at = next;
        }
        Ok(())
    }

    fn imerg_day(
        &mut self,
        key: &str,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        bbox: [f64; 4],
        timeline: IntervalAxis,
    ) -> Result<(), String> {
        let mut request = chua::acquisition::Request::new(
            chua::acquisition::Source::Imerg,
            chua::acquisition::DateRange::new(start.date_naive(), start.date_naive())
                .map_err(|e| e.to_string())?,
        );
        request.bbox = Some(bbox);
        let cancelled = || self.control.is_cancelled();
        let options = chua::acquisition::NativeOptions {
            timeout: Duration::from_secs(60),
            earthdata_token: Some(key),
            cancelled: Some(&cancelled),
            ..Default::default()
        };
        let sources = self.fetch(|| self.client.fetch(&request, &options, &self.output))?;
        let normalized = normalize_native_imerg(sources, start, end, bbox, self.zone)?;
        if normalized.series.timeline != timeline {
            return Err("IMERG normalized timeline differs".into());
        }
        self.publish_imerg_day(normalized)
    }
    fn publish_imerg_day(&mut self, normalized: NormalizedImerg) -> Result<(), String> {
        self.control.check().map_err(|e| e.to_string())?;
        let staged = tempfile::Builder::new()
            .prefix(".imerg-")
            .tempdir_in(&self.output)
            .map_err(|e| e.to_string())?;
        let source = staged.path().join("imerg.nc");
        write_grid_series(&source, &normalized.series).map_err(|e| e.to_string())?;
        fs::File::open(&source)
            .and_then(|file| file.sync_all())
            .map_err(|e| e.to_string())?;
        self.control.check().map_err(|e| e.to_string())?;
        let id = crate::store::register_imerg_day_with_sources(
            self.workspace,
            &source,
            normalized.sources,
        )?;
        self.report
            .registered
            .push(crate::store::registered_imerg_path(self.workspace, &id)?);
        Ok(())
    }
}

fn imerg_timeline(
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    bbox: [f64; 4],
    zone: Tz,
) -> Result<IntervalAxis, String> {
    let [w, s, e, n] = bbox;
    if !bbox.iter().all(|v| v.is_finite())
        || w < -180.0
        || e > 180.0
        || s < -90.0
        || n > 90.0
        || w >= e
        || s >= n
    {
        return Err("IMERG bounds must be west south east north within geographic limits".into());
    }
    let duration = end - start;
    if duration <= TimeDelta::zero()
        || duration > TimeDelta::days(31)
        || [start, end]
            .iter()
            .any(|time| time.minute() != 0 || time.second() != 0 || time.nanosecond() != 0)
    {
        return Err("use an ascending range of UTC hours spanning at most 31 days".into());
    }
    if start.with_timezone(&zone).minute() != 0 {
        return Err("IMERG UTC hours must align with local hours in the output timezone".into());
    }
    let hours = duration.num_hours();
    let estimated_cells = ((e - w) * 10.0).ceil() + 1.0;
    let estimated_rows = ((n - s) * 10.0).ceil() + 1.0;
    if estimated_cells * estimated_rows * hours as f64 > 12_000_000.0 {
        return Err("IMERG output is too large; reduce bounds or split the range".into());
    }
    let bounds = (0..hours)
        .map(|offset| {
            let at = start + TimeDelta::hours(offset);
            TimeInterval {
                start: at.with_timezone(&zone).naive_local(),
                end: (at + TimeDelta::hours(1))
                    .with_timezone(&zone)
                    .naive_local(),
            }
        })
        .collect();
    let axis = IntervalAxis {
        time_zone: zone.name().into(),
        bounds,
    };
    axis.validate().map_err(|e| e.to_string())?;
    Ok(axis)
}

/// Acquire, normalize and register canonical datasets; temporary downloads are discarded.
pub fn acquire_source(
    request: &SourceAcquisitionRequest,
    control: &OperationControl,
) -> Result<SourceAcquisitionReport, String> {
    let _lock =
        super::operation::lock_workspace_job(&request.workspace).map_err(|e| e.to_string())?;
    let mut attempt = Attempt::new(request, control)?;
    let result = (|| -> Result<(), String> {
        match &request.source {
            AcquisitionSource::Bndmet {
                first_date,
                last_date,
                stations,
                wind,
            } => {
                check_dates(*first_date, *last_date)?;
                let stations = codes(stations)?;
                let key = secret("INMET_API_KEY")?;
                attempt.bndmet(&key, *first_date, *last_date, stations, *wind)
            }
            AcquisitionSource::OnsHourly {
                first_date,
                last_date,
                reservoirs,
            } => {
                check_dates(*first_date, *last_date)?;
                let reservoirs = codes(reservoirs)?;
                attempt.ons(*first_date, *last_date, reservoirs)
            }
            AcquisitionSource::ImergEarly { start, end, bbox } => {
                imerg_timeline(*start, *end, *bbox, chrono_tz::UTC)?;
                let key = secret("EARTHDATA_TOKEN")?;
                attempt.imerg(&key, *start, *end, *bbox)
            }
        }
    })();
    attempt.report.cancelled = control.check().is_err();
    attempt.report.error = result.err();
    Ok(attempt.report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{ObservationSample, ObservationSelection};
    fn test_directory() -> tempfile::TempDir {
        fs::create_dir_all("runs").unwrap();
        tempfile::tempdir_in("runs").unwrap()
    }
    fn native_import(
        attempt: &mut Attempt<'_>,
        source: chua::acquisition::Source,
        name: &str,
        bytes: &[u8],
        variables: &[&str],
        station: &str,
    ) -> chua::acquisition::NativeSource {
        let file = attempt.workspace.join(name);
        fs::write(&file, bytes).unwrap();
        let day: NaiveDate = "2026-11-22".parse().unwrap();
        let end = if source == chua::acquisition::Source::Ons {
            day.succ_opt().unwrap()
        } else {
            day
        };
        let mut request = chua::acquisition::Request::new(
            source,
            chua::acquisition::DateRange::new(day, end).unwrap(),
        );
        request.stations = vec![station.into()];
        request.variables = variables.iter().map(|s| (*s).into()).collect();
        let options = chua::acquisition::NativeOptions {
            ons_record_policy: chua::acquisition::providers::ons::hourly::OnsRecordPolicy::Review,
            ..Default::default()
        };
        let mut sources = vec![];
        chua::acquisition::import_native_with_options(
            &request,
            &file,
            name,
            &attempt.output,
            &options,
            |source| {
                sources.push(source);
                Ok(())
            },
        )
        .unwrap();
        let source = sources.pop().unwrap();
        attempt.receipt(
            &source,
            if source.receipt.source == chua::acquisition::Source::Ons {
                "ons"
            } else {
                "inmet"
            },
        );
        source
    }
    fn request(workspace: &Path) -> SourceAcquisitionRequest {
        let day = "2026-11-22".parse().unwrap();
        SourceAcquisitionRequest {
            workspace: workspace.into(),
            time_zone: chrono_tz::UTC,
            source: AcquisitionSource::Bndmet {
                first_date: day,
                last_date: day,
                stations: vec!["A801".into()],
                wind: false,
            },
        }
    }
    #[test]
    fn native_rain_revision_clears_stale_flags_and_retains_frozen_history() {
        let dir = test_directory();
        let request = request(dir.path());
        let control = OperationControl::default();
        let mut attempt = Attempt::new(&request, &control).unwrap();
        let raw = br#"[["2026-11-22T09:00:00Z",0],["2026-11-22T10:00:00Z",2],["2026-11-22T11:00:00Z",null]]"#;
        let source = native_import(
            &mut attempt,
            chua::acquisition::Source::Bndmet,
            "rain.json",
            raw,
            &["rain"],
            "A801",
        );
        let sources = attempt.sources.clone();
        let rain = native_bndmet(&source.batches, "A801", BndmetProduct::Rain).unwrap();
        attempt.save_rain("A801", rain, &sources).unwrap();
        let at = "2026-11-22T10:00:00".parse().unwrap();
        let window = IntervalAxis {
            time_zone: "UTC".into(),
            bounds: vec![TimeInterval {
                start: at - TimeDelta::hours(2),
                end: at + TimeDelta::hours(1),
            }],
        };
        let root = super::super::observation_assets(dir.path());
        let mut store = ObservationStore::open_writable(&root).unwrap();
        let selection = ObservationSelection {
            provider_codes: vec!["inmet".into()],
            station_ids: vec!["inmet:A801".into()],
        };
        let (input, _) = store.read_selection(&selection, &window, &[]).unwrap();
        assert!(
            input
                .samples
                .iter()
                .any(|s| s.value == Some(ObservationValue::RainMm(0.)))
        );
        assert!(input.samples.iter().any(|s| s.value.is_none()));
        let id = input.samples[0].series_id.clone();
        let revision = store.revision().unwrap();
        let (_, flagged) = store
            .replace_precipitation_flags_for_revision(
                revision,
                std::slice::from_ref(&id),
                &window,
                &[(id.clone(), at, "threshold".into())],
                &input.samples,
            )
            .unwrap();
        drop(store);
        let unchanged = native_import(
            &mut attempt,
            chua::acquisition::Source::Bndmet,
            "rain.json",
            raw,
            &["rain"],
            "A801",
        );
        attempt
            .save_rain(
                "A801",
                native_bndmet(&unchanged.batches, "A801", BndmetProduct::Rain).unwrap(),
                &[attempt.sources.last().unwrap().clone()],
            )
            .unwrap();
        assert_eq!(
            ObservationStore::open_read_only(&root)
                .unwrap()
                .read_precipitation_flags(std::slice::from_ref(&id), &window)
                .unwrap()
                .len(),
            1
        );
        let revised = native_import(
            &mut attempt,
            chua::acquisition::Source::Bndmet,
            "rain-revised.json",
            br#"[["2026-11-22T10:00:00Z",1]]"#,
            &["rain"],
            "A801",
        );
        let sources = vec![attempt.sources.last().unwrap().clone()];
        attempt
            .save_rain(
                "A801",
                native_bndmet(&revised.batches, "A801", BndmetProduct::Rain).unwrap(),
                &sources,
            )
            .unwrap();
        let latest = ObservationStore::open_read_only(&root).unwrap();
        assert!(
            latest
                .read_precipitation_flags(std::slice::from_ref(&id), &window)
                .unwrap()
                .is_empty()
        );
        let (latest_input, _) = latest.read_selection(&selection, &window, &[]).unwrap();
        assert!(latest_input.samples.contains(&ObservationSample {
            series_id: id.clone(),
            observed_at: at,
            value: Some(ObservationValue::RainMm(1.))
        }));
        let historical = ObservationStore::open_revision(&root, flagged).unwrap();
        assert_eq!(
            historical
                .read_precipitation_flags(std::slice::from_ref(&id), &window)
                .unwrap()
                .len(),
            1
        );
        let (old, _) = historical.read_selection(&selection, &window, &[]).unwrap();
        assert!(old.samples.contains(&ObservationSample {
            series_id: id.clone(),
            observed_at: at,
            value: Some(ObservationValue::RainMm(2.))
        }));
        let provenance = latest.acquisition_provenance().unwrap();
        assert_eq!(provenance.len(), 3);
        assert_eq!(
            provenance
                .iter()
                .filter(|record| record.sha256 == source.receipt.sha256)
                .count(),
            2
        );
        assert!(
            provenance
                .iter()
                .any(|record| record.sha256 == revised.receipt.sha256)
        );
        let reviewed = latest_input
            .samples
            .iter()
            .map(|sample| crate::analysis::SelectedObservation {
                station_id: "inmet:A801".into(),
                series_id: sample.series_id.clone(),
                observed_at: sample.observed_at,
                longitude: None,
                latitude: None,
                value: match sample.value {
                    Some(ObservationValue::RainMm(value)) => Some(value),
                    _ => None,
                },
            })
            .collect::<Vec<_>>();
        let findings = crate::analysis::detect_suspect_precipitation(
            &reviewed,
            &crate::store::PrecipitationQcPolicy {
                high_threshold_mm: 0.5,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].value, 1.);
        let flags = findings
            .into_iter()
            .map(|finding| (id.clone(), finding.observed_at, finding.match_type))
            .collect::<Vec<_>>();
        let mut next_review = ObservationStore::open_writable(&root).unwrap();
        next_review
            .replace_precipitation_flags_for_revision(
                next_review.revision().unwrap(),
                std::slice::from_ref(&id),
                &window,
                &flags,
                &latest_input.samples,
            )
            .unwrap();
        assert_eq!(
            next_review
                .read_precipitation_flags(std::slice::from_ref(&id), &window)
                .unwrap(),
            flags
        );
        drop(next_review);
        control.cancel();
        assert!(
            attempt
                .save_rain("A801", Default::default(), &sources)
                .is_err()
        );
        drop((source, unchanged, revised, attempt));
        assert!(
            fs::read_dir(dir.path().join("downloads"))
                .unwrap()
                .next()
                .is_none()
        );
        assert_eq!(fs::read(dir.path().join("rain.json")).unwrap(), raw);
        fs::remove_file(dir.path().join("rain.json")).unwrap();
        assert_eq!(
            historical
                .read_selection(&selection, &window, &[])
                .unwrap()
                .0,
            old
        );
    }
    #[test]
    fn native_ons_keeps_valid_neighbors_signed_inflow_and_missing_while_omitting_conflicts() {
        let dir = test_directory();
        let request = request(dir.path());
        let control = OperationControl::default();
        let mut attempt = Attempt::new(&request, &control).unwrap();
        let raw = b"id_reservatorio;din_instante;val_vazaoafluente;val_vazaodefluente\nR;2026-11-22 01:00:00;-3.5;0\nR;2026-11-22 02:00:00;bad;NaN\nR;2026-11-22 03:00:00;2;1\nR;2026-11-22 03:00:00;3;1\nR;2026-11-22 04:00:00;4;-1\nR;2026-11-22 23:59:00;5;0\nR;2026-11-23 00:00:00;6;0\n";
        let source = native_import(
            &mut attempt,
            chua::acquisition::Source::Ons,
            "ons.csv",
            raw,
            &[],
            "R",
        );
        let day = "2026-11-22".parse().unwrap();
        let reservoirs = BTreeSet::from(["R".into()]);
        let month = native_ons(
            &source.batches,
            &source.invalid_measurements,
            &reservoirs,
            day,
            day.succ_opt().unwrap(),
            chrono_tz::UTC,
        )
        .unwrap();
        assert_eq!(month.invalid_flows["R"], 3);
        assert_eq!(month.conflicting_hours.len(), 2);
        let hours = &month.reservoirs["R"];
        assert_eq!(hours.len(), 3);
        assert_eq!((hours[0].inflow, hours[0].outflow), (Some(-3.5), Some(0.)));
        assert_eq!((hours[1].inflow, hours[1].outflow), (None, None));
        assert_eq!((hours[2].inflow, hours[2].outflow), (Some(4.), None));
        for (variable, inflow) in [("inflow", true), ("outflow", false)] {
            let rows = hours
                .iter()
                .map(|h| {
                    (
                        h.local_hour,
                        if inflow { h.inflow } else { h.outflow }.map(ObservationValue::FlowM3s),
                    )
                })
                .collect::<Vec<_>>();
            attempt
                .register_observations(
                    "ons",
                    &format!("R:{variable}"),
                    "flow",
                    &rows,
                    &attempt.sources.clone(),
                )
                .unwrap();
        }
        let root = super::super::observation_assets(dir.path());
        let store = ObservationStore::open_read_only(&root).unwrap();
        assert_eq!(store.acquisition_provenance().unwrap().len(), 2);
        assert_eq!(store.series_choices().unwrap().len(), 2);
    }
    #[test]
    fn acquisition_rejects_a_timezone_different_from_existing_station_labels() {
        let dir = test_directory();
        super::super::workspace::initialize_assets(dir.path(), chrono_tz::UTC).unwrap();
        let day = "2026-11-22".parse().unwrap();
        let request = SourceAcquisitionRequest {
            workspace: dir.path().into(),
            time_zone: chrono_tz::America::Sao_Paulo,
            source: AcquisitionSource::OnsHourly {
                first_date: day,
                last_date: day,
                reservoirs: vec!["R".into()],
            },
        };
        assert!(
            acquire_source(&request, &Default::default())
                .unwrap_err()
                .contains("timezone differs")
        );
    }

    #[test]
    fn native_wind_pairs_exact_instants_and_retains_independent_component_receipts() {
        let directory = test_directory();
        let request = request(directory.path());
        let control = OperationControl::default();
        let mut attempt = Attempt::new(&request, &control).unwrap();
        let speed = native_import(
            &mut attempt,
            chua::acquisition::Source::Bndmet,
            "speed.json",
            br#"[["2026-11-22T09:00:00Z",0],["2026-11-22T10:00:00Z",2]]"#,
            &["wind_speed"],
            "A801",
        );
        let direction = native_import(&mut attempt, chua::acquisition::Source::Bndmet, "direction.json", br#"[["2026-11-22T06:00:00-03:00",360],["2026-11-22T09:00:00Z",360],["2026-11-22T11:00:00Z",90]]"#, &["wind_direction"], "A801");
        let speed = native_bndmet(&speed.batches, "A801", BndmetProduct::Speed).unwrap();
        let direction =
            native_bndmet(&direction.batches, "A801", BndmetProduct::Direction).unwrap();
        let sources = attempt.sources.clone();
        attempt
            .save_wind("A801", &speed, &direction, sources.clone())
            .unwrap();
        let path = attempt.report.registered[0].clone();
        let stored = crate::store::read_station_wind(&path).unwrap();
        assert_eq!(stored.samples.len(), 3);
        assert_eq!(stored.samples[0].wind.unwrap().speed_mps, 0.);
        assert_eq!(stored.samples[0].wind.unwrap().direction_degrees, 360.);
        assert!(
            stored.samples[1..]
                .iter()
                .all(|sample| sample.wind.is_none())
        );
        assert_eq!(sources.len(), 2);
        assert_ne!(sources[0].sha256, sources[1].sha256);
        control.cancel();
        assert!(
            attempt
                .save_wind("A801", &speed, &direction, sources)
                .is_err()
        );
        drop(attempt);
        assert_eq!(crate::store::read_station_wind(&path).unwrap(), stored);
        assert!(
            fs::read_dir(directory.path().join("downloads"))
                .unwrap()
                .next()
                .is_none()
        );
    }
}
