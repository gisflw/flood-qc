use super::{ForecastCatalog, HistoricalRainfall, InputSetManifest, current_input_set};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Debug, Serialize)]
pub struct HistoryPruneReport {
    pub before: String,
    pub applied: bool,
    pub runs: Vec<String>,
    pub protected_runs: Vec<String>,
    pub members: Vec<PathBuf>,
    pub reclaimable_bytes: u64,
}

fn bytes(path: &Path) -> Result<u64, String> {
    let metadata = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if metadata.is_symlink() {
        return Err("symlink in managed history".into());
    }
    if metadata.is_file() {
        return Ok(metadata.len());
    }
    if !metadata.is_dir() {
        return Err("unexpected managed history member".into());
    }
    let mut size = 0u64;
    for entry in fs::read_dir(path).map_err(|e| e.to_string())? {
        size = size
            .checked_add(bytes(&entry.map_err(|e| e.to_string())?.path())?)
            .ok_or("history size overflow")?;
    }
    Ok(size)
}
fn directories(path: &Path) -> Result<Vec<PathBuf>, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let mut result = Vec::new();
    for entry in fs::read_dir(path).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if kind.is_symlink() {
            return Err("symlink in managed registry".into());
        }
        if kind.is_dir() {
            result.push(entry.path());
        }
    }
    result.sort();
    Ok(result)
}
fn pin_selection(
    workspace: &Path,
    set: &InputSetManifest,
    objects: &mut BTreeSet<PathBuf>,
) -> Result<(), String> {
    for object in &set.objects {
        if !super::run_cache::valid_run_id(&object.object) {
            return Err("invalid registered object reference".into());
        }
        let mut relative = Path::new("assets/objects").join(&object.object);
        if object.object == "forecasts" {
            let member = object
                .member
                .as_ref()
                .ok_or("missing forecast object member")?;
            // The shared catalog's coordination file belongs to the catalog
            // itself. Asset directories have their own separate roots below.
            if member == Path::new("access.lock") {
                objects.insert(relative);
                continue;
            }
            let Some(Component::Normal(id)) = member.components().next() else {
                return Err("invalid forecast object member".into());
            };
            relative.push(id);
        }
        objects.insert(relative);
    }
    if let HistoricalRainfall::Imerg { object_ids } =
        &set.recipe.document.observed.historical_rainfall
    {
        for id in object_ids {
            super::imerg::registered_imerg_path_unlocked(workspace, id)?;
            objects.insert(Path::new("assets/objects").join(id));
        }
    }
    Ok(())
}

/// Managed roots and lock files must stay inside the selected workspace.
/// Reject links before any cleanup can follow them.
pub(super) fn validate_roots(workspace: &Path) -> Result<(), String> {
    for name in [
        "results",
        "runs",
        "work",
        "work/.prune-trash",
        "assets",
        "assets/selections",
        "assets/objects",
        "assets/objects/forecasts",
    ] {
        match fs::symlink_metadata(workspace.join(name)) {
            Ok(meta) if meta.is_dir() && !meta.is_symlink() => (),
            Ok(_) => return Err(format!("invalid managed directory {name}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.to_string()),
        }
    }
    for name in [
        "results/access.lock",
        "assets/objects/access.lock",
        "assets/objects/forecasts/access.lock",
        "results/active.toml",
        "assets/selections/current.toml",
    ] {
        match fs::symlink_metadata(workspace.join(name)) {
            Ok(meta) if meta.is_file() && !meta.is_symlink() => (),
            Ok(_) => return Err(format!("invalid managed file {name}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}

/// Caller holds the workspace operation lock. Planning validates the entire
/// retained graph before moving any member. Observations are never swept.
pub(crate) fn prune_history(
    workspace: &Path,
    before: chrono::DateTime<chrono::Utc>,
    apply: bool,
    configured_imerg: &[String],
) -> Result<HistoryPruneReport, String> {
    validate_roots(workspace)?;
    super::run_cache::recover_run_cache(workspace)?;
    fs::create_dir_all(workspace.join("results")).map_err(|e| e.to_string())?;
    let mut report = HistoryPruneReport {
        before: before.to_rfc3339(),
        applied: false,
        runs: Vec::new(),
        protected_runs: Vec::new(),
        members: Vec::new(),
        reclaimable_bytes: 0,
    };
    let results = workspace.join("results");
    let metadata = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(results.join("access.lock"))
        .map_err(|e| e.to_string())?;
    metadata.lock().map_err(|e| e.to_string())?;
    fs::create_dir_all(workspace.join("assets/objects")).map_err(|e| e.to_string())?;
    let forecasts = workspace.join("assets/objects/forecasts");
    let objects_guard = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(workspace.join("assets/objects/access.lock"))
        .map_err(|e| e.to_string())?;
    objects_guard.lock().map_err(|e| e.to_string())?;
    let _forecast_guard = if forecasts.is_dir() {
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(forecasts.join("access.lock"))
            .map_err(|e| e.to_string())?;
        file.lock().map_err(|e| e.to_string())?;
        Some(file)
    } else {
        None
    };
    let active = super::run_cache::active_run(workspace)?;
    let mut protected = BTreeSet::new();
    if active.as_ref().is_some_and(|p| !p.is_dir()) {
        return Err("active result directory is missing".into());
    }
    let mut held = Vec::new();
    for path in directories(&results)? {
        let id = super::run_cache::run_stage_id(&path)?.to_owned();
        if active.as_deref() == Some(path.as_path()) || path.join(".retained").is_file() {
            protected.insert(id);
            continue;
        }
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.join("readers.lock"))
            .map_err(|e| e.to_string())?;
        match lock.try_lock() {
            Ok(()) => held.push(lock),
            Err(std::fs::TryLockError::WouldBlock) => {
                protected.insert(id);
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    for path in directories(&workspace.join("work"))? {
        if let Ok(id) = super::run_cache::run_stage_id(&path) {
            protected.insert(id.to_owned());
        }
    }
    for id in &protected {
        let record = workspace.join("runs").join(format!("{id}.toml"));
        let attempt = super::run_cache::read_run_attempt(&record)?;
        let result = results.join(id);
        if result.is_dir()
            && (attempt.state != "completed"
                || super::read_retained_manifest(&result)?
                    .scenarios
                    .iter()
                    .all(|s| s.state != "completed")
                || super::run_manifest_path(&result)? != record
                || attempt
                    .operation
                    .as_ref()
                    .is_none_or(|op| op.recipe.input_set_id.is_none()))
        {
            return Err("protected result has no complete authoritative input binding".into());
        }
    }
    let mut selections = BTreeSet::new();
    let mut bindings: BTreeMap<String, Vec<super::OperationManifest>> = BTreeMap::new();
    let mut objects = BTreeSet::new();
    if let Some(current) = current_input_set(workspace)? {
        selections.insert(current.id);
    }
    for id in configured_imerg {
        super::imerg::registered_imerg_path_unlocked(workspace, id)?;
        objects.insert(Path::new("assets/objects").join(id));
    }
    let runs = workspace.join("runs");
    if runs.is_dir() {
        for entry in fs::read_dir(&runs).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            if entry.file_type().map_err(|e| e.to_string())?.is_symlink() {
                return Err("symlink in run history".into());
            }
            if path.extension().is_none_or(|e| e != "toml") {
                continue;
            }
            let attempt = super::run_cache::read_run_attempt(&path)?;
            let created = chrono::DateTime::parse_from_rfc3339(&attempt.created_at)
                .map_err(|e| e.to_string())?
                .to_utc();
            let keep = protected.contains(&attempt.attempt_id)
                || created >= before
                || matches!(attempt.state.as_str(), "preparing" | "running");
            if keep {
                if attempt.state == "completed"
                    && attempt
                        .operation
                        .as_ref()
                        .is_none_or(|op| op.recipe.input_set_id.is_none())
                {
                    return Err("retained completed history has no registered input binding".into());
                }
                report.protected_runs.push(attempt.attempt_id.clone());
                if let Some(operation) = attempt.operation
                    && let Some(id) = operation.recipe.input_set_id.clone()
                {
                    if !super::input_sets::valid_id(&id) {
                        return Err("invalid retained selection identity".into());
                    }
                    selections.insert(id.clone());
                    bindings.entry(id).or_default().push(operation);
                }
            } else {
                report.runs.push(attempt.attempt_id);
                report.members.push(
                    path.strip_prefix(workspace)
                        .map_err(|e| e.to_string())?
                        .into(),
                );
            }
        }
    }
    for path in directories(&workspace.join("assets/selections"))? {
        let id = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("invalid selection identity")?;
        if path.join(".retained").is_file() {
            selections.insert(id.to_owned());
        }
        let selected = super::input_sets::read_input_set_unlocked(&path)?;
        if selected.id != id {
            return Err("selection directory and embedded identity differ".into());
        }
        if let Some(runs) = bindings.get(id) {
            for run in runs {
                super::validate_run_inputs(run, &selected)?;
            }
        }
        if selections.contains(id) {
            pin_selection(workspace, &selected, &mut objects)?;
        } else {
            report.members.push(
                path.strip_prefix(workspace)
                    .map_err(|e| e.to_string())?
                    .into(),
            );
        }
    }
    for id in &selections {
        if !workspace
            .join("assets/selections")
            .join(id)
            .join("input-set.toml")
            .is_file()
        {
            return Err(format!("missing retained selection {id}"));
        }
    }
    let forecasts = workspace.join("assets/objects/forecasts");
    if forecasts.is_dir() {
        let catalog =
            ForecastCatalog::open_read_only(workspace, &forecasts).map_err(|e| e.to_string())?;
        let choices = catalog
            .asset_choices_unlocked()
            .map_err(|e| e.to_string())?;
        let known: BTreeSet<_> = choices.iter().map(|c| c.asset_id.clone()).collect();
        let mut latest = BTreeMap::new();
        for choice in &choices {
            latest
                .entry((&choice.provider, &choice.model, &choice.product))
                .or_insert(&choice.cycle_utc);
        }
        for choice in &choices {
            catalog
                .check_native_available_unlocked(&choice.asset_id)
                .map_err(|e| e.to_string())?;
            if latest[&(&choice.provider, &choice.model, &choice.product)] == &choice.cycle_utc {
                objects.insert(Path::new("assets/objects/forecasts").join(&choice.asset_id));
            }
        }
        for path in directories(&forecasts)? {
            if !known.contains(
                path.file_name()
                    .and_then(|s| s.to_str())
                    .ok_or("invalid forecast identity")?,
            ) {
                return Err("unrecognized forecast directory".into());
            }
            let relative = path
                .strip_prefix(workspace)
                .map_err(|e| e.to_string())?
                .to_path_buf();
            if !objects.contains(&relative) {
                report.members.push(relative);
            }
        }
    }
    for path in directories(&workspace.join("assets/objects"))? {
        let relative = path
            .strip_prefix(workspace)
            .map_err(|e| e.to_string())?
            .to_path_buf();
        if path == forecasts {
            continue;
        }
        let id = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("invalid input object identity")?;
        if id.starts_with("input-") {
            let member: super::InputReference = super::read_draft(&path.join("object.toml"))?;
            if super::digest_file(&path.join(super::input_sets::object_filename(&member)))?
                != (member.sha256, member.size)
            {
                return Err("registered input object checksum mismatch".into());
            }
        } else if id.starts_with("imerg-") {
            super::imerg::registered_imerg_path_unlocked(workspace, id)?;
        } else {
            return Err("unrecognized registered input directory".into());
        }

        if !objects.contains(&relative) {
            report.members.push(relative);
        }
    }
    for root in &objects {
        if !workspace.join(root).is_dir() {
            return Err(format!("missing retained object {}", root.display()));
        }
    }
    report.runs.sort();
    report.protected_runs.sort();
    report.members.sort();
    for member in &report.members {
        report.reclaimable_bytes = report
            .reclaimable_bytes
            .checked_add(bytes(&workspace.join(member))?)
            .ok_or("history size overflow")?;
    }
    if apply {
        // History roots are removed first. A crash can only leave excess data.
        // Renaming into trash makes partially removed directories undiscoverable.
        let trash = workspace.join("work/.prune-trash");
        fs::create_dir_all(&trash).map_err(|e| e.to_string())?;
        let mut members = report.members.clone();
        members.sort_by_key(|p| {
            if p.starts_with("runs") {
                0
            } else if p.starts_with("assets/selections") {
                1
            } else {
                2
            }
        });
        for relative in members {
            let source = workspace.join(&relative);
            let destination = trash.join(format!(
                "{:x}",
                sha2::Sha256::digest(relative.to_string_lossy().as_bytes())
            ));
            if destination.exists() {
                if destination.is_dir() {
                    fs::remove_dir_all(&destination)
                } else {
                    fs::remove_file(&destination)
                }
                .map_err(|e| e.to_string())?;
            }
            fs::rename(&source, &destination).map_err(|e| e.to_string())?;
            super::sync_directory(source.parent().ok_or("invalid history member")?)?;
            super::sync_directory(&trash)?;
        }
        fs::remove_dir_all(trash).map_err(|e| e.to_string())?;
        report.applied = true;
    }
    Ok(report)
}

use sha2::Digest;

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn linked_managed_roots_fail_without_touching_external_data() {
        for root in [
            "runs",
            "assets/selections",
            "assets/objects",
            "assets/objects/forecasts",
            "work/.prune-trash",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let external = tempfile::tempdir().unwrap();
            fs::write(external.path().join("evidence"), b"preserve").unwrap();
            let path = dir.path().join(root);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(external.path(), &path).unwrap();
            assert!(prune_history(dir.path(), chrono::Utc::now(), true, &[]).is_err());
            assert_eq!(
                fs::read(external.path().join("evidence")).unwrap(),
                b"preserve"
            );
        }
    }
}
