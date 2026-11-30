//! Sparse immutable station datasets. Missing rows and recorded missing values
//! are distinct; files are bounded independently of the station's full history.
use std::path::Path;

use chrono::NaiveDateTime;
use terrio::{DataType, multidim::Group};

use super::netcdf::{add, array, attributes, dimension, i64_bytes, ints, write};
use super::{ObservationSample, ObservationValue, StoreError};

pub(crate) const STATION_BATCH_ROWS: usize = 65_536;

pub(crate) fn write_station_samples(
    path: &Path,
    series: &str,
    variable: &str,
    timezone: &str,
    samples: &[ObservationSample],
) -> Result<(), StoreError> {
    if samples.is_empty() || samples.len() > STATION_BATCH_ROWS {
        return Err(StoreError::InvalidValue(
            "invalid station batch size".into(),
        ));
    }
    let unit = match variable {
        "rain" => "mm",
        "flow" => "m3/s",
        "level" => "cm",
        _ => {
            return Err(StoreError::InvalidValue(
                "unknown observation variable".into(),
            ));
        }
    };
    let mut root = Group::new("/");
    root.attributes = attributes(vec![
        ("artifact_kind", "station_observations".into()),
        ("series_id", series.into()),
        ("variable", variable.into()),
        ("units", unit.into()),
        ("operation_timezone", timezone.into()),
    ]);
    root.dimensions
        .push(dimension("sample", samples.len(), false));
    add(
        &mut root,
        "time",
        DataType::I64,
        &["sample"],
        i64_bytes(samples.iter().map(|s| s.observed_at.and_utc().timestamp())),
        attributes(vec![(
            "units",
            "seconds since 1970-01-01 00:00:00 local".into(),
        )]),
    )?;
    let values = samples.iter().map(|sample| match sample.value {
        Some(ObservationValue::RainMm(v) | ObservationValue::FlowM3s(v)) => v,
        Some(ObservationValue::LevelCm(v)) => f64::from(v),
        None => 0.0,
    });
    let (datatype, bytes) = if variable == "level" {
        (
            DataType::I32,
            values.flat_map(|v| (v as i32).to_le_bytes()).collect(),
        )
    } else {
        (DataType::F64, values.flat_map(f64::to_le_bytes).collect())
    };
    add(
        &mut root,
        "value",
        datatype,
        &["sample"],
        bytes,
        attributes(vec![("units", unit.into())]),
    )?;
    add(
        &mut root,
        "valid",
        DataType::U8,
        &["sample"],
        samples
            .iter()
            .map(|s| u8::from(s.value.is_some()))
            .collect(),
        attributes(vec![]),
    )?;
    write(root, path)
}

pub(crate) fn read_station_samples(
    path: &Path,
    series: &str,
    variable: &str,
    timezone: &str,
) -> Result<Vec<ObservationSample>, StoreError> {
    let invalid = || StoreError::Schema("invalid canonical station dataset".into());
    let ds = terrio::multidim::open(path.to_str().ok_or_else(invalid)?)
        .map_err(|e| StoreError::Format(e.to_string()))?;
    let unit = match variable {
        "rain" => "mm",
        "flow" => "m3/s",
        "level" => "cm",
        _ => return Err(invalid()),
    };
    for (key, value) in [
        ("artifact_kind", "station_observations"),
        ("series_id", series),
        ("variable", variable),
        ("units", unit),
        ("operation_timezone", timezone),
    ] {
        if ds
            .root
            .attributes
            .get(key)
            .and_then(serde_json::Value::as_str)
            != Some(value)
        {
            return Err(invalid());
        }
    }
    let count = ds
        .root
        .dimensions
        .iter()
        .find(|d| d.name == "sample")
        .map(|d| d.size)
        .ok_or_else(invalid)?;
    if count == 0 || count > STATION_BATCH_ROWS {
        return Err(invalid());
    }
    for (name, expected_unit) in [
        ("time", "seconds since 1970-01-01 00:00:00 local"),
        ("value", unit),
    ] {
        if ds
            .array(name)
            .map_err(|e| StoreError::Format(e.to_string()))?
            .info
            .attributes
            .get("units")
            .and_then(serde_json::Value::as_str)
            != Some(expected_unit)
        {
            return Err(invalid());
        }
    }
    let times = ints(array(&ds, "time", DataType::I64, &["sample"])?)?;
    let valid = array(&ds, "valid", DataType::U8, &["sample"])?;
    let datatype = if variable == "level" {
        DataType::I32
    } else {
        DataType::F64
    };
    let bytes = array(&ds, "value", datatype, &["sample"])?;
    let values: Vec<f64> = if variable == "level" {
        if !bytes.len().is_multiple_of(4) {
            return Err(invalid());
        }
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f64::from(i32::from_le_bytes(*b)))
            .collect()
    } else {
        if !bytes.len().is_multiple_of(8) {
            return Err(invalid());
        }
        bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|b| f64::from_le_bytes(*b))
            .collect()
    };
    if times.is_empty()
        || times.len() > STATION_BATCH_ROWS
        || times.len() != count
        || times.len() != valid.len()
        || times.len() != values.len()
        || times.windows(2).any(|v| v[0] >= v[1])
    {
        return Err(invalid());
    }
    times
        .into_iter()
        .zip(values)
        .zip(valid)
        .map(|((at, value), valid)| {
            if valid > 1 || !value.is_finite() || (valid == 0 && value != 0.0) {
                return Err(invalid());
            }
            let observed_at: NaiveDateTime = chrono::DateTime::from_timestamp(at, 0)
                .ok_or_else(invalid)?
                .naive_utc();
            let value = (valid == 1).then_some(match variable {
                "rain" => ObservationValue::RainMm(value),
                "flow" => ObservationValue::FlowM3s(value),
                _ => ObservationValue::LevelCm(value as i32),
            });
            Ok(ObservationSample {
                series_id: series.into(),
                observed_at,
                value,
            })
        })
        .collect()
}
