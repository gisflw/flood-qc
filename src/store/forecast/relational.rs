use super::*;
use turso::{Row, Value};

fn string(row: &Row, index: usize) -> Result<String, String> {
    match row.get_value(index).map_err(|error| error.to_string())? {
        Value::Text(value) => Ok(value),
        _ => Err("invalid forecast catalog text".into()),
    }
}
fn unsigned(row: &Row, index: usize) -> Result<u64, String> {
    match row.get_value(index).map_err(|error| error.to_string())? {
        Value::Integer(value) => u64::try_from(value).map_err(|error| error.to_string()),
        _ => Err("invalid forecast catalog size".into()),
    }
}
fn number(row: &Row, index: usize) -> Result<f64, String> {
    let value = match row.get_value(index).map_err(|error| error.to_string())? {
        Value::Real(value) => value,
        Value::Integer(value) => value as f64,
        _ => return Err("invalid forecast catalog coordinate".into()),
    };
    if !value.is_finite() {
        return Err("nonfinite forecast catalog coordinate".into());
    }
    Ok(value)
}

pub(super) fn ids(database: &Path) -> Result<Vec<String>, StoreError> {
    if !database.is_file() {
        return Ok(Vec::new());
    }
    super::super::ObservationStore::with_catalog(database, false, |connection| {
        pollster::block_on(async {
            let mut rows = connection
                .query("SELECT asset_id FROM forecast_asset ORDER BY asset_id", ())
                .await
                .map_err(|error| error.to_string())?;
            let mut result = Vec::new();
            while let Some(row) = rows.next().await.map_err(|error| error.to_string())? {
                result.push(string(&row, 0)?);
            }
            Ok(result)
        })
    })
    .map_err(StoreError::Integrity)
}

pub(super) fn record(catalog: &ForecastCatalog, id: &str) -> Result<AssetRecord, StoreError> {
    let database = catalog.workspace.join(&catalog.database);
    super::super::ObservationStore::with_catalog(&database, false, |connection| pollster::block_on(async {
        let mut rows = connection.query("SELECT source_id,registered_at,provider,model,product,cycle_utc,file_name,native_sha256,native_byte_length,source_format,operation_timezone,valid_from,valid_to,crop_west,crop_south,crop_east,crop_north,grid_resolution FROM forecast_asset WHERE asset_id=?1", [id]).await.map_err(|error| error.to_string())?;
        let row = rows.next().await.map_err(|error| error.to_string())?.ok_or("forecast is not registered")?;
        let filename = string(&row, 6)?;
        if !super::valid_forecast_filename(&filename) { return Err("invalid forecast object filename".into()); }
        let native_artifact = catalog.root.join(filename);
        let native_sha256 = string(&row, 7)?;
        let native_byte_length = unsigned(&row, 8)?;
        let mut latitudes=Vec::new();let mut longitudes=Vec::new();
        for (axis,values) in [("latitude",&mut latitudes),("longitude",&mut longitudes)] {
            let mut coordinates=connection.query("SELECT position,value FROM forecast_coordinate WHERE asset_id=?1 AND axis=?2 ORDER BY position",[id,axis]).await.map_err(|e|e.to_string())?;
            while let Some(row)=coordinates.next().await.map_err(|e|e.to_string())? {
                if unsigned(&row,0)?!=values.len() as u64{return Err("noncontiguous forecast coordinates".into());}values.push(number(&row,1)?);
            }
            if values.is_empty(){return Err("missing forecast coordinates".into());}
        }
        let provider = string(&row, 2)?; let model = string(&row, 3)?; let product = string(&row, 4)?; let cycle_utc = string(&row, 5)?;
        let source_format = string(&row, 9)?; let operation_timezone = string(&row, 10)?;
        let cycle = DateTime::parse_from_rfc3339(&cycle_utc).map_err(|error| error.to_string())?.to_utc();
        let normalization = match source_format.as_str() {
            "netcdf" => ForecastNormalization::Canonical(CanonicalForecastMetadata { provider: provider.clone(), model: model.clone(), product: product.clone(), cycle_utc: cycle }),
            "grib2" => ForecastNormalization::Grib(GribNormalization {
                provider: match provider.as_str() { "ecmwf" => super::super::ForecastProvider::Ecmwf, "noaa" => super::super::ForecastProvider::Noaa, _ => return Err("unknown forecast provider".into()) },
                model: model.clone(), product: product.clone(), cycle_utc: cycle,
                operation_timezone: operation_timezone.parse::<chrono_tz::Tz>().map_err(|error| error.to_string())?,
                crop_bbox: [number(&row, 13)?, number(&row, 14)?, number(&row, 15)?, number(&row, 16)?],
            }),
            _ => return Err("unsupported forecast source format".into()),
        };
        Ok(AssetRecord {
            asset_id: id.into(), source_id: string(&row, 0)?, registered_at: string(&row, 1)?,
            logical_identity: ForecastIdentity{provider:provider.clone(),model:model.clone(),product:product.clone(),cycle_utc:cycle_utc.clone(),grid:ForecastGridIdentity{resolution_degrees:number(&row,17)?,latitudes,longitudes},operation_timezone:operation_timezone.clone()},
            provider, model, product, cycle_utc, native_artifact, native_sha256, native_byte_length,
            source_format, source_files: read_sources(connection,id).await?,
            normalization, operation_timezone, valid_from: string(&row, 11)?, valid_to: string(&row, 12)?,
        })
    })).map_err(StoreError::Integrity)
}

pub(super) fn insert(
    database: &Path,
    record: &AssetRecord,
    grid: &GridSeries,
) -> Result<(), StoreError> {
    let text = |value: &str| Value::Text(value.into());
    let crop = match &record.normalization {
        ForecastNormalization::Canonical(_) => grid.grid.requested_bbox,
        ForecastNormalization::Grib(value) => value.crop_bbox,
    };
    let native_filename = record
        .native_artifact
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| super::valid_forecast_filename(name))
        .ok_or_else(|| invalid("invalid forecast object filename"))?;
    let values = vec![
        text(&record.asset_id),
        text(&record.source_id),
        text(&record.registered_at),
        text(&record.provider),
        text(&record.model),
        text(&record.product),
        text(&record.cycle_utc),
        text(native_filename),
        text(&record.native_sha256),
        Value::Integer(
            i64::try_from(record.native_byte_length).map_err(|error| invalid(error.to_string()))?,
        ),
        text(&record.source_format),
        text(&record.operation_timezone),
        text(&record.valid_from),
        text(&record.valid_to),
        Value::Real(crop[0]),
        Value::Real(crop[1]),
        Value::Real(crop[2]),
        Value::Real(crop[3]),
        Value::Real(record.logical_identity.grid.resolution_degrees),
    ];
    super::super::ObservationStore::with_catalog(database,true,|connection|pollster::block_on(async {
        connection.execute("BEGIN IMMEDIATE",()).await.map_err(|e|e.to_string())?;
        let result=async {
            connection.execute("INSERT INTO forecast_asset VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)",values).await.map_err(|e|e.to_string())?;
            for (position,file) in record.source_files.iter().enumerate() {
                let position=i64::try_from(position).map_err(|e|e.to_string())?;
                let source=&file.source;
                let optional=|value:&Option<String>|value.as_ref().map_or(Value::Null,|v|text(v));
                connection.execute("INSERT INTO forecast_source_file VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",vec![text(&record.asset_id),Value::Integer(position),text(&source.provider),text(&source.source_id),text(&source.sha256),Value::Integer(i64::try_from(source.byte_length).map_err(|e|e.to_string())?),optional(&source.request_start),optional(&source.request_end),file.lead_hours.map_or(Value::Null,Value::Integer),text(match file.kind{super::super::ForecastFileKind::Data=>"data",super::super::ForecastFileKind::Metadata=>"metadata"}),file.request_bbox.map_or(Value::Null,|b|Value::Real(b[0])),file.request_bbox.map_or(Value::Null,|b|Value::Real(b[1])),file.request_bbox.map_or(Value::Null,|b|Value::Real(b[2])),file.request_bbox.map_or(Value::Null,|b|Value::Real(b[3]))]).await.map_err(|e|e.to_string())?;
                for (index,interval) in file.intervals.iter().enumerate() {
                    connection.execute("INSERT INTO forecast_source_interval VALUES (?1,?2,?3,?4,?5)",vec![text(&record.asset_id),Value::Integer(position),Value::Integer(i64::try_from(index).map_err(|e|e.to_string())?),text(&interval.start.to_rfc3339_opts(SecondsFormat::Secs,true)),text(&interval.end.to_rfc3339_opts(SecondsFormat::Secs,true))]).await.map_err(|e|e.to_string())?;
                }
            }
            for (axis,coordinates) in [("latitude",&record.logical_identity.grid.latitudes),("longitude",&record.logical_identity.grid.longitudes)] {
                for (index,value) in coordinates.iter().enumerate() {
                    connection.execute("INSERT INTO forecast_coordinate VALUES (?1,?2,?3,?4)",vec![text(&record.asset_id),text(axis),Value::Integer(i64::try_from(index).map_err(|e|e.to_string())?),Value::Real(*value)]).await.map_err(|e|e.to_string())?;
                }
            }
            connection.execute("COMMIT",()).await.map_err(|e|e.to_string())?;Ok(())
        }.await;
        if result.is_err(){let _=connection.execute("ROLLBACK",()).await;}result
    })).map_err(StoreError::Integrity)
}

fn optional_string(row: &Row, index: usize) -> Result<Option<String>, String> {
    match row.get_value(index).map_err(|e| e.to_string())? {
        Value::Null => Ok(None),
        Value::Text(v) => Ok(Some(v)),
        _ => Err("invalid forecast optional text".into()),
    }
}
async fn read_sources(
    connection: &turso::Connection,
    id: &str,
) -> Result<Vec<super::super::ForecastSourceFile>, String> {
    let mut rows=connection.query("SELECT position,provider,source_id,sha256,byte_length,request_start,request_end,lead_hours,source_kind,request_west,request_south,request_east,request_north FROM forecast_source_file WHERE asset_id=?1 ORDER BY position",[id]).await.map_err(|e|e.to_string())?;
    let mut files = Vec::new();
    while let Some(row) = rows.next().await.map_err(|e| e.to_string())? {
        let position = unsigned(&row, 0)?;
        if position != files.len() as u64 {
            return Err("noncontiguous forecast sources".into());
        }
        let lead_hours = match row.get_value(7).map_err(|e| e.to_string())? {
            Value::Null => None,
            Value::Integer(v) if v >= 0 => Some(v),
            _ => return Err("invalid native forecast lead".into()),
        };
        let mut bounds=connection.query("SELECT position,start_utc,end_utc FROM forecast_source_interval WHERE asset_id=?1 AND source_position=?2 ORDER BY position",vec![Value::Text(id.into()),Value::Integer(i64::try_from(position).map_err(|e|e.to_string())?)]).await.map_err(|e|e.to_string())?;
        let mut intervals = Vec::new();
        while let Some(bound) = bounds.next().await.map_err(|e| e.to_string())? {
            if unsigned(&bound, 0)? != intervals.len() as u64 {
                return Err("noncontiguous forecast source intervals".into());
            }
            intervals.push(super::super::ForecastSourceInterval {
                start: string(&bound, 1)?
                    .parse::<DateTime<Utc>>()
                    .map_err(|e| e.to_string())?,
                end: string(&bound, 2)?
                    .parse::<DateTime<Utc>>()
                    .map_err(|e| e.to_string())?,
            });
        }
        let kind = match string(&row, 8)?.as_str() {
            "data" => super::super::ForecastFileKind::Data,
            "metadata" => super::super::ForecastFileKind::Metadata,
            _ => return Err("invalid forecast source kind".into()),
        };
        let bbox = (9..13)
            .map(|i| match row.get_value(i).map_err(|e| e.to_string())? {
                Value::Null => Ok(None),
                Value::Real(v) if v.is_finite() => Ok(Some(v)),
                Value::Integer(v) => Ok(Some(v as f64)),
                _ => Err("invalid source request coordinate".into()),
            })
            .collect::<Result<Vec<_>, String>>()?;
        let request_bbox = if bbox.iter().all(Option::is_none) {
            None
        } else {
            Some([
                bbox[0].ok_or("incomplete source request bounds")?,
                bbox[1].ok_or("incomplete source request bounds")?,
                bbox[2].ok_or("incomplete source request bounds")?,
                bbox[3].ok_or("incomplete source request bounds")?,
            ])
        };
        files.push(super::super::ForecastSourceFile {
            kind,
            request_bbox,
            source: super::super::DatasetSource {
                provider: string(&row, 1)?,
                source_id: string(&row, 2)?,
                sha256: string(&row, 3)?,
                byte_length: unsigned(&row, 4)?,
                request_start: optional_string(&row, 5)?,
                request_end: optional_string(&row, 6)?,
            },
            lead_hours,
            intervals,
        });
    }
    if files.is_empty() {
        return Err("forecast has no source receipts".into());
    }
    Ok(files)
}
