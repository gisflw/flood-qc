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

pub(super) fn validate_execution_capabilities(
    cfg: &super::configuration::Configuration,
) -> Result<(), String> {
    if cfg.routing.routing_mode == 0 {
        return Err("Muskingum-Cunge execution is unavailable: the committed engine does not compute hydraulic elevations required by the Ops simulation product; select a reviewed inertial model".into());
    }
    Ok(())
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
    validate_baseline_with_soil(files, input, geometry, None)
}

pub(super) fn validate_baseline_with_soil(
    files: &super::EngineDefinition,
    input: &Path,
    geometry: &Path,
    soil: Option<&Path>,
) -> Result<(), String> {
    let cfg = super::configuration::Configuration::read(&input.join(&files.controls))?;
    if cfg.model.hotstart_read_mode != 0 {
        return Err("restart is disabled pending Ops continuous/split qualification; provide reviewed config.nml with hotstart_read_mode=0".into());
    }
    validate_execution_capabilities(&cfg)?;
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
    if cfg.forcing.use_wind_timeseries == 0 {
        let bytes = fs::read(input.join(&files.climatology)).map_err(|e| e.to_string())?;
        let width = cfg
            .model
            .catchment_count
            .checked_mul(4)
            .ok_or("climatology length overflow")?;
        let wind = bytes
            .get(
                width.checked_mul(36).ok_or("climatology length overflow")?
                    ..width.checked_mul(48).ok_or("climatology length overflow")?,
            )
            .ok_or("climatology wind length mismatch")?;
        if wind
            .as_chunks::<4>()
            .0
            .iter()
            .any(|b| f32::from_le_bytes(*b) < 0.0)
        {
            return Err("monthly wind speed must be nonnegative; missing wind cannot use a negative sentinel".into());
        }
    }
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
    super::calibration::validate_modern_parameters(input, files, &cfg, geometry, soil)?;
    for name in files.selected_inputs(input)? {
        if !input.join(&name).is_file() {
            return Err(format!("missing modern engine input {}", name.display()));
        }
    }
    super::forcing::validate_boundary_geometry(files, input, &cfg, &topology, geometry)?;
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
            .as_chunks::<4>()
            .0
            .iter()
            .all(|b| f32::from_le_bytes(*b).is_finite())
    } else {
        bytes
            .as_chunks::<8>()
            .0
            .iter()
            .all(|b| f64::from_le_bytes(*b).is_finite())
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
    validate_execution_capabilities(&cfg)?;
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
            .ok()
            .and_then(|n| n.checked_mul(cfg.model.catchment_count))
            .and_then(|n| n.checked_mul(4))
            .ok_or("meteorology offset overflow")?;
        let bytes = fs::read(input.join(name)).map_err(|e| InputFailure::Io(e.to_string()))?;
        if name == "wind_speed.bin"
            && bytes
                .as_chunks::<4>()
                .0
                .iter()
                .any(|b| f32::from_le_bytes(*b) < 0.0)
        {
            return Err("wind_speed.bin contains missing or negative speed; provide complete modern wind forcing".into());
        }
        fs::write(
            input.join(name),
            bytes
                .get(
                    offset
                        ..offset
                            .checked_add(
                                total
                                    .checked_mul(cfg.model.catchment_count)
                                    .and_then(|n| n.checked_mul(4))
                                    .ok_or("meteorology length overflow")?,
                            )
                            .ok_or("meteorology offset overflow")?,
                )
                .ok_or("meteorology coverage mismatch")?,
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

#[cfg(test)]
mod protocol_tests {
    use super::*;
    use crate::store::{IntervalAxis, Provenance, TimeInterval};
    #[test]
    fn rainfall_is_time_major_little_endian_and_keeps_zero() {
        let at: NaiveDateTime = "2026-07-31T23:00:00".parse().unwrap();
        let mut f = BasinForcing {
            timeline: IntervalAxis {
                time_zone: "UTC".into(),
                bounds: (0..3)
                    .map(|h| TimeInterval {
                        start: at + chrono::Duration::hours(h),
                        end: at + chrono::Duration::hours(h + 1),
                    })
                    .collect(),
            },
            basins: BasinGeometry {
                mini_ids: vec![1, 2],
                longitudes: vec![0.0, 1.0],
                latitudes: vec![0.0, 1.0],
                source: Provenance {
                    source_ids: vec![],
                    processing: serde_json::Value::Null,
                },
            },
            values: vec![1.0, 0.0, 0.0, 9.25, 2.0, 4.0],
            valid: vec![true; 6],
            provenance: Provenance {
                source_ids: vec![],
                processing: serde_json::Value::Null,
            },
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("precipitation.bin");
        write_rainfall(&path, &f).unwrap();
        assert_eq!(
            fs::read(&path).unwrap(),
            [1.0_f32, 0.0, 0.0, 9.25, 2.0, 4.0]
                .into_iter()
                .flat_map(f32::to_le_bytes)
                .collect::<Vec<_>>()
        );
        f.valid[0] = false;
        assert!(write_rainfall(&path, &f).is_err());
        f.valid[0] = true;
        f.values[0] = f64::MAX;
        assert!(write_rainfall(&path, &f).is_err());
        let missing_is_io = matches!(
            read_basin_geometry(&dir.path().join("absent")),
            Err(super::super::ModelError::Io(_))
        );
        assert!(missing_is_io);
    }
    #[test]
    fn interval_start_labels_cross_the_month_boundary_without_an_extra_row() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path();
        crate::model::test_inputs::install(input);
        let files = super::super::river();
        let basins = read_basin_geometry(&input.join(&files.geometry)).unwrap();
        let first = "2026-08-01T00:00:00".parse().unwrap();
        write_metadata(files, input, first, 3, &basins).unwrap();
        let cfg =
            super::super::configuration::Configuration::read(&input.join(&files.controls)).unwrap();
        assert_eq!(cfg.model.simulation_start, "2026-07-31 23:00");
        assert_eq!(cfg.model.simulation_end, "2026-08-01 01:00");
        assert!(!input.join("Previsao.meta").exists());
        assert_eq!(cfg.output.write_discharge, 1);
        assert_eq!(cfg.output.write_water_surface_elevation, 1);
    }
    #[test]
    fn nested_boundary_inputs_are_frozen_and_revalidated_independently() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("model");
        crate::model::test_inputs::install(&source);
        let mut vegetation = fs::read(source.join("vegetation.par")).unwrap();
        vegetation[0] = 0xff;
        fs::write(source.join("vegetation.par"), &vegetation).unwrap();
        let files = super::super::river();
        let path = source.join(&files.controls);
        let mut cfg = super::super::configuration::Configuration::read(&path).unwrap();
        cfg.routing.boundaries_enabled = 1;
        fs::write(path, cfg.serialize()).unwrap();
        fs::create_dir(source.join("boundary_series")).unwrap();
        fs::write(source.join("boundaries.txt"),"# boundary_id catchment role condition mode series_id timescale_seconds kp\ngauge 1 prescription stage interpolated gauge 3600 0\n").unwrap();
        fs::write(
            source.join("boundary_series/gauge.txt"),
            "2026 7 10 0 0\n2026 7 10 1 NA\n2026 7 10 8 2\n",
        )
        .unwrap();
        let target = dir.path().join("frozen");
        super::super::stage_baseline(files, &source, &source.join(&files.geometry), None, &target)
            .unwrap();
        fs::remove_dir_all(&source).unwrap();
        validate_baseline(files, &target, &target.join(&files.geometry)).unwrap();
        let frozen =
            super::super::configuration::Configuration::read(&target.join(&files.controls))
                .unwrap();
        super::super::forcing::validate_series_coverage(files, &target, &frozen).unwrap();
        fs::write(
            target.join("boundary_series/gauge.txt"),
            "2026 7 10 0 0\n2026 7 10 7 2\n",
        )
        .unwrap();
        assert!(super::super::forcing::validate_series_coverage(files, &target, &frozen).is_err());
    }
    #[test]
    fn native_meteorology_is_sliced_by_interval_starts_without_a_shift() {
        let dir = tempfile::tempdir().unwrap();
        crate::model::test_inputs::install(dir.path());
        let files = super::super::river();
        let path = dir.path().join("config.nml");
        let mut cfg = super::super::configuration::Configuration::read(&path).unwrap();
        cfg.forcing.use_wind_timeseries = 1;
        fs::write(path, cfg.serialize()).unwrap();
        fs::write(
            dir.path().join("wind_speed.bin"),
            [1_f32, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0, 128.0]
                .into_iter()
                .flat_map(f32::to_le_bytes)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let basins = read_basin_geometry(&dir.path().join(&files.geometry)).unwrap();
        write_metadata(
            files,
            dir.path(),
            "2026-07-10T03:00:00".parse().unwrap(),
            2,
            &basins,
        )
        .unwrap();
        assert_eq!(
            fs::read(dir.path().join("wind_speed.bin")).unwrap(),
            [4_f32, 8.0]
                .into_iter()
                .flat_map(f32::to_le_bytes)
                .collect::<Vec<_>>()
        );
    }
    #[test]
    fn selected_geometry_and_soil_are_validated_as_one_scientific_selection() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        crate::model::test_inputs::install(&source);
        let files = super::super::river();
        let path = source.join("config.nml");
        let mut cfg = super::super::configuration::Configuration::read(&path).unwrap();
        cfg.model.subbasin_count = 2;
        cfg.model.last_subbasin = 2;
        fs::write(path, cfg.serialize()).unwrap();
        let original = fs::read_to_string(source.join("soil.par")).unwrap();
        let unused = original
            .replace("Watershed 1", "Watershed 2")
            .replace("   0.300", "   0.000");
        fs::write(source.join("soil.par"), format!("{original}{unused}")).unwrap();
        let chosen_soil = dir.path().join("chosen.par");
        fs::write(
            &chosen_soil,
            format!(
                "{}{}",
                original.replace("   0.300", "   0.000"),
                original.replace("Watershed 1", "Watershed 2")
            ),
        )
        .unwrap();
        let mut mini = fs::read_to_string(source.join("mini.gtp")).unwrap();
        let row = mini.find('\n').unwrap() + 1;
        mini.replace_range(row + 46..row + 54, "       2");
        let chosen_geometry = dir.path().join("chosen.gtp");
        fs::write(&chosen_geometry, mini).unwrap();
        assert!(validate_baseline(files, &source, &chosen_geometry).is_err());
        let target = dir.path().join("frozen");
        super::super::stage_baseline(
            files,
            &source,
            &chosen_geometry,
            Some(&chosen_soil),
            &target,
        )
        .unwrap();
        validate_baseline(files, &target, &target.join("mini.gtp")).unwrap();
        assert_eq!(
            fs::read(target.join("soil.par")).unwrap(),
            fs::read(chosen_soil).unwrap()
        );
    }
    #[test]
    fn muskingum_controls_parse_but_execution_rejects_uncomputed_hydraulic_levels() {
        let dir = tempfile::tempdir().unwrap();
        crate::model::test_inputs::install(dir.path());
        let files = super::super::river();
        let path = dir.path().join("config.nml");
        let mut cfg = super::super::configuration::Configuration::read(&path).unwrap();
        cfg.routing.routing_mode = 0;
        fs::write(&path, cfg.serialize()).unwrap();
        super::super::configuration::Configuration::read(&path).unwrap();
        let target = dir.path().join("never-staged");
        let error = super::super::stage_baseline(
            files,
            dir.path(),
            &dir.path().join("mini.gtp"),
            None,
            &target,
        )
        .unwrap_err();
        assert!(error.contains("does not compute hydraulic elevations"));
        assert!(!target.exists());
        let basins = read_basin_geometry(&dir.path().join("mini.gtp")).unwrap();
        assert!(
            write_metadata(
                files,
                dir.path(),
                "2026-07-10T01:00:00".parse().unwrap(),
                1,
                &basins
            )
            .is_err()
        );
    }
}
