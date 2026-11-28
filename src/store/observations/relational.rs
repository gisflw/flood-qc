//! Domain tables and scientific revisions. Values are ordinary SQL numbers;
//! file checksums belong only to acquired source evidence.
use super::*;
use turso::{Row, Value};

pub(super) async fn create(conn: &turso::Connection) -> Result<(), ObservationError> {
    conn.execute_batch(include_str!("../sql/observations.sql"))
        .await
        .map_err(io_error)
}

fn text(value: impl ToString) -> Value {
    Value::Text(value.to_string())
}
fn optional(value: Option<impl ToString>) -> Value {
    value.map(text).unwrap_or(Value::Null)
}
fn number(value: Option<f64>) -> Value {
    value.map(Value::Real).unwrap_or(Value::Null)
}
fn string(row: &Row, index: usize) -> Result<String, ObservationError> {
    match row.get_value(index).map_err(io_error)? {
        Value::Text(value) => Ok(value),
        _ => Err(error("invalid relational text")),
    }
}
fn integer(row: &Row, index: usize) -> Result<i64, ObservationError> {
    match row.get_value(index).map_err(io_error)? {
        Value::Integer(value) => Ok(value),
        _ => Err(error("invalid relational integer")),
    }
}
fn opt_string(row: &Row, index: usize) -> Result<Option<String>, ObservationError> {
    if row.get_value(index).map_err(io_error)? == Value::Null {
        Ok(None)
    } else {
        string(row, index).map(Some)
    }
}
fn opt_float(row: &Row, index: usize) -> Result<Option<f64>, ObservationError> {
    let value = match row.get_value(index).map_err(io_error)? {
        Value::Null => return Ok(None),
        Value::Real(value) => value,
        Value::Integer(value) => value as f64,
        _ => return Err(error("invalid relational number")),
    };
    finite(value, "relational number")?;
    Ok(Some(value))
}
fn float(row: &Row, index: usize) -> Result<f64, ObservationError> {
    opt_float(row, index)?.ok_or_else(|| error("missing required number"))
}
fn timestamp(value: &str) -> Result<NaiveDateTime, ObservationError> {
    value.parse().map_err(io_error)
}
fn requested(variables: &[String]) -> [Value; 3] {
    ["rain", "flow", "level"]
        .map(|name| Value::Integer(i64::from(variables.iter().any(|value| value == name))))
}
fn variables(row: &Row, start: usize) -> Result<Vec<String>, ObservationError> {
    let mut result = Vec::new();
    for (offset, name) in ["rain", "flow", "level"].into_iter().enumerate() {
        if integer(row, start + offset)? == 1 {
            result.push(name.to_owned());
        }
    }
    result.sort();
    Ok(result)
}

pub(super) async fn write_metadata(
    conn: &turso::Connection,
    meta: &Metadata,
    old: Option<&Metadata>,
    revision: i64,
) -> Result<(), ObservationError> {
    let empty = Metadata::default();
    let old = old.unwrap_or(&empty);
    for station in &meta.stations {
        let previous = old
            .stations
            .iter()
            .find(|s| s.station_id == station.station_id);
        if previous.is_none() {
            conn.execute(
                "INSERT INTO station VALUES (?1,?2,?3,?4)",
                (
                    &*station.station_id,
                    &*station.provider_code,
                    &*station.station_code,
                    revision,
                ),
            )
            .await
            .map_err(io_error)?;
        }
        if previous != Some(station) {
            conn.execute(
                "INSERT INTO station_metadata VALUES (?1,?2,?3,?4,?5)",
                vec![
                    text(&station.station_id),
                    Value::Integer(revision),
                    text(&station.name),
                    number(station.latitude),
                    number(station.longitude),
                ],
            )
            .await
            .map_err(io_error)?;
        }
    }
    for series in &meta.series {
        if !old.series.contains(series) {
            conn.execute(
                "INSERT INTO observation_series VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                vec![
                    text(&series.series_id),
                    text(&series.station_id),
                    Value::Integer(revision),
                    text(&series.variable),
                    text(&series.state),
                    text(&series.unit),
                    series
                        .interval_seconds
                        .map(Value::Integer)
                        .unwrap_or(Value::Null),
                    text(series.created_at.format("%Y-%m-%dT%H:%M:%S")),
                ],
            )
            .await
            .map_err(io_error)?;
        }
    }
    for (position, replacement) in meta.replacements.iter().enumerate() {
        if old.replacements.get(position) != Some(replacement) {
            write_replacement(conn, replacement, position, revision, false).await?;
        }
    }
    for (position, replacement) in old.replacements.iter().enumerate() {
        if !meta
            .replacements
            .iter()
            .any(|r| r.replacement_id == replacement.replacement_id)
        {
            write_replacement(conn, replacement, position, revision, true).await?;
        }
    }
    for offset in &meta.offsets {
        if !old.offsets.contains(offset) {
            conn.execute(
                "INSERT INTO station_offset VALUES (?1,?2,?3,?4)",
                (
                    &*offset.station_id,
                    revision,
                    offset.mini_id,
                    offset.offset_m,
                ),
            )
            .await
            .map_err(io_error)?;
        }
    }
    for (reference, deleted) in meta
        .references
        .iter()
        .filter(|r| !old.references.contains(r))
        .map(|r| (r, false))
        .chain(
            old.references
                .iter()
                .filter(|r| !meta.references.contains(r))
                .map(|r| (r, true)),
        )
    {
        conn.execute(
            "INSERT INTO level_reference VALUES (?1,?2,?3,?4,?5,?6)",
            (
                &*reference.station_id,
                &*reference.kind,
                reference.date.map(|d| d.to_string()).unwrap_or_default(),
                reference.level_cm,
                revision,
                i64::from(deleted),
            ),
        )
        .await
        .map_err(io_error)?;
    }
    let old_variables: HashSet<_> = old.variables.iter().collect();
    let new_variables: HashSet<_> = meta.variables.iter().collect();
    for (variable, deleted) in meta
        .variables
        .iter()
        .filter(|v| !old_variables.contains(*v))
        .map(|v| (v, false))
        .chain(
            old.variables
                .iter()
                .filter(|v| !new_variables.contains(*v))
                .map(|v| (v, true)),
        )
    {
        conn.execute(
            "INSERT INTO station_observed_variable VALUES (?1,?2,?3,?4)",
            (
                &*variable.station_id,
                &*variable.variable,
                revision,
                i64::from(deleted),
            ),
        )
        .await
        .map_err(io_error)?;
    }
    let old_flags: HashSet<_> = old.flags.iter().collect();
    let new_flags: HashSet<_> = meta.flags.iter().collect();
    for (flag, deleted) in meta
        .flags
        .iter()
        .filter(|f| !old_flags.contains(*f))
        .map(|f| (f, false))
        .chain(
            old.flags
                .iter()
                .filter(|f| !new_flags.contains(*f))
                .map(|f| (f, true)),
        )
    {
        conn.execute(
            "INSERT INTO precipitation_flag VALUES (?1,?2,?3,?4,?5)",
            (
                &*flag.series_id,
                flag.observed_at.format("%Y-%m-%dT%H:%M:%S").to_string(),
                &*flag.reason,
                revision,
                i64::from(deleted),
            ),
        )
        .await
        .map_err(io_error)?;
    }
    let old_coverage: HashSet<_> = old.coverage.iter().collect();
    for coverage in &meta.coverage {
        if !old_coverage.contains(coverage) {
            let mut values = vec![text(&coverage.station_id)];
            values.extend(requested(
                &coverage
                    .variables_key
                    .split(',')
                    .map(str::to_owned)
                    .collect::<Vec<_>>(),
            ));
            values.extend([text(coverage.day), Value::Integer(revision)]);
            conn.execute(
                "INSERT INTO acquisition_coverage VALUES (?1,?2,?3,?4,?5,?6)",
                values,
            )
            .await
            .map_err(io_error)?;
        }
    }
    for ((station, variables), coverage) in &meta.partial_coverage.stations {
        if old
            .partial_coverage
            .stations
            .get(&(station.clone(), variables.clone()))
            != Some(coverage)
        {
            let mut values = vec![text(station)];
            values.extend(requested(variables));
            values.extend([
                text(coverage.day),
                Value::Integer(coverage.through_utc),
                Value::Integer(revision),
            ]);
            conn.execute(
                "INSERT INTO partial_coverage VALUES (?1,?2,?3,?4,?5,?6,?7)",
                values,
            )
            .await
            .map_err(io_error)?;
        }
    }
    for (index, source) in meta
        .provenance
        .iter()
        .enumerate()
        .skip(old.provenance.len())
    {
        let mut values = vec![
            Value::Integer(index as i64 + 1),
            Value::Integer(revision),
            text(&source.provider),
            text(&source.station_id),
        ];
        values.extend(requested(&source.variables));
        values.extend([
            optional(source.request_start),
            optional(source.request_end),
            text(&source.reference_time),
            text(&source.source_kind),
            text(source.source_path.to_string_lossy()),
            text(&source.sha256),
            Value::Integer(i64::try_from(source.byte_length).map_err(io_error)?),
        ]);
        conn.execute("INSERT INTO acquisition_source VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)", values)
            .await.map_err(io_error)?;
    }
    Ok(())
}

async fn write_replacement(
    conn: &turso::Connection,
    replacement: &ObservationReplacement,
    position: usize,
    revision: i64,
    deleted: bool,
) -> Result<(), ObservationError> {
    conn.execute(
        "INSERT INTO observation_replacement VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
        vec![
            text(&replacement.replacement_id),
            Value::Integer(revision),
            Value::Integer(i64::from(deleted)),
            Value::Integer(position as i64),
            text(&replacement.station_id),
            text(&replacement.variable),
            text(if replacement.kind == ReplacementKind::Point {
                "point"
            } else {
                "period"
            }),
            text(replacement.start_at.format("%Y-%m-%dT%H:%M:%S")),
            optional(
                replacement
                    .end_at
                    .map(|v| v.format("%Y-%m-%dT%H:%M:%S").to_string()),
            ),
            text(if replacement.value.is_some() {
                "replace"
            } else {
                "exclude"
            }),
            number(replacement.value),
            text(&replacement.reason),
        ],
    )
    .await
    .map_err(io_error)?;
    Ok(())
}

pub(super) async fn read_metadata(
    conn: &turso::Connection,
    revision: i64,
) -> Result<Metadata, ObservationError> {
    let mut meta = Metadata::default();
    let mut rows = conn
        .query(
            "SELECT s.station_id,s.provider_code,s.station_code,m.name,m.latitude,m.longitude
         FROM station s JOIN station_metadata m ON s.station_id=m.station_id
         WHERE s.revision<=?1 AND m.revision=(SELECT MAX(revision) FROM station_metadata
             WHERE station_id=s.station_id AND revision<=?1) ORDER BY s.station_id",
            [revision],
        )
        .await
        .map_err(io_error)?;
    while let Some(row) = rows.next().await.map_err(io_error)? {
        let station = Station {
            station_id: string(&row, 0)?,
            provider_code: string(&row, 1)?,
            station_code: string(&row, 2)?,
            name: string(&row, 3)?,
            latitude: opt_float(&row, 4)?,
            longitude: opt_float(&row, 5)?,
        };
        validate_station(&station)?;
        meta.stations.push(station);
    }
    let mut rows = conn
        .query(
            "SELECT series_id,station_id,variable,state,unit,interval_seconds,created_at
         FROM observation_series WHERE revision<=?1 ORDER BY series_id",
            [revision],
        )
        .await
        .map_err(io_error)?;
    while let Some(row) = rows.next().await.map_err(io_error)? {
        let series = ObservationSeries {
            series_id: string(&row, 0)?,
            station_id: string(&row, 1)?,
            variable: string(&row, 2)?,
            state: string(&row, 3)?,
            unit: string(&row, 4)?,
            interval_seconds: if row.get_value(5).map_err(io_error)? == Value::Null {
                None
            } else {
                Some(integer(&row, 5)?)
            },
            created_at: timestamp(&string(&row, 6)?)?,
        };
        validate_series(&series)?;
        meta.series.push(series);
    }
    let mut rows = conn.query(
        "SELECT replacement_id,station_id,variable,kind,start_at,end_at,value,reason
         FROM observation_replacement r WHERE deleted=0 AND revision=(
             SELECT MAX(revision) FROM observation_replacement WHERE replacement_id=r.replacement_id AND revision<=?1)
         ORDER BY position,replacement_id", [revision],
    ).await.map_err(io_error)?;
    while let Some(row) = rows.next().await.map_err(io_error)? {
        let replacement = ObservationReplacement {
            replacement_id: string(&row, 0)?,
            station_id: string(&row, 1)?,
            variable: string(&row, 2)?,
            kind: match string(&row, 3)?.as_str() {
                "point" => ReplacementKind::Point,
                "period" => ReplacementKind::Period,
                _ => return Err(error("invalid replacement kind")),
            },
            start_at: timestamp(&string(&row, 4)?)?,
            end_at: opt_string(&row, 5)?.map(|s| timestamp(&s)).transpose()?,
            value: opt_float(&row, 6)?,
            reason: string(&row, 7)?,
        };
        validate_replacement(&replacement)?;
        meta.replacements.push(replacement);
    }
    let mut rows = conn.query(
        "SELECT station_id,mini_id,offset_m FROM station_offset s WHERE revision=(
             SELECT MAX(revision) FROM station_offset WHERE station_id=s.station_id AND revision<=?1)
         ORDER BY station_id", [revision],
    ).await.map_err(io_error)?;
    while let Some(row) = rows.next().await.map_err(io_error)? {
        let offset = StationOffset {
            station_id: string(&row, 0)?,
            mini_id: integer(&row, 1)?,
            offset_m: float(&row, 2)?,
        };
        validate_offset(&offset)?;
        meta.offsets.push(offset);
    }
    let mut rows = conn.query(
        "SELECT station_id,kind,date,level_cm FROM level_reference r WHERE deleted=0 AND revision=(
             SELECT MAX(revision) FROM level_reference WHERE station_id=r.station_id AND kind=r.kind
                 AND date=r.date AND level_cm=r.level_cm AND revision<=?1)
         ORDER BY station_id,kind,date,level_cm", [revision],
    ).await.map_err(io_error)?;
    while let Some(row) = rows.next().await.map_err(io_error)? {
        let date = string(&row, 2)?;
        meta.references.push(LevelReference {
            station_id: string(&row, 0)?,
            kind: string(&row, 1)?,
            date: if date.is_empty() {
                None
            } else {
                Some(date.parse().map_err(io_error)?)
            },
            level_cm: float(&row, 3)?,
        });
    }
    validate_level_references(&meta.references)?;
    let mut rows = conn.query(
        "SELECT station_id,variable FROM station_observed_variable v WHERE deleted=0 AND revision=(
             SELECT MAX(revision) FROM station_observed_variable WHERE station_id=v.station_id
                 AND variable=v.variable AND revision<=?1) ORDER BY station_id,variable", [revision],
    ).await.map_err(io_error)?;
    while let Some(row) = rows.next().await.map_err(io_error)? {
        meta.variables.push(InventoryVariable {
            station_id: string(&row, 0)?,
            variable: string(&row, 1)?,
        });
    }
    let mut rows = conn.query(
        "SELECT series_id,observed_at,reason FROM precipitation_flag f WHERE deleted=0 AND revision=(
             SELECT MAX(revision) FROM precipitation_flag WHERE series_id=f.series_id AND observed_at=f.observed_at
                 AND reason=f.reason AND revision<=?1) ORDER BY series_id,observed_at,reason", [revision],
    ).await.map_err(io_error)?;
    while let Some(row) = rows.next().await.map_err(io_error)? {
        meta.flags.push(Flag {
            series_id: string(&row, 0)?,
            observed_at: timestamp(&string(&row, 1)?)?,
            reason: string(&row, 2)?,
        });
    }
    let mut rows = conn.query(
        "SELECT DISTINCT station_id,rain,flow,level,day FROM acquisition_coverage WHERE revision<=?1
         ORDER BY station_id,rain,flow,level,day", [revision],
    ).await.map_err(io_error)?;
    while let Some(row) = rows.next().await.map_err(io_error)? {
        meta.coverage.push(Coverage {
            station_id: string(&row, 0)?,
            variables_key: variables(&row, 1)?.join(","),
            day: string(&row, 4)?.parse().map_err(io_error)?,
        });
    }
    let mut rows = conn.query(
        "SELECT station_id,rain,flow,level,day,through_utc FROM partial_coverage p WHERE revision=(
             SELECT MAX(revision) FROM partial_coverage WHERE station_id=p.station_id
                 AND rain=p.rain AND flow=p.flow AND level=p.level AND revision<=?1)
         ORDER BY station_id,rain,flow,level", [revision],
    ).await.map_err(io_error)?;
    while let Some(row) = rows.next().await.map_err(io_error)? {
        meta.partial_coverage
            .record(
                &string(&row, 0)?,
                &variables(&row, 1)?,
                string(&row, 4)?.parse().map_err(io_error)?,
                integer(&row, 5)?,
            )
            .map_err(io_error)?;
    }
    let mut rows = conn.query(
        "SELECT provider,station_id,rain,flow,level,request_start,request_end,reference_time,source_kind,source_path,sha256,byte_length
         FROM acquisition_source WHERE revision<=?1 ORDER BY source_id", [revision],
    ).await.map_err(io_error)?;
    while let Some(row) = rows.next().await.map_err(io_error)? {
        meta.provenance.push(ObservationProvenance {
            provider: string(&row, 0)?,
            station_id: string(&row, 1)?,
            variables: variables(&row, 2)?,
            request_start: opt_string(&row, 5)?
                .map(|s| s.parse().map_err(io_error))
                .transpose()?,
            request_end: opt_string(&row, 6)?
                .map(|s| s.parse().map_err(io_error))
                .transpose()?,
            reference_time: string(&row, 7)?,
            source_kind: string(&row, 8)?,
            source_path: string(&row, 9)?.into(),
            sha256: string(&row, 10)?,
            byte_length: u64::try_from(integer(&row, 11)?).map_err(io_error)?,
        });
    }
    meta.normalize();
    Ok(meta)
}

pub(super) async fn write_sample(
    conn: &turso::Connection,
    sample: &ObservationSample,
    revision: i64,
) -> Result<(), ObservationError> {
    let value = match sample.value {
        Some(ObservationValue::RainMm(value) | ObservationValue::FlowM3s(value)) => {
            Value::Real(value)
        }
        Some(ObservationValue::LevelCm(value)) => Value::Integer(i64::from(value)),
        None => Value::Null,
    };
    conn.execute(
        "INSERT INTO observation_sample VALUES (?1,?2,?3,?4)",
        vec![
            text(&sample.series_id),
            text(sample.observed_at.format("%Y-%m-%dT%H:%M:%S")),
            Value::Integer(revision),
            value,
        ],
    )
    .await
    .map_err(io_error)?;
    Ok(())
}

pub(super) fn read_sample(row: &Row, series: &str) -> Result<ObservationSample, ObservationError> {
    let variable = string(row, 1)?;
    let value = opt_float(row, 2)?
        .map(|value| match variable.as_str() {
            "rain" => Ok(ObservationValue::RainMm(value)),
            "flow" => Ok(ObservationValue::FlowM3s(value)),
            "level"
                if value.fract() == 0.0
                    && value >= f64::from(i32::MIN)
                    && value <= f64::from(i32::MAX) =>
            {
                Ok(ObservationValue::LevelCm(value as i32))
            }
            _ => Err(error("invalid canonical observation value")),
        })
        .transpose()?;
    let sample = ObservationSample {
        series_id: series.to_owned(),
        observed_at: timestamp(&string(row, 0)?)?,
        value,
    };
    validate_sample(&sample, &variable)?;
    Ok(sample)
}
