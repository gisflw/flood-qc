//! Typed temporal rows. Every revision selects the last row for each logical key.
//! Deletions are rows too; no historical scientific values are rewritten.
use super::*;
use turso::Value;

struct Table {
    name: &'static str,
    columns: &'static str,
}
const TABLES: &[Table] = &[
    Table {
        name: "station",
        columns: "station_id,provider_code,station_code,name,latitude,latitude_negative_zero,longitude,longitude_negative_zero",
    },
    Table {
        name: "observation_series",
        columns: "series_id,station_id,variable,state,unit,interval_seconds,created_at",
    },
    Table {
        name: "observation_replacement",
        columns: "replacement_id,station_id,variable,kind,start_at,end_at,action,value,value_negative_zero,reason",
    },
    Table {
        name: "station_offset",
        columns: "station_id,mini_id,offset_m,offset_negative_zero",
    },
    Table {
        name: "level_reference",
        columns: "station_id,kind,date,level_cm,level_negative_zero",
    },
    Table {
        name: "inventory_variable",
        columns: "station_id,variable",
    },
    Table {
        name: "precipitation_flag",
        columns: "series_id,observed_at,reason",
    },
    Table {
        name: "acquisition_coverage",
        columns: "station_id,variable_set,day",
    },
    Table {
        name: "partial_coverage",
        columns: "station_id,variable_set,day,through_utc",
    },
    Table {
        name: "acquisition_source",
        columns: "source_id,provider,station_id,request_start,request_end,reference_time,source_kind,source_path,sha256,byte_length",
    },
    Table {
        name: "acquisition_source_variable",
        columns: "source_id,variable",
    },
];

fn float_columns(name: &str, sign: &str, nullable: bool) -> String {
    format!(
        "{name} REAL {} CHECK({name} IS NULL OR (typeof({name})='real' AND abs({name})<=1.7976931348623157e308)), {sign} INTEGER NOT NULL CHECK({sign} IN (0,1) AND ({sign}=0 OR ({name} IS NOT NULL AND {name}=0)))",
        if nullable { "" } else { "NOT NULL" }
    )
}
pub(super) async fn create(conn: &turso::Connection) -> Result<(), ObservationError> {
    conn.execute_batch("CREATE TABLE registry_identity(id TEXT PRIMARY KEY,base_revision INTEGER NOT NULL CHECK(base_revision>0),head_revision INTEGER NOT NULL CHECK(head_revision>=base_revision)); CREATE TABLE observation_revision(id INTEGER PRIMARY KEY CHECK(id>0),time_zone TEXT NOT NULL,metadata_sha256 TEXT NOT NULL,sample_count INTEGER NOT NULL DEFAULT 0 CHECK(sample_count>=0),samples_sha256 TEXT NOT NULL DEFAULT ''); CREATE TABLE station_identity(station_id TEXT PRIMARY KEY,provider_code TEXT NOT NULL,station_code TEXT NOT NULL,UNIQUE(provider_code,station_code),UNIQUE(station_id,provider_code,station_code),UNIQUE(station_id,provider_code)); CREATE TABLE series_identity(series_id TEXT PRIMARY KEY,station_id TEXT NOT NULL REFERENCES station_identity(station_id),variable TEXT NOT NULL CHECK(variable IN ('rain','flow','level')),UNIQUE(series_id,variable),UNIQUE(series_id,station_id,variable)); CREATE TABLE variable_set(id INTEGER PRIMARY KEY CHECK(id BETWEEN 1 AND 7)); CREATE TABLE variable_set_member(set_id INTEGER NOT NULL REFERENCES variable_set(id),variable TEXT NOT NULL CHECK(variable IN ('rain','flow','level')),PRIMARY KEY(set_id,variable),CHECK((variable='rain' AND (set_id & 1)!=0) OR (variable='flow' AND (set_id & 2)!=0) OR (variable='level' AND (set_id & 4)!=0))); CREATE TABLE source_identity(source_id TEXT PRIMARY KEY);").await.map_err(io_error)?;
    for id in 1i64..=7 {
        conn.execute("INSERT INTO variable_set VALUES (?1)", [id])
            .await
            .map_err(io_error)?;
        for (bit, name) in [(1, "rain"), (2, "flow"), (4, "level")] {
            if id & bit != 0 {
                conn.execute("INSERT INTO variable_set_member VALUES (?1,?2)", (id, name))
                    .await
                    .map_err(io_error)?;
            }
        }
    }
    let station_fk = "station_id TEXT NOT NULL REFERENCES station_identity(station_id)";
    let variable = "variable TEXT NOT NULL CHECK(variable IN ('rain','flow','level'))";
    let schemas = [
        format!("{station_fk},provider_code TEXT NOT NULL,station_code TEXT NOT NULL,name TEXT NOT NULL,{}, {},CHECK((latitude IS NULL AND longitude IS NULL) OR (latitude BETWEEN -90 AND 90 AND longitude BETWEEN -180 AND 180 AND latitude IS NOT NULL AND longitude IS NOT NULL)),FOREIGN KEY(station_id,provider_code,station_code) REFERENCES station_identity(station_id,provider_code,station_code),UNIQUE(station_id,revision)",float_columns("latitude","latitude_negative_zero",true),float_columns("longitude","longitude_negative_zero",true)),
        format!("series_id TEXT NOT NULL REFERENCES series_identity(series_id),{station_fk},{variable},state TEXT NOT NULL CHECK(state IN ('raw','curated','approved')),unit TEXT NOT NULL,interval_seconds INTEGER,created_at TEXT NOT NULL,CHECK((variable='rain' AND unit='mm' AND interval_seconds=3600) OR (variable='flow' AND unit='m3/s' AND interval_seconds IS NULL) OR (variable='level' AND unit='cm' AND interval_seconds IS NULL)),FOREIGN KEY(series_id,station_id,variable) REFERENCES series_identity(series_id,station_id,variable),UNIQUE(series_id,revision)"),
        format!("replacement_id TEXT NOT NULL,{station_fk},variable TEXT NOT NULL CHECK(variable IN ('rain','flow')),kind TEXT NOT NULL CHECK(kind IN ('point','period')),start_at TEXT NOT NULL,end_at TEXT,action TEXT NOT NULL CHECK(action IN ('exclude','replace')),{},reason TEXT NOT NULL,CHECK((action='exclude' AND value IS NULL) OR (action='replace' AND value IS NOT NULL)),CHECK((kind='point' AND end_at IS NULL) OR (kind='period' AND (end_at IS NULL OR end_at>start_at))),UNIQUE(replacement_id,revision)",float_columns("value","value_negative_zero",true)),
        format!("{station_fk},mini_id INTEGER NOT NULL CHECK(mini_id>0),{},UNIQUE(station_id,revision)",float_columns("offset_m","offset_negative_zero",false)),
        format!("{station_fk},kind TEXT NOT NULL CHECK(kind IN ('attention','alert','flood','severe','historical')),date TEXT,{},CHECK((kind='historical' AND date IS NOT NULL) OR (kind!='historical' AND date IS NULL))",float_columns("level_cm","level_negative_zero",false)),
        format!("{station_fk},{variable},UNIQUE(station_id,variable,revision)"),
        "series_id TEXT NOT NULL REFERENCES series_identity(series_id),observed_at TEXT NOT NULL,reason TEXT NOT NULL CHECK(reason IN ('threshold','sequence')),variable TEXT NOT NULL DEFAULT 'rain' CHECK(variable='rain'),FOREIGN KEY(series_id,variable) REFERENCES series_identity(series_id,variable),UNIQUE(series_id,observed_at,reason,revision)".into(),
        format!("{station_fk},variable_set INTEGER NOT NULL REFERENCES variable_set(id),day TEXT NOT NULL,UNIQUE(station_id,variable_set,day,revision)"),
        format!("{station_fk},variable_set INTEGER NOT NULL REFERENCES variable_set(id),day TEXT NOT NULL,through_utc INTEGER NOT NULL,UNIQUE(station_id,variable_set,revision)"),
        format!("source_id TEXT NOT NULL REFERENCES source_identity(source_id),provider TEXT NOT NULL,{station_fk},request_start TEXT,request_end TEXT,reference_time TEXT NOT NULL,source_kind TEXT NOT NULL,source_path TEXT NOT NULL,sha256 TEXT NOT NULL CHECK(length(sha256)=64),byte_length INTEGER NOT NULL CHECK(byte_length>=0),CHECK((request_start IS NULL AND request_end IS NULL) OR (request_start IS NOT NULL AND request_end IS NOT NULL AND request_start<=request_end)),UNIQUE(source_id,revision)"),
        format!("source_id TEXT NOT NULL REFERENCES source_identity(source_id),{variable},UNIQUE(source_id,variable,revision)"),
    ];
    for (table, fields) in TABLES.iter().zip(schemas) {
        conn.execute_batch(&format!("CREATE TABLE {}(row_key TEXT NOT NULL,revision INTEGER NOT NULL REFERENCES observation_revision(id),deleted INTEGER NOT NULL CHECK(deleted IN (0,1)),position INTEGER NOT NULL CHECK(position>=0),row_sha256 TEXT NOT NULL,{fields},PRIMARY KEY(row_key,revision)); CREATE INDEX {}_revision ON {}(revision,row_key);",table.name,table.name,table.name)).await.map_err(io_error)?;
    }
    conn.execute_batch("CREATE TABLE observation_sample(series_id TEXT NOT NULL,observed_at TEXT NOT NULL,revision INTEGER NOT NULL REFERENCES observation_revision(id),variable TEXT NOT NULL,value REAL CHECK(value IS NULL OR (typeof(value)='real' AND abs(value)<=1.7976931348623157e308)),value_negative_zero INTEGER NOT NULL CHECK(value_negative_zero IN (0,1) AND (value_negative_zero=0 OR (value IS NOT NULL AND value=0))),level_cm INTEGER CHECK(level_cm IS NULL OR (typeof(level_cm)='integer' AND level_cm BETWEEN -2147483648 AND 2147483647)),value_present INTEGER NOT NULL CHECK(value_present IN (0,1)),row_sha256 TEXT NOT NULL,PRIMARY KEY(series_id,observed_at,revision),FOREIGN KEY(series_id,variable) REFERENCES series_identity(series_id,variable),CHECK((value_present=0 AND value IS NULL AND level_cm IS NULL AND value_negative_zero=0) OR (value_present=1 AND ((variable IN ('rain','flow') AND value IS NOT NULL AND level_cm IS NULL) OR (variable='level' AND value IS NULL AND value_negative_zero=0 AND level_cm IS NOT NULL))))); CREATE INDEX observation_sample_revision ON observation_sample(revision,series_id,observed_at);").await.map_err(io_error)?;
    Ok(())
}

fn text(value: impl ToString) -> Value {
    Value::Text(value.to_string())
}
fn optional(value: Option<impl ToString>) -> Value {
    value.map(text).unwrap_or(Value::Null)
}
fn number(value: Option<f64>) -> [Value; 2] {
    [
        value.map(Value::Real).unwrap_or(Value::Null),
        Value::Integer(i64::from(
            value.is_some_and(|v| v == 0.0 && v.is_sign_negative()),
        )),
    ]
}
fn string(row: &[Value], i: usize) -> Result<String, ObservationError> {
    match &row[i] {
        Value::Text(v) => Ok(v.clone()),
        _ => Err(error("invalid relational text")),
    }
}
fn integer(row: &[Value], i: usize) -> Result<i64, ObservationError> {
    match row[i] {
        Value::Integer(v) => Ok(v),
        _ => Err(error("invalid relational integer")),
    }
}
fn opt_string(row: &[Value], i: usize) -> Result<Option<String>, ObservationError> {
    if row[i] == Value::Null {
        Ok(None)
    } else {
        string(row, i).map(Some)
    }
}
fn opt_float(row: &[Value], i: usize) -> Result<Option<f64>, ObservationError> {
    let sign = integer(row, i + 1)?;
    if row[i] == Value::Null {
        return if sign == 0 {
            Ok(None)
        } else {
            Err(error("invalid missing float sign"))
        };
    }
    let value = match row[i] {
        Value::Real(v) => v,
        Value::Integer(v) => v as f64,
        _ => return Err(error("invalid relational float")),
    };
    finite(value, "relational float")?;
    match sign {
        0 => Ok(Some(value)),
        1 if value == 0.0 => Ok(Some(-0.0)),
        _ => Err(error("invalid float sign")),
    }
}
fn float(row: &[Value], i: usize) -> Result<f64, ObservationError> {
    opt_float(row, i)?.ok_or_else(|| error("missing required float"))
}
fn timestamp(value: &str) -> Result<NaiveDateTime, ObservationError> {
    value.parse().map_err(io_error)
}
fn variable_set(key: &str) -> i64 {
    key.split(',')
        .map(|v| match v {
            "rain" => 1,
            "flow" => 2,
            "level" => 4,
            _ => 0,
        })
        .sum()
}
fn variables(id: i64) -> Vec<String> {
    [(2, "flow"), (4, "level"), (1, "rain")]
        .into_iter()
        .filter(|(bit, _)| id & bit != 0)
        .map(|(_, v)| v.to_owned())
        .collect()
}

// Length-prefixed, typed bytes provide stable integrity independently of any
// document serializer. Binary64 signs are included explicitly.
fn hash(values: &[Value]) -> String {
    let mut h = Sha256::new();
    for v in values {
        match v {
            Value::Null => h.update([0]),
            Value::Integer(v) => {
                h.update([1]);
                h.update(v.to_be_bytes());
            }
            Value::Real(v) => {
                h.update([2]);
                h.update(v.to_bits().to_be_bytes());
            }
            Value::Text(v) => {
                h.update([3]);
                h.update((v.len() as u64).to_be_bytes());
                h.update(v.as_bytes());
            }
            Value::Blob(v) => {
                h.update([4]);
                h.update((v.len() as u64).to_be_bytes());
                h.update(v);
            }
        }
    }
    format!("{:x}", h.finalize())
}
#[derive(Clone)]
struct Record {
    key: String,
    values: Vec<Value>,
}
fn record(key: &[Value], values: Vec<Value>) -> Record {
    Record {
        key: hash(key),
        values,
    }
}
fn encode(meta: &Metadata) -> Vec<Vec<Record>> {
    let mut result = vec![Vec::new(); TABLES.len()];
    for s in &meta.stations {
        let mut v = vec![
            text(&s.station_id),
            text(&s.provider_code),
            text(&s.station_code),
            text(&s.name),
        ];
        v.extend(number(s.latitude));
        v.extend(number(s.longitude));
        result[0].push(record(&v[..1], v.clone()));
    }
    for s in &meta.series {
        let v = vec![
            text(&s.series_id),
            text(&s.station_id),
            text(&s.variable),
            text(&s.state),
            text(&s.unit),
            s.interval_seconds
                .map(Value::Integer)
                .unwrap_or(Value::Null),
            text(s.created_at.format("%Y-%m-%dT%H:%M:%S")),
        ];
        result[1].push(record(&v[..1], v.clone()));
    }
    for r in &meta.replacements {
        let mut v = vec![
            text(&r.replacement_id),
            text(&r.station_id),
            text(&r.variable),
            text(if r.kind == ReplacementKind::Point {
                "point"
            } else {
                "period"
            }),
            text(r.start_at.format("%Y-%m-%dT%H:%M:%S")),
            optional(r.end_at.map(|v| v.format("%Y-%m-%dT%H:%M:%S").to_string())),
            text(if r.value.is_some() {
                "replace"
            } else {
                "exclude"
            }),
        ];
        v.extend(number(r.value));
        v.push(text(&r.reason));
        result[2].push(record(&v[..1], v.clone()));
    }
    for r in &meta.offsets {
        let mut v = vec![text(&r.station_id), Value::Integer(r.mini_id)];
        v.extend(number(Some(r.offset_m)));
        result[3].push(record(&v[..1], v.clone()));
    }
    for r in &meta.references {
        let mut v = vec![text(&r.station_id), text(&r.kind), optional(r.date)];
        v.extend(number(Some(r.level_cm)));
        let key = if r.kind == "historical" {
            &v[..]
        } else {
            &v[..3]
        };
        result[4].push(record(key, v.clone()));
    }
    for r in &meta.variables {
        let v = vec![text(&r.station_id), text(&r.variable)];
        result[5].push(record(&v, v.clone()));
    }
    for r in &meta.flags {
        let v = vec![
            text(&r.series_id),
            text(r.observed_at.format("%Y-%m-%dT%H:%M:%S")),
            text(&r.reason),
        ];
        result[6].push(record(&v, v.clone()));
    }
    for r in &meta.coverage {
        let v = vec![
            text(&r.station_id),
            Value::Integer(variable_set(&r.variables_key)),
            text(r.day),
        ];
        result[7].push(record(&v, v.clone()));
    }
    for ((station, vars), day) in &meta.partial_coverage.stations {
        let v = vec![
            text(station),
            Value::Integer(variable_set(&vars.join(","))),
            text(day.day),
            Value::Integer(day.through_utc),
        ];
        result[8].push(record(&v[..2], v.clone()));
    }
    for r in &meta.provenance {
        let body = vec![
            text(&r.provider),
            text(&r.station_id),
            optional(r.request_start),
            optional(r.request_end),
            text(&r.reference_time),
            text(&r.source_kind),
            text(r.source_path.to_string_lossy()),
            text(&r.sha256),
            Value::Integer(r.byte_length as i64),
        ];
        let mut identity = body.clone();
        identity.extend(r.variables.iter().map(text));
        let id = hash(&identity);
        let mut v = vec![text(&id)];
        v.extend(body);
        result[9].push(record(&v[..1], v.clone()));
        for variable in &r.variables {
            let v = vec![text(&id), text(variable)];
            result[10].push(record(&v, v.clone()));
        }
    }
    result
}
pub(super) fn metadata_hash(meta: &Metadata) -> String {
    let mut values = Vec::new();
    for (table, rows) in TABLES.iter().zip(encode(meta)) {
        values.push(text(table.name));
        for r in rows {
            values.push(text(r.key));
            values.extend(r.values);
        }
    }
    hash(&values)
}
pub(super) async fn write_metadata(
    conn: &turso::Connection,
    meta: &Metadata,
    old: Option<&Metadata>,
    revision: i64,
) -> Result<(), ObservationError> {
    for s in &meta.stations {
        conn.execute(
            "INSERT OR IGNORE INTO station_identity VALUES (?1,?2,?3)",
            (&*s.station_id, &*s.provider_code, &*s.station_code),
        )
        .await
        .map_err(io_error)?;
    }
    for s in &meta.series {
        conn.execute(
            "INSERT OR IGNORE INTO series_identity VALUES (?1,?2,?3)",
            (&*s.series_id, &*s.station_id, &*s.variable),
        )
        .await
        .map_err(io_error)?;
    }
    let previous = old
        .map(encode)
        .unwrap_or_else(|| vec![Vec::new(); TABLES.len()]);
    for ((table, new), old) in TABLES.iter().zip(encode(meta)).zip(previous) {
        let mut prior: BTreeMap<_, _> = old
            .into_iter()
            .enumerate()
            .map(|(i, r)| (r.key.clone(), (i, r)))
            .collect();
        let n = table.columns.split(',').count();
        let placeholders = (1..=n + 5)
            .map(|i| format!("?{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "INSERT INTO {}(row_key,revision,deleted,position,{},row_sha256) VALUES ({placeholders})",
            table.name, table.columns
        );
        let mut stmt = conn.prepare(&sql).await.map_err(io_error)?;
        for (position, r) in new.into_iter().enumerate() {
            let changed = prior
                .remove(&r.key)
                .is_none_or(|(i, p)| i != position || hash(&p.values) != hash(&r.values));
            if !changed {
                continue;
            }
            if table.name == "acquisition_source" {
                conn.execute(
                    "INSERT OR IGNORE INTO source_identity VALUES (?1)",
                    [string(&r.values, 0)?],
                )
                .await
                .map_err(io_error)?;
            }
            let mut values = vec![
                text(r.key),
                Value::Integer(revision),
                Value::Integer(0),
                Value::Integer(position as i64),
            ];
            let digest = row_hash(table.name, position as i64, &r.values);
            values.extend(r.values);
            values.push(text(digest));
            stmt.execute(values).await.map_err(io_error)?;
        }
        for (_, (position, r)) in prior {
            let mut values = vec![
                text(r.key),
                Value::Integer(revision),
                Value::Integer(1),
                Value::Integer(position as i64),
            ];
            let digest = row_hash(table.name, position as i64, &r.values);
            values.extend(r.values);
            values.push(text(digest));
            stmt.execute(values).await.map_err(io_error)?;
        }
    }
    Ok(())
}
fn row_hash(table: &str, position: i64, values: &[Value]) -> String {
    let mut v = vec![text(table), Value::Integer(position)];
    v.extend_from_slice(values);
    hash(&v)
}
pub(super) async fn read_metadata(
    conn: &turso::Connection,
    revision: i64,
) -> Result<Metadata, ObservationError> {
    let mut meta = Metadata::default();
    let mut sources = BTreeMap::new();
    for (index, table) in TABLES.iter().enumerate() {
        let sql = format!(
            "SELECT position,{},row_sha256 FROM {} AS r WHERE revision<=?1 AND deleted=0 AND NOT EXISTS(SELECT 1 FROM {} AS later WHERE later.row_key=r.row_key AND later.revision<=?1 AND later.revision>r.revision) ORDER BY position,row_key",
            table.columns, table.name, table.name
        );
        let mut rows = conn.query(&sql, [revision]).await.map_err(io_error)?;
        let n = table.columns.split(',').count();
        while let Some(row) = rows.next().await.map_err(io_error)? {
            let position = match row.get_value(0).map_err(io_error)? {
                Value::Integer(v) => v,
                _ => return Err(error("invalid row position")),
            };
            let mut v = (1..=n)
                .map(|i| row.get_value(i).map_err(io_error))
                .collect::<Result<Vec<_>, _>>()?;
            // Restore signed zeros before hashing; SQL REAL affinity canonicalizes them.
            let float_indices: &[usize] = match index {
                0 => &[4, 6],
                2 => &[7],
                3 => &[2],
                4 => &[3],
                _ => &[],
            };
            for &i in float_indices {
                if let Some(x) = opt_float(&v, i)? {
                    v[i] = Value::Real(x);
                }
            }
            if row.get_value(n + 1).map_err(io_error)? != text(row_hash(table.name, position, &v)) {
                return Err(error(format!("{} checksum mismatch", table.name)));
            }
            match index {
                0 => meta.stations.push(Station {
                    station_id: string(&v, 0)?,
                    provider_code: string(&v, 1)?,
                    station_code: string(&v, 2)?,
                    name: string(&v, 3)?,
                    latitude: opt_float(&v, 4)?,
                    longitude: opt_float(&v, 6)?,
                }),
                1 => meta.series.push(ObservationSeries {
                    series_id: string(&v, 0)?,
                    station_id: string(&v, 1)?,
                    variable: string(&v, 2)?,
                    state: string(&v, 3)?,
                    unit: string(&v, 4)?,
                    interval_seconds: if v[5] == Value::Null {
                        None
                    } else {
                        Some(integer(&v, 5)?)
                    },
                    created_at: timestamp(&string(&v, 6)?)?,
                }),
                2 => meta.replacements.push(ObservationReplacement {
                    replacement_id: string(&v, 0)?,
                    station_id: string(&v, 1)?,
                    variable: string(&v, 2)?,
                    kind: if string(&v, 3)? == "point" {
                        ReplacementKind::Point
                    } else {
                        ReplacementKind::Period
                    },
                    start_at: timestamp(&string(&v, 4)?)?,
                    end_at: opt_string(&v, 5)?.map(|s| timestamp(&s)).transpose()?,
                    value: opt_float(&v, 7)?,
                    reason: string(&v, 9)?,
                }),
                3 => meta.offsets.push(StationOffset {
                    station_id: string(&v, 0)?,
                    mini_id: integer(&v, 1)?,
                    offset_m: float(&v, 2)?,
                }),
                4 => meta.references.push(LevelReference {
                    station_id: string(&v, 0)?,
                    kind: string(&v, 1)?,
                    date: opt_string(&v, 2)?
                        .map(|s| s.parse().map_err(io_error))
                        .transpose()?,
                    level_cm: float(&v, 3)?,
                }),
                5 => meta.variables.push(InventoryVariable {
                    station_id: string(&v, 0)?,
                    variable: string(&v, 1)?,
                }),
                6 => meta.flags.push(Flag {
                    series_id: string(&v, 0)?,
                    observed_at: timestamp(&string(&v, 1)?)?,
                    reason: string(&v, 2)?,
                }),
                7 => meta.coverage.push(Coverage {
                    station_id: string(&v, 0)?,
                    variables_key: variables(integer(&v, 1)?).join(","),
                    day: string(&v, 2)?.parse().map_err(io_error)?,
                }),
                8 => {
                    meta.partial_coverage
                        .record(
                            &string(&v, 0)?,
                            &variables(integer(&v, 1)?),
                            string(&v, 2)?.parse().map_err(io_error)?,
                            integer(&v, 3)?,
                        )
                        .map_err(io_error)?;
                }
                9 => {
                    sources.insert(string(&v, 0)?, meta.provenance.len());
                    meta.provenance.push(ObservationProvenance {
                        provider: string(&v, 1)?,
                        station_id: string(&v, 2)?,
                        variables: Vec::new(),
                        request_start: opt_string(&v, 3)?
                            .map(|s| s.parse().map_err(io_error))
                            .transpose()?,
                        request_end: opt_string(&v, 4)?
                            .map(|s| s.parse().map_err(io_error))
                            .transpose()?,
                        reference_time: string(&v, 5)?,
                        source_kind: string(&v, 6)?,
                        source_path: string(&v, 7)?.into(),
                        sha256: string(&v, 8)?,
                        byte_length: u64::try_from(integer(&v, 9)?).map_err(io_error)?,
                    });
                }
                10 => {
                    let i = sources
                        .get(&string(&v, 0)?)
                        .ok_or_else(|| error("unknown provenance source"))?;
                    meta.provenance[*i].variables.push(string(&v, 1)?);
                }
                _ => unreachable!(),
            }
        }
    }
    Ok(meta)
}
pub(super) fn samples_equal(a: &ObservationSample, b: &ObservationSample) -> bool {
    sample_hash(a) == sample_hash(b)
}
pub(super) fn sample_hash(s: &ObservationSample) -> String {
    let mut v = vec![text(&s.series_id), text(s.observed_at)];
    match s.value {
        None => v.push(Value::Null),
        Some(ObservationValue::RainMm(x)) => {
            v.push(text("rain"));
            v.push(Value::Real(x));
        }
        Some(ObservationValue::FlowM3s(x)) => {
            v.push(text("flow"));
            v.push(Value::Real(x));
        }
        Some(ObservationValue::LevelCm(x)) => {
            v.push(text("level"));
            v.push(Value::Integer(i64::from(x)));
        }
    }
    hash(&v)
}
pub(super) async fn write_sample(
    conn: &turso::Connection,
    s: &ObservationSample,
    revision: i64,
    variable: &str,
) -> Result<(), ObservationError> {
    let (value, level) = match s.value {
        Some(ObservationValue::RainMm(v) | ObservationValue::FlowM3s(v)) => (Some(v), None),
        Some(ObservationValue::LevelCm(v)) => (None, Some(i64::from(v))),
        None => (None, None),
    };
    let [real, sign] = number(value);
    conn.execute(
        "INSERT INTO observation_sample VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        vec![
            text(&s.series_id),
            text(s.observed_at.format("%Y-%m-%dT%H:%M:%S")),
            Value::Integer(revision),
            text(variable),
            real,
            sign,
            level.map(Value::Integer).unwrap_or(Value::Null),
            Value::Integer(i64::from(s.value.is_some())),
            text(sample_hash(s)),
        ],
    )
    .await
    .map_err(io_error)?;
    Ok(())
}
pub(super) fn read_sample(
    row: &turso::Row,
    series: &str,
) -> Result<ObservationSample, ObservationError> {
    let v = (0..7)
        .map(|i| row.get_value(i).map_err(io_error))
        .collect::<Result<Vec<_>, _>>()?;
    let variable = string(&v, 1)?;
    let sample = ObservationSample {
        series_id: series.into(),
        observed_at: timestamp(&string(&v, 0)?)?,
        value: if integer(&v, 5)? == 0 {
            None
        } else {
            Some(match variable.as_str() {
                "rain" => ObservationValue::RainMm(float(&v, 2)?),
                "flow" => ObservationValue::FlowM3s(float(&v, 2)?),
                "level" => {
                    ObservationValue::LevelCm(i32::try_from(integer(&v, 4)?).map_err(io_error)?)
                }
                _ => return Err(error("invalid sample variable")),
            })
        },
    };
    if text(sample_hash(&sample)) != v[6] {
        return Err(error("sample checksum mismatch"));
    }
    validate_sample(&sample, &variable)?;
    Ok(sample)
}
