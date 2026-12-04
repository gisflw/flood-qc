use super::{ModelError, configuration::Configuration};
use crate::store::{copy_tree, sync_tree};
use chrono::NaiveDateTime;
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
    fs::write(path, cfg.serialize()).map_err(|e| e.to_string())
}
fn names(directory: &Path, at: NaiveDateTime) -> Result<Vec<String>, ModelError> {
    let suffix = at.format("%Y%m%d%H").to_string();
    let mut names = vec![
        format!("runoff_state_{suffix}.bin"),
        format!("inertial_state_{suffix}.bin"),
    ];
    for prefix in ["connection_state_", "assimilation_state_"] {
        let name = format!("{prefix}{suffix}.txt");
        if directory.join(&name).is_file() {
            names.push(name);
        }
    }
    Ok(names)
}
pub(crate) fn validate_hot_start(
    _files: &super::EngineDefinition,
    directory: &Path,
    at: NaiveDateTime,
    minis: usize,
) -> Result<(), ModelError> {
    if minis == 0 {
        return Err(ModelError::InvalidGeometry(
            "state requires catchments".into(),
        ));
    }
    let names = names(directory, at)?;
    for (i, name) in names.iter().enumerate() {
        let path = directory.join(name);
        let bytes = fs::read(&path)
            .map_err(|e| ModelError::MissingOutput(format!("{}: {e}", path.display())))?;
        if bytes.is_empty() {
            return Err(ModelError::MalformedOutput(format!("empty state {name}")));
        }
        if i == 0 {
            if bytes.len() % 4 != 0
                || !bytes
                    .chunks_exact(4)
                    .all(|b| f32::from_le_bytes(b.try_into().unwrap()).is_finite())
            {
                return Err(ModelError::MalformedOutput("invalid runoff state".into()));
            }
        } else if i == 1 {
            if minis.checked_mul(9).and_then(|n| n.checked_mul(8)) != Some(bytes.len())
                || !bytes
                    .chunks_exact(8)
                    .all(|b| f64::from_le_bytes(b.try_into().unwrap()).is_finite())
            {
                return Err(ModelError::MalformedOutput("invalid inertial state".into()));
            }
        }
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
        validate_hot_start(files, output, at, minis)?;
        let input = output
            .parent()
            .ok_or("state output needs runtime parent")?
            .join("input");
        let cfg = Configuration::read(&input.join(&files.controls))?;
        let suffix = at.format("%Y%m%d%H");
        for (enabled, prefix) in [
            (cfg.routing.lateral_connections_enabled, "connection_state_"),
            (cfg.routing.boundaries_enabled, "assimilation_state_"),
        ] {
            if enabled == 1 && !output.join(format!("{prefix}{suffix}.txt")).is_file() {
                return Err(format!("missing required {prefix} companion"));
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
        let at = "2026-01-01T00:00:00".parse().unwrap();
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
            output.join("runoff_state_2026010100.bin"),
            0_f32.to_le_bytes(),
        )
        .unwrap();
        fs::write(
            output.join("inertial_state_2026010100.bin"),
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
}
