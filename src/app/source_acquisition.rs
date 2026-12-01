use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use chrono::{DateTime, Datelike, Days, Months, NaiveDate, TimeDelta, Timelike, Utc};
use chrono_tz::Tz;
use reqwest::header::HeaderValue;
use serde::Serialize;

use super::OperationControl;
use crate::adapters::{
    BndmetProduct, ProviderError, SourceClient, hourly_bndmet_rain, hourly_bndmet_wind,
    imerg_catalog, imerg_hour_depth, parse_bndmet, parse_ons, read_imerg_granule,
};
use crate::store::{
    DatasetSource, GridSeries, IntervalAxis, ObservationStore, ObservationValue, Provenance,
    TimeInterval, WindObservations, digest_file, write_grid_series, write_new_atomic,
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

fn secret(name: &str, prefix: &str) -> Result<HeaderValue, String> {
    let value = std::env::var(name).map_err(|_| format!("Set {name} to enable acquisition"))?;
    let value = value.trim();
    if value.is_empty() {
        return Err(format!("Set {name} to enable acquisition"));
    }
    let mut header = HeaderValue::from_str(&format!("{prefix}{value}"))
        .map_err(|_| format!("{name} is not a usable HTTP credential"))?;
    header.set_sensitive(true);
    Ok(header)
}

struct Attempt<'a> {
    output: PathBuf,
    workspace: &'a Path,
    _temporary: tempfile::TempDir,
    sources: Vec<DatasetSource>,
    zone: Tz,
    control: &'a OperationControl,
    client: SourceClient,
    report: SourceAcquisitionReport,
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
        fs::create_dir(temporary.path().join("raw")).map_err(|e| e.to_string())?;
        Ok(Self {
            output: temporary.path().into(),
            workspace: &request.workspace,
            _temporary: temporary,
            sources: Vec::new(),
            zone: request.time_zone,
            control,
            client,
            report: SourceAcquisitionReport::default(),
        })
    }

    fn fetch(
        &self,
        mut request: impl FnMut() -> Result<Vec<u8>, ProviderError>,
    ) -> Result<Vec<u8>, String> {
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

    fn original(
        &mut self,
        name: &str,
        bytes: &[u8],
        provider: &str,
        start: Option<String>,
        end: Option<String>,
    ) -> Result<PathBuf, String> {
        let path = self.output.join("raw").join(name);
        write_new_atomic(&path, bytes)?;
        let (sha256, byte_length) = digest_file(&path)?;
        self.sources.push(DatasetSource {
            provider: provider.into(),
            source_id: name.into(),
            sha256,
            byte_length,
            request_start: start,
            request_end: end,
        });
        Ok(path)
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
        key: &HeaderValue,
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
                    let data = self.fetch(|| self.client.bndmet(key, &station, code, start, end));
                    let result = match data {
                        Ok(bytes) => {
                            self.original(
                                &format!("{station}-{code}-{start}--{end}.json"),
                                &bytes,
                                "inmet",
                                Some(start.to_string()),
                                Some(end.to_string()),
                            )?;
                            parse_bndmet(&bytes, &station, product, start, end)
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
            let result = match self.fetch(|| self.client.ons(month)) {
                Ok(bytes) => {
                    self.original(
                        &format!("DADOS_HIDROLOGICOS_HO_{}.csv", month.format("%Y_%m")),
                        &bytes,
                        "ons",
                        Some(month.to_string()),
                        Some(
                            (month
                                .checked_add_months(Months::new(1))
                                .ok_or("ONS month overflow")?
                                - TimeDelta::days(1))
                            .to_string(),
                        ),
                    )?;
                    parse_ons(&bytes, &reservoirs, first, last, self.zone)
                }
                Err(error) => Err(error),
            };
            match result {
                Ok(data) => {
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
        key: &HeaderValue,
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
        key: &HeaderValue,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        bbox: [f64; 4],
        timeline: IntervalAxis,
    ) -> Result<(), String> {
        let temporal = format!(
            "{},{}",
            start.to_rfc3339(),
            (end - TimeDelta::milliseconds(1)).to_rfc3339()
        );
        let catalog = self.fetch(|| self.client.imerg_catalog(&temporal))?;
        self.original(
            &format!("cmr-{}.json", start.format("%Y%m%d")),
            &catalog,
            "nasa",
            Some(start.to_rfc3339()),
            Some(end.to_rfc3339()),
        )?;
        let granules = imerg_catalog(&catalog, start, end)?;
        let source_start = self.sources.len();
        let mut grid = None;
        let mut values = Vec::new();
        let mut valid = Vec::new();
        let mut sources = Vec::new();
        let mut at = start;
        while at < end {
            let mut fields = Vec::with_capacity(2);
            for half in [at, at + TimeDelta::minutes(30)] {
                let granule = &granules[&half];
                let bytes = self
                    .fetch(|| self.client.imerg_granule(&granule.url, key))
                    .map_err(|e| format!("IMERG {}: {e}", granule.id))?;
                let path = self.original(
                    &granule.id,
                    &bytes,
                    "nasa",
                    Some(half.to_rfc3339()),
                    Some((half + TimeDelta::minutes(30)).to_rfc3339()),
                )?;
                drop(bytes);
                sources.push((granule.id.clone(), digest_file(&path)?.0));
                fields.push(
                    read_imerg_granule(&path, bbox)
                        .map_err(|e| format!("IMERG {}: {e}", granule.id))?,
                );
            }
            if grid.as_ref().is_some_and(|g| g != &fields[0].grid) {
                return Err("IMERG grid changed across hours".into());
            }
            for value in imerg_hour_depth(&fields[0], &fields[1])? {
                valid.push(value.is_some());
                values.push(value.unwrap_or(f64::NAN));
            }
            grid.get_or_insert_with(|| fields[0].grid.clone());
            at += TimeDelta::hours(1);
        }
        let series = GridSeries {
            timeline,
            grid: grid.ok_or("no IMERG fields")?,
            values,
            valid,
            provenance: Provenance {
                source_ids: sources.iter().map(|(id, _)| id.clone()).collect(),
                processing: serde_json::json!({
                    "product": "GPM_3IMERGHHE.07",
                    "operation_timezone": self.zone.name(),
                    "half_hour_rate_units": "mm/hr",
                    "hour_depth": "sum of both half-hour rates multiplied by 0.5 hours",
                    "missing": "missing if either half hour is missing at the cell",
                    "granule_sha256": sources,
                }),
            },
        };
        self.control.check().map_err(|e| e.to_string())?;
        let staged = tempfile::Builder::new()
            .prefix(".imerg-")
            .tempdir_in(&self.output)
            .map_err(|e| e.to_string())?;
        let source = staged.path().join("imerg.nc");
        write_grid_series(&source, &series).map_err(|e| e.to_string())?;
        fs::File::open(&source)
            .and_then(|file| file.sync_all())
            .map_err(|e| e.to_string())?;
        self.control.check().map_err(|e| e.to_string())?;
        let id = crate::store::register_imerg_day_with_sources(
            self.workspace,
            &source,
            self.sources[source_start..].to_vec(),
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
                let key = secret("INMET_API_KEY", "")?;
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
                let key = secret("EARTHDATA_TOKEN", "Bearer ")?;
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
    #[test]
    fn provider_values_are_registered_and_downloads_disappear_even_after_cancellation() {
        let dir = tempfile::tempdir().unwrap();
        let day = "2026-11-22".parse::<NaiveDate>().unwrap();
        let request = SourceAcquisitionRequest {
            workspace: dir.path().into(),
            time_zone: chrono_tz::UTC,
            source: AcquisitionSource::Bndmet {
                first_date: day,
                last_date: day,
                stations: vec!["A801".into()],
                wind: false,
            },
        };
        let control = OperationControl::default();
        let mut attempt = Attempt::new(&request, &control).unwrap();
        let raw = br#"[["2026-11-22T09:00:00Z",0],["2026-11-22T10:00:00Z",2]]"#;
        attempt
            .original(
                "A801-I175.json",
                raw,
                "inmet",
                Some(day.to_string()),
                Some(day.to_string()),
            )
            .unwrap();
        let sources = attempt.sources.clone();
        let rain = parse_bndmet(raw, "A801", BndmetProduct::Rain, day, day).unwrap();
        attempt.save_rain("A801", rain, &sources).unwrap();
        let at = day.and_hms_opt(9, 0, 0).unwrap();
        attempt
            .register_observations(
                "ons",
                "R:inflow",
                "flow",
                &[(at, Some(ObservationValue::FlowM3s(-3.5)))],
                &[DatasetSource {
                    provider: "ons".into(),
                    ..sources[0].clone()
                }],
            )
            .unwrap();
        attempt
            .register_observations(
                "ons",
                "R:outflow",
                "flow",
                &[(at, Some(ObservationValue::FlowM3s(0.)))],
                &[DatasetSource {
                    provider: "ons".into(),
                    ..sources[0].clone()
                }],
            )
            .unwrap();
        let speed = BTreeMap::from([
            (at.and_utc(), Some(0.)),
            ((at + TimeDelta::hours(1)).and_utc(), Some(2.)),
        ]);
        let direction = BTreeMap::from([(at.and_utc(), Some(360.))]);
        attempt
            .save_wind("A801", &speed, &direction, sources.clone())
            .unwrap();
        let wind = crate::store::read_station_wind(&attempt.report.registered[0]).unwrap();
        assert_eq!(wind.samples[0].wind.unwrap().speed_mps, 0.);
        assert_eq!(wind.samples[1].wind, None);
        let registered = attempt.report.registered[0].clone();
        let revision = attempt.report.revisions[0];
        control.cancel();
        assert!(
            attempt
                .save_wind("A801", &speed, &direction, sources)
                .is_err()
        );
        drop(attempt);
        assert!(registered.is_file());
        assert!(
            fs::read_dir(dir.path().join("downloads"))
                .unwrap()
                .next()
                .is_none()
        );
        let store = ObservationStore::open_revision(
            &super::super::observation_assets(dir.path()),
            revision,
        )
        .unwrap();
        assert!(
            store
                .series_choices()
                .unwrap()
                .iter()
                .any(|(_, s, v)| s == "inmet:A801" && v == "rain")
        );
        let latest =
            ObservationStore::open_read_only(&super::super::observation_assets(dir.path()))
                .unwrap();
        assert_eq!(latest.acquisition_provenance().unwrap().len(), 3);
        assert_eq!(
            latest
                .series_choices()
                .unwrap()
                .iter()
                .filter(|(_, s, _)| s.starts_with("ons:R:"))
                .count(),
            2
        );
    }
    #[test]
    fn acquisition_rejects_a_timezone_different_from_existing_station_labels() {
        let dir = tempfile::tempdir().unwrap();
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
}
