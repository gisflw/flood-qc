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
        let mut rows = connection.query("SELECT source_id,registered_at,provider,model,product,cycle_utc,file_name,native_sha256,native_byte_length,source_format,source_sha256,source_byte_length,operation_timezone,valid_from,valid_to,crop_west,crop_south,crop_east,crop_north,grid_resolution FROM forecast_asset WHERE asset_id=?1", [id]).await.map_err(|error| error.to_string())?;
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
        let source_format = string(&row, 9)?; let operation_timezone = string(&row, 12)?;
        let cycle = DateTime::parse_from_rfc3339(&cycle_utc).map_err(|error| error.to_string())?.to_utc();
        let normalization = match source_format.as_str() {
            "netcdf" => ForecastNormalization::Canonical(CanonicalForecastMetadata { provider: provider.clone(), model: model.clone(), product: product.clone(), cycle_utc: cycle }),
            "grib2" => ForecastNormalization::Grib(GribNormalization {
                provider: match provider.as_str() { "ecmwf" => super::super::ForecastProvider::Ecmwf, "noaa" => super::super::ForecastProvider::Noaa, _ => return Err("unknown forecast provider".into()) },
                model: model.clone(), product: product.clone(), cycle_utc: cycle,
                operation_timezone: operation_timezone.parse::<chrono_tz::Tz>().map_err(|error| error.to_string())?,
                crop_bbox: [number(&row, 15)?, number(&row, 16)?, number(&row, 17)?, number(&row, 18)?],
            }),
            _ => return Err("unsupported forecast source format".into()),
        };
        Ok(AssetRecord {
            asset_id: id.into(), source_id: string(&row, 0)?, registered_at: string(&row, 1)?,
            logical_identity: ForecastIdentity{provider:provider.clone(),model:model.clone(),product:product.clone(),cycle_utc:cycle_utc.clone(),grid:ForecastGridIdentity{resolution_degrees:number(&row,19)?,latitudes,longitudes},operation_timezone:operation_timezone.clone()},
            provider, model, product, cycle_utc, native_artifact, native_sha256, native_byte_length,
            source_format, source_sha256: string(&row, 10)?, source_byte_length: unsigned(&row, 11)?,
            normalization, operation_timezone, valid_from: string(&row, 13)?, valid_to: string(&row, 14)?,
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
        text(&record.source_sha256),
        Value::Integer(
            i64::try_from(record.source_byte_length).map_err(|error| invalid(error.to_string()))?,
        ),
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
            connection.execute("INSERT INTO forecast_asset VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21)",values).await.map_err(|e|e.to_string())?;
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
