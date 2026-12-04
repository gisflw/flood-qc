mod fixed;
mod geometry;
mod soil;

pub(crate) use self::geometry::GeometryFile;
pub(crate) use self::soil::{SoilFile, parse_classes};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn with_path<T>(path: &Path, result: Result<T, String>) -> Result<T, String> {
    result.map_err(|error| format!("{}: {error}", path.display()))
}

fn read_bytes(path: &Path) -> Result<Vec<u8>, String> {
    with_path(path, fs::read(path).map_err(|error| error.to_string()))
}

fn replacements(
    files: &super::EngineDefinition,
    input: &Path,
    geometry: Option<&Path>,
    soil: Option<&Path>,
) -> Result<Vec<(PathBuf, Vec<u8>)>, String> {
    if geometry.is_none() && soil.is_none() {
        return Ok(Vec::new());
    }

    let cell_path = input.join(&files.geometry);
    let base = with_path(&cell_path, GeometryFile::parse(read_bytes(&cell_path)?))?;
    let mut replacements = Vec::new();
    if let Some(path) = geometry {
        let selected = with_path(path, GeometryFile::parse(read_bytes(path)?))?;
        let compatible = selected.rows().len() == base.rows().len()
            && selected.block_count() == base.block_count()
            && selected.rows().iter().zip(base.rows()).all(|(new, old)| {
                (
                    new.cat_id,
                    new.mini,
                    new.longitude,
                    new.latitude,
                    new.subbasin,
                ) == (
                    old.cat_id,
                    old.mini,
                    old.longitude,
                    old.latitude,
                    old.subbasin,
                )
            });
        if !compatible {
            return Err(format!(
                "{}: geometry changes ordered MINI, CatID, coordinates, Sub, or BLC count",
                path.display()
            ));
        }

        replacements.push((cell_path, selected.bytes().to_vec()));
        for alias in &files.geometry_aliases {
            let path = input.join(alias);
            if path.is_file() {
                replacements.push((path, selected.bytes().to_vec()));
            }
        }
    }
    if let Some(path) = soil {
        let soil_path = input.join(&files.soil);
        let baseline = read_bytes(&soil_path)?;
        let count = watershed_count(&base);
        let names = with_path(
            &soil_path,
            soil::baseline_classes(&baseline, base.block_count()),
        )?;
        with_path(&soil_path, SoilFile::parse(baseline, count, &names))?;
        let selected = read_bytes(path)?;
        let selected = with_path(path, SoilFile::parse(selected, count, &names))?;
        replacements.push((soil_path, selected.bytes().to_vec()));
    }
    if input.join(&files.controls).is_file() {
        let cfg = super::configuration::Configuration::read(&input.join(&files.controls))?;
        validate_modern_parameters(
            input,
            files,
            &cfg,
            geometry.unwrap_or(&input.join(&files.geometry)),
            soil,
        )?;
    }
    Ok(replacements)
}

pub(crate) fn watershed_count(geometry: &GeometryFile) -> usize {
    geometry
        .rows()
        .iter()
        .map(|row| row.subbasin)
        .max()
        .unwrap_or(0)
}

pub(crate) fn validate_calibration(
    files: &super::EngineDefinition,
    input: &Path,
    geometry: Option<&Path>,
    soil: Option<&Path>,
) -> Result<(), String> {
    replacements(files, input, geometry, soil).map(|_| ())
}

pub(crate) fn install_calibration(
    files: &super::EngineDefinition,
    stage_input: &Path,
    geometry: Option<&Path>,
    soil: Option<&Path>,
) -> Result<(), String> {
    for (path, bytes) in replacements(files, stage_input, geometry, soil)? {
        with_path(&path, crate::store::write_atomic(&path, &bytes))?;
    }
    if stage_input.join(&files.controls).is_file() {
        super::input::validate_baseline(files, stage_input, &stage_input.join(&files.geometry))?;
    }
    Ok(())
}

/// Fixed-field modern parameter files preserve all eight soil values, including Kinf.
pub(super) fn validate_modern_parameters(
    input: &Path,
    files: &super::EngineDefinition,
    cfg: &super::configuration::Configuration,
    geometry_path: &Path,
    soil_path: Option<&Path>,
) -> Result<(), String> {
    let soil = read_bytes(soil_path.unwrap_or(&input.join(&files.soil)))?;
    let baseline = read_bytes(&input.join(&files.soil))?;
    let classes = soil::baseline_classes(&baseline, cfg.model.hru_count)?;
    let soil = SoilFile::parse(soil, cfg.model.subbasin_count, &classes)?;
    let geometry = std::fs::read_to_string(geometry_path).map_err(|e| e.to_string())?;
    for row in geometry.lines().skip(1).filter(|s| !s.trim().is_empty()) {
        let f: Vec<_> = row.split_whitespace().collect();
        let sub = f
            .get(4)
            .and_then(|s| s.parse::<usize>().ok())
            .ok_or("invalid geometry subbasin")?;
        if sub < cfg.model.first_subbasin || sub > cfg.model.last_subbasin {
            continue;
        }
        for (hru, values) in soil.watersheds()[sub - 1].classes.iter().enumerate() {
            let percent = f
                .get(17 + hru)
                .and_then(|s| s.parse::<f64>().ok())
                .ok_or("missing geometry HRU")?;
            if values[0] > 0.001 && percent >= 0.0001 && !(0.0 < values[6] && values[6] < 1.0) {
                return Err("modern soil WC must be in (0,1) for active soil HRUs".into());
            }
        }
    }
    let bytes = read_bytes(&input.join(&files.vegetation))?;
    // Numeric fields are ASCII; fixed-width labels and headers retain the
    // Latin-1 bytes accepted by the committed engine reader.
    let mut rows = bytes
        .split(|byte| *byte == b'\n')
        .map(<[u8]>::trim_ascii_end);
    for _ in 0..cfg.model.climate_region_count {
        for block in 0..4 {
            for _ in 0..if block == 0 { 4 } else { 2 } {
                rows.next().ok_or("missing vegetation header")?;
            }
            for _ in 0..cfg.model.hru_count {
                let row = rows.next().ok_or("missing vegetation HRU")?;
                if row.len() < 70 {
                    return Err("vegetation requires A10 plus twelve F5.2 monthly fields".into());
                }
                for value in row[10..70].as_chunks::<5>().0 {
                    let value = std::str::from_utf8(value)
                        .map_err(|_| "invalid vegetation field")?
                        .trim()
                        .parse::<f64>()
                        .map_err(|_| "invalid vegetation field")?;
                    if !value.is_finite() || value < 0.0 {
                        return Err(
                            "vegetation parameters must be finite and nonnegative absolute values"
                                .into(),
                        );
                    }
                }
            }
        }
    }
    if rows.any(|s| !s.trim_ascii().is_empty()) {
        return Err("unexpected vegetation records".into());
    }
    Ok(())
}
