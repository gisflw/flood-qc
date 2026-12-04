use crate::store::{BasinForcing, BasinGeometry};
use chrono::{NaiveDateTime, Timelike};
use std::{
    fs,
    io::{BufWriter, Write},
    path::Path,
};

enum InputFailure {
    Invalid(String),
    Io(String),
}
impl From<&str> for InputFailure {
    fn from(message: &str) -> Self {
        Self::Invalid(message.into())
    }
}
impl From<String> for InputFailure {
    fn from(message: String) -> Self {
        Self::Invalid(message)
    }
}
impl InputFailure {
    fn classify(self, invalid: fn(String) -> super::ModelError) -> super::ModelError {
        match self {
            Self::Invalid(message) => invalid(message),
            Self::Io(message) => super::ModelError::Io(message),
        }
    }
}

fn read_basin_geometry_inner(path: &Path) -> Result<BasinGeometry, InputFailure> {
    let content = fs::read_to_string(path).map_err(|error| InputFailure::Io(error.to_string()))?;
    crate::store::parse_basin_geometry(&content).map_err(InputFailure::Invalid)
}

fn write_rainfall_inner(path: &Path, forcing: &BasinForcing) -> Result<(), InputFailure> {
    forcing.validate().map_err(|error| error.to_string())?;
    if forcing
        .values
        .iter()
        .zip(&forcing.valid)
        .any(|(value, valid)| !valid || *value < 0.0 || !(*value as f32).is_finite())
    {
        return Err("invalid engine rainfall".into());
    }
    forcing
        .values
        .len()
        .checked_mul(4)
        .ok_or("rainfall length overflow")?;
    let file = fs::File::create(path).map_err(|error| InputFailure::Io(error.to_string()))?;
    let mut writer = BufWriter::with_capacity(64 * 1024, file);
    for value in &forcing.values {
        writer
            .write_all(&(*value as f32).to_le_bytes())
            .map_err(|error| InputFailure::Io(error.to_string()))?;
    }
    writer
        .flush()
        .and_then(|()| writer.get_ref().sync_all())
        .map_err(|error| InputFailure::Io(error.to_string()))
}

pub(crate) fn read_basin_geometry(path: &Path) -> Result<BasinGeometry, super::ModelError> {
    read_basin_geometry_inner(path)
        .map_err(|error| error.classify(super::ModelError::InvalidGeometry))
}
pub(crate) fn write_rainfall(path: &Path, forcing: &BasinForcing) -> Result<(), super::ModelError> {
    write_rainfall_inner(path, forcing)
        .map_err(|error| error.classify(super::ModelError::InvalidForcing))
}
pub(crate) fn write_metadata(
    files: &super::EngineDefinition,
    input: &Path,
    first: NaiveDateTime,
    total: usize,
    basins: &BasinGeometry,
) -> Result<(), super::ModelError> {
    write_metadata_inner(files, input, first, total, basins)
        .map_err(|error| error.classify(super::ModelError::InvalidTiming))
}
#[cfg(test)]
mod tests {
    #[test]
    fn committed_controls_reject_retired_and_unknown_keys() {
        let text = include_str!("../../tests/fixtures/river-config.nml");
        let cfg = super::super::configuration::Configuration::parse(text).unwrap();
        assert_eq!(cfg.model.catchment_count, 1);
        assert!(
            super::super::configuration::Configuration::parse(
                &text.replace("&model", "&model\n reservoir_count=0")
            )
            .is_err()
        );
        assert!(
            super::super::configuration::Configuration::parse(
                &text.replace("hru_count=1", "hru_count=1,hru_count=2")
            )
            .is_err()
        );
        assert!(super::super::configuration::Configuration::parse(&cfg.serialize()).is_ok());
    }
}

/// Verify modern input shapes and positional identities without converting legacy files.
pub(super) fn validate_baseline(
    files: &super::EngineDefinition,
    input: &Path,
    geometry: &Path,
) -> Result<(), String> {
    let cfg = super::configuration::Configuration::read(&input.join(&files.controls))?;
    let (basins, topology) = crate::store::read_mini_topology(geometry)?;
    if basins.mini_ids.len() != cfg.model.catchment_count
        || basins
            .mini_ids
            .iter()
            .enumerate()
            .any(|(i, id)| *id != (i + 1) as i64)
    {
        return Err("config.nml catchment_count and ordered mini.gtp positions disagree".into());
    }
    let content = fs::read_to_string(geometry).map_err(|e| e.to_string())?;
    for (i, row) in content
        .lines()
        .skip(1)
        .filter(|s| !s.trim().is_empty())
        .enumerate()
    {
        let fields: Vec<_> = row.split_whitespace().collect();
        if fields.len() != 17 + cfg.model.hru_count {
            return Err(format!("mini.gtp row {} has wrong HRU count", i + 1));
        }
        let vals = fields
            .iter()
            .map(|s| s.parse::<f64>().map_err(|_| "invalid mini.gtp number"))
            .collect::<Result<Vec<_>, _>>()?;
        if vals.iter().any(|v| !v.is_finite())
            || vals[4] < 1.0
            || vals[4] > cfg.model.subbasin_count as f64
            || vals[4].fract() != 0.0
            || vals[14..17].iter().any(|v| *v <= 0.0)
            || vals[17..].iter().any(|v| *v < 0.0 || *v > 100.0)
            || (vals[17..].iter().sum::<f64>() - 100.0).abs() > 0.01
        {
            return Err(format!("invalid mini.gtp geometry/HRUs at {}", i + 1));
        }
    }
    let climate =
        fs::read_to_string(input.join(&files.climate_regions)).map_err(|e| e.to_string())?;
    let rows: Vec<_> = climate.lines().skip(1).collect();
    if rows.len() != cfg.model.catchment_count {
        return Err("climate.reg catchment count mismatch".into());
    }
    for (i, row) in rows.iter().enumerate() {
        let values: Vec<usize> = row
            .split_whitespace()
            .map(str::parse)
            .collect::<Result<_, _>>()
            .map_err(|_| "invalid climate.reg record")?;
        if values.len() != 2
            || values[0] != i + 1
            || values[1] == 0
            || values[1] > cfg.model.climate_region_count
        {
            return Err("climate.reg order or region mismatch".into());
        }
    }
    validate_binary(
        &input.join(&files.climatology),
        cfg.model
            .catchment_count
            .checked_mul(60)
            .ok_or("climatology count overflow")?,
        4,
    )?;
    if cfg.routing.routing_mode == 1 {
        let stage = fs::metadata(input.join(&files.flood_stage)).map_err(|e| e.to_string())?;
        if Some(stage.len())
            != cfg
                .model
                .catchment_count
                .checked_mul(4)
                .and_then(|n| u64::try_from(n).ok())
        {
            return Err("flood_stage.bin requires one int32 bottom elevation per catchment".into());
        }
        validate_binary(
            &input.join(&files.flood_area),
            cfg.model
                .catchment_count
                .checked_mul(100)
                .ok_or("flood area count overflow")?,
            8,
        )?;
    }
    // Soil and vegetation are fixed-field modern files with absolute parameters.
    super::calibration::validate_modern_parameters(input, files, &cfg)?;
    for name in files.selected_inputs(input)? {
        if !input.join(&name).is_file() {
            return Err(format!("missing modern engine input {}", name.display()));
        }
    }
    super::forcing::validate_boundary_geometry(files, input, &cfg, &topology)?;
    Ok(())
}
fn validate_binary(path: &Path, count: usize, width: usize) -> Result<(), String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if count.checked_mul(width) != Some(bytes.len()) {
        return Err(format!(
            "{}: incorrect modern binary length",
            path.display()
        ));
    }
    let finite = if width == 4 {
        bytes
            .chunks_exact(4)
            .all(|b| f32::from_le_bytes(b.try_into().unwrap()).is_finite())
    } else {
        bytes
            .chunks_exact(8)
            .all(|b| f64::from_le_bytes(b.try_into().unwrap()).is_finite())
    };
    if !finite {
        return Err(format!("{}: nonfinite model input", path.display()));
    }
    Ok(())
}
fn write_metadata_inner(
    files: &super::EngineDefinition,
    input: &Path,
    first: NaiveDateTime,
    total: usize,
    basins: &BasinGeometry,
) -> Result<(), InputFailure> {
    if !cfg!(target_endian = "little") || !cfg!(target_os = "linux") {
        return Err("engine binary protocol is qualified only on little-endian Linux".into());
    }
    if first.minute() != 0 || first.second() != 0 || first.nanosecond() != 0 || total == 0 {
        return Err("invalid engine timing".into());
    }
    let path = input.join(&files.controls);
    let mut cfg = super::configuration::Configuration::read(&path)?;
    let original_start = cfg.start()?;
    let original_end = cfg.end()?;
    let first_start = first
        .checked_sub_signed(chrono::Duration::hours(1))
        .ok_or("engine start overflow")?;
    let last_start = first_start
        .checked_add_signed(chrono::Duration::hours(
            i64::try_from(total - 1).map_err(|_| "engine count overflow")?,
        ))
        .ok_or("engine end overflow")?;
    if cfg.model.catchment_count != basins.mini_ids.len()
        || read_basin_geometry_inner(&input.join(&files.geometry))?.mini_ids != basins.mini_ids
    {
        return Err("engine geometry mismatch".into());
    }
    // Native meteorology is anchored by the reviewed namelist's original interval.
    for (enabled, name) in [
        (
            cfg.forcing.use_temperature_timeseries,
            "air_temperature.bin",
        ),
        (cfg.forcing.use_radiation_timeseries, "solar_radiation.bin"),
        (cfg.forcing.use_humidity_timeseries, "relative_humidity.bin"),
        (cfg.forcing.use_wind_timeseries, "wind_speed.bin"),
        (cfg.forcing.use_pressure_timeseries, "air_pressure.bin"),
    ] {
        if enabled == 0 {
            continue;
        }
        if first_start < original_start || last_start > original_end {
            return Err(
                format!("{name}: selected interval exceeds reviewed meteorology coverage").into(),
            );
        }
        let length = usize::try_from((original_end - original_start).num_hours() + 1)
            .map_err(|_| "meteorology interval overflow")?;
        validate_binary(
            &input.join(name),
            length
                .checked_mul(cfg.model.catchment_count)
                .ok_or("meteorology length overflow")?,
            4,
        )?;
        let offset = usize::try_from((first_start - original_start).num_hours())
            .map_err(|_| "meteorology offset overflow")?
            * cfg.model.catchment_count
            * 4;
        let bytes = fs::read(input.join(name)).map_err(|e| InputFailure::Io(e.to_string()))?;
        fs::write(
            input.join(name),
            &bytes[offset..offset + total * cfg.model.catchment_count * 4],
        )
        .map_err(|e| InputFailure::Io(e.to_string()))?;
    }
    if cfg.model.hotstart_read_mode != 0 {
        return Err("restart is disabled pending Ops continuous/split qualification; set hotstart_read_mode=0 for a reviewed cold start".into());
    }
    cfg.model.simulation_start = first_start.format("%Y-%m-%d %H:%M").to_string();
    cfg.model.simulation_end = last_start.format("%Y-%m-%d %H:%M").to_string();
    cfg.model.hotstart_write_mode = 0;
    cfg.output.write_discharge = 1;
    cfg.output.write_water_surface_elevation = 1;
    cfg.output.write_flooded_level = u32::from(cfg.routing.routing_mode == 1);
    fs::write(path, cfg.serialize()).map_err(|e| InputFailure::Io(e.to_string()))?;
    Ok(())
}
