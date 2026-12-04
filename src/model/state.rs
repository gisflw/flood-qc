use super::{ModelError, configuration::Configuration};
use crate::store::{copy_tree, sync_tree};
use chrono::{NaiveDateTime, Timelike};
use std::{fs, path::Path};

pub(crate) fn configure_run(
    files: &super::EngineDefinition,
    input: &Path,
    threads: usize,
    routing: Option<crate::store::RoutingMode>,
    save_at: Option<NaiveDateTime>,
) -> Result<(), String> {
    let path = input.join(&files.controls);
    let mut cfg = Configuration::read(&path)?;
    cfg.routing.thread_count = threads;
    if let Some(route) = routing {
        let requested = match route {
            crate::store::RoutingMode::Inertial => 1,
            crate::store::RoutingMode::MuskingumCunge => 0,
        };
        if requested != cfg.routing.routing_mode {
            return Err("routing selection differs from reviewed config.nml; supply a model input folder reviewed for that routing method".into());
        }
    }
    if let Some(at) = save_at {
        let closing = cfg.end()? + chrono::Duration::hours(1);
        if at < cfg.start()? || at > closing {
            return Err("state save is outside the scenario boundaries".into());
        }
        cfg.model.hotstart_write_mode = 3;
    }
    cfg.validate()?;
    super::forcing::validate_series_coverage(files, input, &cfg)?;
    fs::write(path, cfg.serialize()).map_err(|e| e.to_string())
}
fn names(directory: &Path, at: NaiveDateTime) -> Result<Vec<String>, ModelError> {
    let suffix = at.format("%Y%m%d%H").to_string();
    let mut names = Vec::from([
        format!("runoff_state_{suffix}.bin"),
        format!("inertial_state_{suffix}.bin"),
    ]);
    for prefix in ["connection_state_", "assimilation_state_"] {
        let name = format!("{prefix}{suffix}.txt");
        if directory.join(&name).is_file() {
            names.push(name);
        }
    }
    Ok(names)
}
pub(crate) fn validate_hot_start(
    files: &super::EngineDefinition,
    directory: &Path,
    input: &Path,
    at: NaiveDateTime,
    minis: usize,
) -> Result<(), ModelError> {
    validate_state(files, directory, input, at, minis).map_err(ModelError::MalformedOutput)
}
fn validate_state(
    files: &super::EngineDefinition,
    directory: &Path,
    input: &Path,
    at: NaiveDateTime,
    minis: usize,
) -> Result<(), String> {
    use std::collections::{BTreeMap, HashSet};
    let cfg = Configuration::read(&input.join(&files.controls))?;
    if at.minute() != 0
        || at.second() != 0
        || at.nanosecond() != 0
        || at < cfg.start()?
        || at > cfg.end()? + chrono::Duration::hours(1)
    {
        return Err("checkpoint timestamp is outside the configured physical boundaries".into());
    }
    if minis == 0 || cfg.model.catchment_count != minis {
        return Err("state geometry count mismatch".into());
    }
    let geometry = fs::read_to_string(input.join(&files.geometry)).map_err(|e| e.to_string())?;
    let mut higher_order = 0_usize;
    let mut rows = 0;
    for row in geometry.lines().skip(1).filter(|s| !s.trim().is_empty()) {
        let order = row
            .split_whitespace()
            .nth(12)
            .and_then(|s| s.parse::<usize>().ok())
            .ok_or("invalid checkpoint geometry order")?;
        if order == 0 {
            return Err("invalid checkpoint geometry order".into());
        }
        higher_order += usize::from(order > 1);
        rows += 1;
    }
    if rows != minis {
        return Err("state geometry count mismatch".into());
    }
    let base = cfg
        .model
        .hru_count
        .checked_mul(2)
        .and_then(|v| v.checked_add(8))
        .and_then(|v| v.checked_mul(minis))
        .ok_or("runoff state dimension overflow")?;
    let minimum = base
        .checked_add(higher_order)
        .ok_or("runoff state dimension overflow")?;
    let maximum = higher_order
        .checked_mul(150)
        .and_then(|v| base.checked_add(v))
        .ok_or("runoff state dimension overflow")?;
    let suffix = at.format("%Y%m%d%H");
    let runoff = fs::read(directory.join(format!("runoff_state_{suffix}.bin")))
        .map_err(|e| e.to_string())?;
    let words = runoff.len() / 4;
    if runoff.len() % 4 != 0
        || words < minimum
        || words > maximum
        || !runoff
            .as_chunks::<4>()
            .0
            .iter()
            .all(|b| f32::from_le_bytes(*b).is_finite())
    {
        return Err(
            "runoff state length or values disagree with N/HRU and routing reach bounds".into(),
        );
    }
    let inertial = fs::read(directory.join(format!("inertial_state_{suffix}.bin")))
        .map_err(|e| e.to_string())?;
    if minis.checked_mul(9).and_then(|n| n.checked_mul(8)) != Some(inertial.len())
        || !inertial
            .as_chunks::<8>()
            .0
            .iter()
            .all(|b| f64::from_le_bytes(*b).is_finite())
    {
        return Err("inertial state requires nine finite f64 catchment arrays".into());
    }
    let locals = super::forcing::checkpoint_sites(files, input, &cfg)?;
    let assimilation = directory.join(format!("assimilation_state_{suffix}.txt"));
    if !locals.is_empty() {
        let mut required: BTreeMap<_, _> = locals
            .into_iter()
            .map(|(id, catchment, pi)| (id, (catchment, pi)))
            .collect();
        let text = fs::read_to_string(&assimilation)
            .map_err(|e| format!("assimilation companion: {e}"))?;
        for row in text.lines().filter(|s| !s.trim().is_empty()) {
            let f: Vec<_> = row.split_whitespace().collect();
            let Some((catchment, pi)) = f.first().and_then(|id| required.remove(*id)) else {
                return Err("unknown or duplicate assimilation checkpoint site".into());
            };
            if f.len() != if pi { 4 } else { 3 }
                || f[1].parse::<usize>().ok() != Some(catchment)
                || f[2..]
                    .iter()
                    .any(|v| v.parse::<f64>().ok().is_none_or(|v| !v.is_finite()))
            {
                return Err("invalid committed assimilation checkpoint record".into());
            }
        }
        if !required.is_empty() {
            return Err("missing assimilation checkpoint site".into());
        }
    } else if assimilation.exists() {
        return Err("unexpected assimilation companion without local targets".into());
    }
    let connections = directory.join(format!("connection_state_{suffix}.txt"));
    if cfg.routing.lateral_connections_enabled == 1 {
        let expected =
            fs::read_to_string(input.join(&files.connectivity)).map_err(|e| e.to_string())?;
        let mut required = BTreeMap::new();
        for row in expected
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with('#') && !s.starts_with("connection_id"))
        {
            let f: Vec<_> = row.split_whitespace().collect();
            if f.len() != 8
                || required
                    .insert(
                        f[0].to_owned(),
                        f.iter().skip(1).map(|s| s.to_string()).collect::<Vec<_>>(),
                    )
                    .is_some()
            {
                return Err("invalid selected checkpoint connection table".into());
            }
        }
        let text =
            fs::read_to_string(&connections).map_err(|e| format!("connection companion: {e}"))?;
        let mut lines = text.lines();
        if lines.next() != Some("MGB_CONNECTION_STATE_V1") {
            return Err("invalid committed connection checkpoint header".into());
        }
        let mut seen = HashSet::new();
        for row in lines
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with('#'))
        {
            let f: Vec<_> = row.split_whitespace().collect();
            if f.len() != 9 || !seen.insert(f[0].to_owned()) {
                return Err("invalid or duplicate connection checkpoint".into());
            }
            let selected = required
                .remove(f[0])
                .ok_or("unknown checkpoint connection")?;
            let mode = match selected[2].as_str() {
                "open" => "1",
                "overbank" => "2",
                _ => return Err("unknown selected connection mode".into()),
            };
            if f[1].parse::<usize>().ok() != selected[0].parse::<usize>().ok()
                || f[2].parse::<usize>().ok() != selected[1].parse::<usize>().ok()
                || f[3] != mode
            {
                return Err("checkpoint connection identity/mode mismatch".into());
            }
            for (actual, expected) in f[4..8].iter().zip(&selected[3..7]) {
                let a = actual
                    .parse::<f64>()
                    .map_err(|_| "invalid checkpoint connection geometry")?;
                let b = expected
                    .parse::<f64>()
                    .map_err(|_| "invalid selected connection geometry")?;
                if !a.is_finite() || a != b {
                    return Err("checkpoint connection geometry changed".into());
                }
            }
            if f[8].parse::<f64>().ok().is_none_or(|v| !v.is_finite()) {
                return Err("nonfinite connection checkpoint momentum".into());
            }
        }
        if !required.is_empty() {
            return Err("missing checkpoint connection".into());
        }
    } else if connections.exists() {
        return Err("unexpected connection checkpoint".into());
    }
    Ok(())
}
pub(crate) fn package_hot_start(
    files: &super::EngineDefinition,
    output: &Path,
    destination: &Path,
    at: NaiveDateTime,
    minis: usize,
) -> Result<(), ModelError> {
    let mut created = false;
    let result = (|| {
        let input = output
            .parent()
            .ok_or("state output needs runtime parent")?
            .join("input");
        validate_hot_start(files, output, &input, at, minis)?;
        let cfg = Configuration::read(&input.join(&files.controls))?;
        if cfg.model.hotstart_write_mode == 3 {
            // Mode 3 supplies an independent size witness at every boundary.
            // Reach counts come from Fortran; keep that numerical calculation there.
            let selected =
                fs::metadata(output.join(format!("runoff_state_{}.bin", at.format("%Y%m%d%H"))))
                    .map_err(|e| e.to_string())?
                    .len();
            let mut date = cfg.start()?;
            let closing = cfg.end()? + chrono::Duration::hours(1);
            while date <= closing {
                let path = output.join(format!("runoff_state_{}.bin", date.format("%Y%m%d%H")));
                if fs::metadata(&path)
                    .map_err(|e| format!("{}: {e}", path.display()))?
                    .len()
                    != selected
                {
                    return Err(
                        "inconsistent runoff checkpoint dimensions across mode-3 boundaries".into(),
                    );
                }
                date += chrono::Duration::hours(1);
            }
        }
        fs::create_dir(destination).map_err(|e| e.to_string())?;
        created = true;
        for name in names(output, at)? {
            copy_tree(&output.join(&name), &destination.join(name))?;
        }
        sync_tree(destination)
    })();
    if result.is_err() && created {
        let _ = fs::remove_dir_all(destination);
    }
    result.map_err(ModelError::Io)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_state_capture_preserves_an_existing_destination() {
        let temp = tempfile::tempdir().unwrap();
        let destination = temp.path().join("retained");
        fs::create_dir(&destination).unwrap();
        fs::write(destination.join("irreplaceable"), b"original").unwrap();
        let at = "2026-07-10T00:00:00".parse().unwrap();
        assert!(
            package_hot_start(
                super::super::river(),
                &temp.path().join("missing"),
                &destination,
                at,
                1
            )
            .is_err()
        );
        assert_eq!(
            fs::read(destination.join("irreplaceable")).unwrap(),
            b"original"
        );
        let input = temp.path().join("input");
        let output = temp.path().join("hotstart");
        crate::model::test_inputs::install(&input);
        fs::create_dir(&output).unwrap();
        fs::write(
            output.join("runoff_state_2026071000.bin"),
            [0_f32; 10]
                .into_iter()
                .flat_map(f32::to_le_bytes)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        fs::write(
            output.join("inertial_state_2026071000.bin"),
            [0_f64; 9]
                .into_iter()
                .flat_map(f64::to_le_bytes)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        assert!(package_hot_start(super::super::river(), &output, &destination, at, 1).is_err());
        assert_eq!(
            fs::read(destination.join("irreplaceable")).unwrap(),
            b"original"
        );
    }

    #[test]
    fn outlet_only_state_needs_no_assimilation_and_local_state_requires_matching_rows() {
        let temp = tempfile::tempdir().unwrap();
        let input = temp.path().join("input");
        let output = temp.path().join("hotstart");
        crate::model::test_inputs::install(&input);
        fs::create_dir(&output).unwrap();
        let files = super::super::river();
        let config = input.join(&files.controls);
        let mut cfg = Configuration::read(&config).unwrap();
        cfg.routing.boundaries_enabled = 1;
        fs::write(config, cfg.serialize()).unwrap();
        fs::write(
            input.join("boundaries.txt"),
            "sea 1 downstream bankfull 0.25\n",
        )
        .unwrap();
        let at = "2026-07-10T01:00:00".parse().unwrap();
        let runoff = output.join("runoff_state_2026071001.bin");
        fs::write(
            &runoff,
            [0_f32; 10]
                .into_iter()
                .flat_map(f32::to_le_bytes)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        fs::write(
            output.join("inertial_state_2026071001.bin"),
            [0_f64; 9]
                .into_iter()
                .flat_map(f64::to_le_bytes)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let package = temp.path().join("state");
        package_hot_start(files, &output, &package, at, 1).unwrap();
        assert_eq!(fs::read_dir(package).unwrap().count(), 2);
        fs::write(&runoff, 0_f32.to_le_bytes()).unwrap();
        assert!(validate_hot_start(files, &output, &input, at, 1).is_err());
        fs::write(
            &runoff,
            [0_f32; 10]
                .into_iter()
                .flat_map(f32::to_le_bytes)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        fs::write(input.join("boundaries.txt"),"# boundary_id catchment role condition mode series_id timescale_seconds kp\ngauge 1 prescription discharge instantaneous q 3600 0.25\n").unwrap();
        assert!(validate_hot_start(files, &output, &input, at, 1).is_err());
        let companion = output.join("assimilation_state_2026071001.txt");
        for invalid in [
            "gauge 1 1\n",
            "gauge 1 1 NaN\n",
            "gauge 2 1 0.5\n",
            "other 1 1 0.5\n",
            "gauge 1 1 0.5\ngauge 1 1 0.5\n",
        ] {
            fs::write(&companion, invalid).unwrap();
            assert!(validate_hot_start(files, &output, &input, at, 1).is_err());
        }
        fs::write(companion, "gauge 1 -1 0.5\n").unwrap();
        validate_hot_start(files, &output, &input, at, 1).unwrap();
    }
}
