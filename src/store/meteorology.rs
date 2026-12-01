//! Canonical station intake for meteorological variables without prescribing
//! their interpolation or model forcing. Provider downloads are not retained.
use super::netcdf::{
    DataType, Dataset, Group, add, array, attributes, dimension, i64_bytes, ints, scalar_attr,
    write,
};
use super::{DatasetMetadata, DatasetSource, WindObservations, WindSample, WindVector};
use chrono::{NaiveDateTime, Timelike};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum StationSampling {
    Instantaneous,
    IntervalEnding { seconds: u32 },
}

/// Explicit scientific declaration for additional scalar variables. Values may
/// be signed (including temperature); a range is enforced only when declared.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScalarVariable {
    pub name: String,
    pub units: String,
    pub sampling: StationSampling,
    pub valid_range: Option<[f64; 2]>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScalarStationSample {
    pub at: NaiveDateTime,
    pub value: Option<f64>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScalarStationDataset {
    pub station_id: String,
    pub series_id: String,
    pub time_zone: String,
    pub variable: ScalarVariable,
    pub samples: Vec<ScalarStationSample>,
}

fn axis(station: &str, series: &str, zone: &str, times: &[NaiveDateTime]) -> Result<(), String> {
    if station.trim().is_empty()
        || series.trim().is_empty()
        || times.is_empty()
        || times.windows(2).any(|w| w[0] >= w[1])
        || times.iter().any(|at| at.nanosecond() != 0)
    {
        return Err(
            "station dataset requires distinct ordered sample labels and identities".into(),
        );
    }
    let zone: chrono_tz::Tz = zone
        .parse()
        .map_err(|e: chrono_tz::ParseError| e.to_string())?;
    use chrono::TimeZone;
    if times
        .iter()
        .any(|at| zone.from_local_datetime(at).single().is_none())
    {
        return Err("station dataset has an ambiguous or nonexistent local label".into());
    }
    Ok(())
}
impl ScalarVariable {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.name.is_empty()
            || !self
                .name
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c == b'_')
            || self.units.trim().is_empty()
            || matches!(
                self.sampling,
                StationSampling::IntervalEnding { seconds: 0 }
            )
            || self
                .valid_range
                .is_some_and(|[a, b]| !a.is_finite() || !b.is_finite() || a > b)
        {
            return Err("invalid meteorological variable declaration".into());
        }
        Ok(())
    }
}
pub(super) fn write_declaration(root: &mut Group, variable: &ScalarVariable) {
    root.attributes["variable"] = variable.name.clone().into();
    root.attributes["units"] = variable.units.clone().into();
    root.attributes["interval_seconds"] = match variable.sampling {
        StationSampling::Instantaneous => 0,
        StationSampling::IntervalEnding { seconds } => seconds,
    }
    .into();
    if let Some([a, b]) = variable.valid_range {
        root.attributes["valid_min"] = a.into();
        root.attributes["valid_max"] = b.into();
    }
}
pub(super) fn read_declaration(ds: &Dataset) -> Result<ScalarVariable, String> {
    let exact_i64 = |name| -> Result<i64, String> {
        let attr = ds.attr(name).map_err(|error| error.to_string())?;
        scalar_attr::<i64>(&attr).map_err(|error| error.to_string())
    };
    let seconds = exact_i64("interval_seconds")?;
    let optional_float = |name| -> Result<Option<f64>, String> {
        ds.optional_attr(name)
            .and_then(|attr| attr.as_ref().map(scalar_attr::<f64>).transpose())
            .map_err(|error| error.to_string())
    };
    let valid_range = match (optional_float("valid_min")?, optional_float("valid_max")?) {
        (None, None) => None,
        (Some(a), Some(b)) => Some([a, b]),
        _ => return Err("incomplete meteorological range".into()),
    };
    let variable = ScalarVariable {
        name: attr(ds, "variable")?,
        units: attr(ds, "units")?,
        valid_range,
        sampling: if seconds == 0 {
            StationSampling::Instantaneous
        } else {
            StationSampling::IntervalEnding {
                seconds: u32::try_from(seconds).map_err(|e| e.to_string())?,
            }
        },
    };
    variable.validate()?;
    Ok(variable)
}
impl ScalarStationDataset {
    pub fn validate(&self) -> Result<(), String> {
        axis(
            &self.station_id,
            &self.series_id,
            &self.time_zone,
            &self.samples.iter().map(|s| s.at).collect::<Vec<_>>(),
        )?;
        let v = &self.variable;
        if v.name.is_empty()
            || !v.name.bytes().all(|c| c.is_ascii_lowercase() || c == b'_')
            || v.units.trim().is_empty()
            || matches!(v.sampling, StationSampling::IntervalEnding { seconds: 0 })
            || v.valid_range
                .is_some_and(|[a, b]| !a.is_finite() || !b.is_finite() || a > b)
            || self
                .samples
                .iter()
                .filter_map(|s| s.value)
                .any(|x| !x.is_finite() || v.valid_range.is_some_and(|[a, b]| x < a || x > b))
        {
            return Err("invalid scalar station declaration or value".into());
        }
        Ok(())
    }
}
fn root(
    station: &str,
    series: &str,
    zone: &str,
    kind: &str,
    times: &[NaiveDateTime],
) -> Result<Group, String> {
    axis(station, series, zone, times)?;
    let mut root = Group::new();
    root.attributes = attributes(vec![
        ("artifact_kind", kind.into()),
        ("station_id", station.into()),
        ("series_id", series.into()),
        ("operation_timezone", zone.into()),
    ]);
    root.dimensions
        .push(dimension("sample", times.len(), false));
    add(
        &mut root,
        "time",
        DataType::I64,
        &["sample"],
        i64_bytes(times.iter().map(|at| at.and_utc().timestamp())),
        attributes(vec![(
            "units",
            "seconds since 1970-01-01 00:00:00 local".into(),
        )]),
    )
    .map_err(|e| e.to_string())?;
    Ok(root)
}
fn values(
    root: &mut Group,
    name: &str,
    units: &str,
    values: impl Iterator<Item = Option<f64>>,
) -> Result<(), String> {
    let values = values.collect::<Vec<_>>();
    add(
        root,
        name,
        DataType::F64,
        &["sample"],
        values
            .iter()
            .flat_map(|v| v.unwrap_or(0.).to_le_bytes())
            .collect(),
        attributes(vec![("units", units.into())]),
    )
    .map_err(|e| e.to_string())?;
    add(
        root,
        &format!("{name}_valid"),
        DataType::U8,
        &["sample"],
        values.iter().map(|v| u8::from(v.is_some())).collect(),
        attributes(vec![]),
    )
    .map_err(|e| e.to_string())
}
pub fn write_scalar_station(path: &Path, data: &ScalarStationDataset) -> Result<(), String> {
    data.validate()?;
    let mut root = root(
        &data.station_id,
        &data.series_id,
        &data.time_zone,
        "meteorological_scalar",
        &data.samples.iter().map(|s| s.at).collect::<Vec<_>>(),
    )?;
    write_declaration(&mut root, &data.variable);
    if let StationSampling::IntervalEnding { seconds } = data.variable.sampling {
        root.dimensions.push(dimension("bound", 2, false));
        let bounds = data
            .samples
            .iter()
            .map(|s| {
                s.at.checked_sub_signed(chrono::Duration::seconds(i64::from(seconds)))
                    .map(|start| [start.and_utc().timestamp(), s.at.and_utc().timestamp()])
                    .ok_or("station interval exceeds supported calendar")
            })
            .collect::<Result<Vec<_>, _>>()?;
        add(
            &mut root,
            "time_bounds",
            DataType::I64,
            &["sample", "bound"],
            i64_bytes(bounds.into_iter().flatten()),
            attributes(vec![(
                "units",
                "seconds since 1970-01-01 00:00:00 local".into(),
            )]),
        )
        .map_err(|e| e.to_string())?;
    }
    values(
        &mut root,
        "value",
        &data.variable.units,
        data.samples.iter().map(|s| s.value),
    )?;
    write(root, path).map_err(|e| e.to_string())
}
pub fn write_station_wind(
    path: &Path,
    station: &str,
    wind: &WindObservations,
) -> Result<(), String> {
    wind.validate().map_err(|e| e.to_string())?;
    let series = wind
        .samples
        .first()
        .ok_or("empty wind dataset")?
        .series_id
        .as_str();
    if wind.samples.iter().any(|s| s.series_id != series) {
        return Err("one station series per wind dataset".into());
    }
    let mut root = root(
        station,
        series,
        &wind.time_zone,
        "meteorological_wind",
        &wind.samples.iter().map(|s| s.at).collect::<Vec<_>>(),
    )?;
    root.attributes["sampling"] = "instantaneous".into();
    root.attributes["direction_convention"] =
        "meteorological_from_degrees_clockwise_from_north".into();
    values(
        &mut root,
        "speed",
        "m/s",
        wind.samples.iter().map(|s| s.wind.map(|v| v.speed_mps)),
    )?;
    values(
        &mut root,
        "direction",
        "degree",
        wind.samples
            .iter()
            .map(|s| s.wind.map(|v| v.direction_degrees)),
    )?;
    write(root, path).map_err(|e| e.to_string())
}
fn open(path: &Path, kind: &str) -> Result<(Dataset, Vec<NaiveDateTime>), String> {
    let ds = Dataset::open(path).map_err(|e| e.to_string())?;
    if ds.attributes["artifact_kind"] != kind
        || ds.array("time").map_err(|e| e.to_string())?.attributes["units"]
            != "seconds since 1970-01-01 00:00:00 local"
    {
        return Err("invalid meteorological station schema".into());
    }
    let times = ints(array(&ds, "time", DataType::I64, &["sample"]).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|t| {
            chrono::DateTime::from_timestamp(t, 0)
                .map(|t| t.naive_utc())
                .ok_or("invalid station time".into())
        })
        .collect::<Result<Vec<_>, String>>()?;
    axis(
        &attr(&ds, "station_id")?,
        &attr(&ds, "series_id")?,
        &attr(&ds, "operation_timezone")?,
        &times,
    )?;
    Ok((ds, times))
}
fn attr(ds: &Dataset, key: &str) -> Result<String, String> {
    ds.attributes[key]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("missing station attribute {key}"))
}
fn read_values(
    ds: &Dataset,
    name: &str,
    units: &str,
    count: usize,
) -> Result<Vec<Option<f64>>, String> {
    if ds.array(name).map_err(|e| e.to_string())?.attributes["units"] != units {
        return Err("station units disagree".into());
    }
    let bytes = array(ds, name, DataType::F64, &["sample"]).map_err(|e| e.to_string())?;
    let mask = array(ds, &format!("{name}_valid"), DataType::U8, &["sample"])
        .map_err(|e| e.to_string())?;
    if bytes.len() != count * 8 || mask.len() != count {
        return Err("invalid station sample shape".into());
    }
    bytes
        .as_chunks::<8>()
        .0
        .iter()
        .zip(mask)
        .map(|(b, ok)| {
            let v = f64::from_le_bytes(*b);
            if ok > 1 || !v.is_finite() || (ok == 0 && v != 0.) {
                return Err("invalid station mask or value".into());
            }
            Ok((ok == 1).then_some(v))
        })
        .collect()
}
pub fn read_scalar_station(path: &Path) -> Result<ScalarStationDataset, String> {
    let (ds, times) = open(path, "meteorological_scalar")?;
    let variable = read_declaration(&ds)?;
    let data = ScalarStationDataset {
        station_id: attr(&ds, "station_id")?,
        series_id: attr(&ds, "series_id")?,
        time_zone: attr(&ds, "operation_timezone")?,
        samples: times
            .iter()
            .copied()
            .zip(read_values(&ds, "value", &variable.units, times.len())?)
            .map(|(at, value)| ScalarStationSample { at, value })
            .collect(),
        variable,
    };
    data.validate()?;
    if let StationSampling::IntervalEnding { seconds } = data.variable.sampling {
        let actual = ints(
            array(&ds, "time_bounds", DataType::I64, &["sample", "bound"])
                .map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        let expected = data
            .samples
            .iter()
            .flat_map(|s| {
                [
                    s.at.and_utc().timestamp() - i64::from(seconds),
                    s.at.and_utc().timestamp(),
                ]
            })
            .collect::<Vec<_>>();
        if actual != expected {
            return Err("station sample interval bounds disagree".into());
        }
    } else if ds.contains("time_bounds") {
        return Err("instantaneous station samples have interval bounds".into());
    }
    Ok(data)
}
pub fn read_station_wind(path: &Path) -> Result<WindObservations, String> {
    let (ds, times) = open(path, "meteorological_wind")?;
    if ds.attributes["sampling"] != "instantaneous"
        || ds.attributes["direction_convention"]
            != "meteorological_from_degrees_clockwise_from_north"
    {
        return Err("invalid wind convention".into());
    }
    let speed = read_values(&ds, "speed", "m/s", times.len())?;
    let direction = read_values(&ds, "direction", "degree", times.len())?;
    let series = attr(&ds, "series_id")?;
    let mut samples = Vec::new();
    for ((at, speed), direction) in times.into_iter().zip(speed).zip(direction) {
        if speed.is_some() != direction.is_some() {
            return Err("wind component missingness disagrees".into());
        }
        samples.push(WindSample {
            series_id: series.clone(),
            at,
            wind: speed
                .zip(direction)
                .map(|(speed_mps, direction_degrees)| WindVector {
                    speed_mps,
                    direction_degrees,
                }),
        });
    }
    let wind = WindObservations {
        time_zone: attr(&ds, "operation_timezone")?,
        samples,
    };
    wind.validate().map_err(|e| e.to_string())?;
    Ok(wind)
}

fn metadata(
    variable: &str,
    units: &str,
    zone: &str,
    times: &[NaiveDateTime],
    sources: Vec<DatasetSource>,
) -> DatasetMetadata {
    DatasetMetadata {
        kind: "meteorological_station".into(),
        provider: Some(
            sources
                .iter()
                .map(|s| s.provider.as_str())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>()
                .join(","),
        ),
        variable: Some(variable.into()),
        units: Some(units.into()),
        operation_timezone: Some(zone.into()),
        first_at: times.first().map(ToString::to_string),
        last_at: times.last().map(ToString::to_string),
        sources,
    }
}
fn install(
    workspace: &Path,
    path: &Path,
    label: &str,
    metadata: DatasetMetadata,
) -> Result<PathBuf, String> {
    if metadata.sources.is_empty() {
        return Err("canonical meteorological intake requires source provenance".into());
    }
    let label = label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .take(64)
        .collect::<String>();
    let object = super::file_catalog::register_revision(
        workspace, path, "observed", &label, "nc", metadata,
    )?;
    Ok(workspace.join(&object.file.path))
}
pub fn register_scalar_station(
    workspace: &Path,
    data: &ScalarStationDataset,
    sources: Vec<DatasetSource>,
) -> Result<PathBuf, String> {
    data.validate()?;
    std::fs::create_dir_all(workspace.join("work")).map_err(|e| e.to_string())?;
    let temp = tempfile::tempdir_in(workspace.join("work")).map_err(|e| e.to_string())?;
    let path = temp.path().join("scalar.nc");
    write_scalar_station(&path, data)?;
    if read_scalar_station(&path)? != *data {
        return Err("scalar station readback disagrees".into());
    }
    install(
        workspace,
        &path,
        &format!("{}-{}", data.variable.name, data.station_id),
        metadata(
            &data.variable.name,
            &data.variable.units,
            &data.time_zone,
            &data.samples.iter().map(|s| s.at).collect::<Vec<_>>(),
            sources,
        ),
    )
}
pub fn register_station_wind(
    workspace: &Path,
    station: &str,
    wind: &WindObservations,
    sources: Vec<DatasetSource>,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(workspace.join("work")).map_err(|e| e.to_string())?;
    let temp = tempfile::tempdir_in(workspace.join("work")).map_err(|e| e.to_string())?;
    let path = temp.path().join("wind.nc");
    write_station_wind(&path, station, wind)?;
    if read_station_wind(&path)? != *wind {
        return Err("wind readback disagrees".into());
    }
    install(
        workspace,
        &path,
        &format!("wind-{station}"),
        metadata(
            "wind",
            "m/s;degree",
            &wind.time_zone,
            &wind.samples.iter().map(|s| s.at).collect::<Vec<_>>(),
            sources,
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_temperature_and_paired_wind_survive_registration_and_source_removal() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("assets")).unwrap();
        super::super::ObservationStore::create(&dir.path().join("assets/registry.sqlite"), "UTC")
            .unwrap();
        let at = "2026-01-01T00:00:00".parse::<NaiveDateTime>().unwrap();
        let source = DatasetSource {
            provider: "fixture".into(),
            source_id: "temperature.csv".into(),
            sha256: "a".repeat(64),
            byte_length: 10,
            request_start: None,
            request_end: None,
        };
        let data = ScalarStationDataset {
            station_id: "s".into(),
            series_id: "temperature.s".into(),
            time_zone: "UTC".into(),
            variable: ScalarVariable {
                name: "temperature".into(),
                units: "degree_Celsius".into(),
                sampling: StationSampling::Instantaneous,
                valid_range: None,
            },
            samples: vec![
                ScalarStationSample {
                    at,
                    value: Some(-8.125),
                },
                ScalarStationSample {
                    at: at + chrono::Duration::hours(1),
                    value: Some(0.),
                },
                ScalarStationSample {
                    at: at + chrono::Duration::hours(2),
                    value: None,
                },
            ],
        };
        let path = register_scalar_station(dir.path(), &data, vec![source.clone()]).unwrap();
        assert_eq!(path.file_name().unwrap(), "temperature-s.nc");
        let original_temperature = path.clone();
        assert_eq!(read_scalar_station(&path).unwrap(), data);
        let repeated = register_scalar_station(dir.path(), &data, vec![source.clone()]).unwrap();
        assert_eq!(repeated, path);
        let wind = WindObservations {
            time_zone: "UTC".into(),
            samples: vec![
                WindSample {
                    series_id: "wind.s".into(),
                    at,
                    wind: Some(WindVector {
                        speed_mps: 0.,
                        direction_degrees: 360.,
                    }),
                },
                WindSample {
                    series_id: "wind.s".into(),
                    at: at + chrono::Duration::hours(1),
                    wind: None,
                },
            ],
        };
        let path = register_station_wind(dir.path(), "s", &wind, vec![source.clone()]).unwrap();
        assert_eq!(read_station_wind(&path).unwrap(), wind);
        let objects = super::super::registered_dataset_objects(dir.path()).unwrap();
        assert_eq!(objects.len(), 2);
        let expected_sources = vec![source.clone()];
        assert!(
            objects
                .iter()
                .all(|o| o.collection == "observed" && o.metadata.sources == expected_sources)
        );
        assert!(
            std::fs::read_dir(dir.path().join("assets/objects/observed"))
                .unwrap()
                .all(|e| e.unwrap().path().is_file())
        );
        let mut revised_source = source.clone();
        revised_source.source_id = "corrected-temperature.csv".into();
        let revised = register_scalar_station(dir.path(), &data, vec![revised_source]).unwrap();
        assert_eq!(revised.file_name().unwrap(), "temperature-s-2.nc");
        assert_eq!(read_scalar_station(&original_temperature).unwrap(), data);
        assert_eq!(read_scalar_station(&revised).unwrap(), data);
        let mut bad = wind;
        bad.samples[0].wind.as_mut().unwrap().direction_degrees = 361.;
        let invalid = register_station_wind(dir.path(), "s", &bad, vec![source]).is_err();
        assert!(invalid);
    }
}
