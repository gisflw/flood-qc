use serde::{Deserialize, Serialize};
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

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PruneMember {
    path: PathBuf,
    sha256: String,
    size: u64,
    model: Option<String>,
    forecast: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PruneIntent {
    members: Vec<PruneMember>,
}
fn prune_boundary(_phase: &str) {
    #[cfg(test)]
    if std::env::var("MGB_TEST_PRUNE_CRASH_AT").as_deref() == Ok(_phase) {
        std::process::exit(79);
    }
}

fn finish_prune(
    workspace: &Path,
    catalog: &super::ForecastCatalog,
    intent: &PruneIntent,
) -> Result<(), String> {
    let trash = workspace.join("work/.prune-trash");
    fs::create_dir_all(&trash).map_err(|e| e.to_string())?;
    super::sync_directory(&workspace.join("work"))?;
    prune_boundary("trash_created");
    for (index, member) in intent.members.iter().enumerate() {
        if member
            .path
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
            || !(member.path.starts_with("runs")
                || member.path.starts_with("assets/objects/model")
                || member.path.starts_with("assets/objects/forecast"))
        {
            return Err("invalid pruning recovery member".into());
        }
        let source = workspace.join(&member.path);
        let removed = trash.join(index.to_string());
        if source.exists() && super::digest_file(&source)? != (member.sha256.clone(), member.size) {
            return Err("pruning member changed after admission".into());
        }
        if removed.exists() && super::digest_file(&removed)? != (member.sha256.clone(), member.size)
        {
            return Err("pruning recovery payload disagrees".into());
        }
        if let Some(id) = &member.model {
            super::file_catalog::remove_catalog_entry(workspace, id)?;
        }
        if let Some(id) = &member.forecast {
            catalog
                .remove_catalog_entry(id)
                .map_err(|e| e.to_string())?;
        }
        prune_boundary("catalog_deleted");
        if source.exists() {
            if removed.exists() {
                return Err("duplicate pruning recovery payload".into());
            }
            fs::rename(&source, &removed).map_err(|e| e.to_string())?;
            super::sync_directory(source.parent().ok_or("missing pruning parent")?)?;
            super::sync_directory(&trash)?;
            prune_boundary("member_moved");
        }
    }
    fs::remove_dir_all(&trash).map_err(|e| e.to_string())?;
    super::sync_directory(&workspace.join("work"))?;
    prune_boundary("trash_removed");
    fs::remove_file(workspace.join("work/.prune-publication.toml")).map_err(|e| e.to_string())?;
    prune_boundary("journal_removed");
    super::sync_directory(&workspace.join("work"))
}
/// Resume an explicitly admitted deletion. The caller owns operation admission.
pub(crate) fn recover_history(workspace: &Path) -> Result<(), String> {
    let journal = workspace.join("work/.prune-publication.toml");
    if !journal.try_exists().map_err(|e| e.to_string())? {
        return Ok(());
    }
    validate_roots(workspace)?;
    let _cache = super::run_cache::lock_cache_exclusive(workspace)?;
    let _objects = super::file_catalog::guard(workspace, true)?;
    let catalog =
        super::ForecastCatalog::open_read_only(workspace, Path::new("assets/registry.sqlite"))
            .map_err(|e| e.to_string())?;
    let _forecasts = catalog.access_lock(true).map_err(|e| e.to_string())?;
    let intent: PruneIntent = super::read_draft(&journal)?;
    finish_prune(workspace, &catalog, &intent)
}
pub(super) fn validate_roots(workspace: &Path) -> Result<(), String> {
    for name in [
        "cache",
        "work/.cache-previous",
        "results",
        "runs",
        "work",
        "work/.prune-trash",
        "assets",
        "assets/objects",
        "assets/objects/forecast",
        "assets/objects/observed",
        "assets/objects/model",
    ] {
        match fs::symlink_metadata(workspace.join(name)) {
            Ok(meta) if meta.is_dir() && !meta.is_symlink() => (),
            Ok(_) => return Err(format!("invalid managed directory {name}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.to_string()),
        }
    }
    for name in [
        ".cache.lock",
        ".operation.lock",
        "cache/active.toml",
        "work/.cache-publication.toml",
        "work/.prune-publication.toml",
        "results/access.lock",
        "assets/objects/access.lock",
        "assets/.objects.lock",
        "assets/registry.forecast.lock",
        "assets/.object-publication.toml",
        "assets/registry.forecast-publication.toml",
        "results/active.toml",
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

fn validate_observations(workspace: &Path, recipe: &super::ExecutionRecipe) -> Result<(), String> {
    for child in recipe.scenario_inputs.values() {
        validate_observations(workspace, child)?;
    }
    if recipe.observation_registry_id.is_none() && !recipe.scenario_inputs.is_empty() {
        return Ok(());
    }
    if matches!(
        recipe.document.observed.historical_rainfall,
        super::HistoricalRainfall::ChuaStations { .. }
    ) {
        return Ok(());
    }
    let observations = super::ObservationStore::open_revision(
        &workspace.join("assets/registry.sqlite"),
        recipe
            .document
            .observed
            .revision
            .ok_or("retained observations have no revision")?,
    )
    .map_err(|e| e.to_string())?;
    if Some(observations.registry_id().map_err(|e| e.to_string())?)
        != recipe.observation_registry_id
    {
        return Err("retained observation registry is unavailable".into());
    }
    let start = recipe
        .document
        .historical_first_end
        .parse::<chrono::NaiveDateTime>()
        .map_err(|e| e.to_string())?;
    let end = recipe
        .document
        .historical_last_end
        .parse::<chrono::NaiveDateTime>()
        .map_err(|e| e.to_string())?;
    let mut bounds = Vec::new();
    let mut at = start;
    while at <= end {
        bounds.push(super::TimeInterval {
            start: at - chrono::Duration::hours(1),
            end: at,
        });
        at += chrono::Duration::hours(1);
    }
    let selection = super::ObservationSelection {
        provider_codes: Vec::new(),
        station_ids: recipe
            .selected_stations
            .iter()
            .map(|s| s.station_id.clone())
            .collect(),
    };
    if !selection.station_ids.is_empty() {
        observations
            .read_selection_with_stations(
                &selection,
                &super::IntervalAxis {
                    time_zone: recipe.document.time_zone.clone(),
                    bounds,
                },
                &[],
                &recipe.selected_station_ids,
            )
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The caller owns the operation lock; readers retire before any scientific input is reclaimed.
pub(crate) fn prune_history(
    workspace: &Path,
    before: chrono::DateTime<chrono::Utc>,
    apply: bool,
    configured_imerg: &[String],
) -> Result<HistoryPruneReport, String> {
    validate_roots(workspace)?;
    super::recover_run_cache(workspace)?;
    if !workspace.join("assets/registry.sqlite").is_file() {
        if !configured_imerg.is_empty()
            || workspace
                .join("runs")
                .read_dir()
                .is_ok_and(|mut e| e.next().is_some())
        {
            return Err("history refers to a missing scientific registry".into());
        }
        return Ok(HistoryPruneReport {
            before: before.to_rfc3339(),
            applied: apply,
            runs: Vec::new(),
            protected_runs: Vec::new(),
            members: Vec::new(),
            reclaimable_bytes: 0,
        });
    }
    let _cache = super::run_cache::lock_cache_exclusive(workspace)?;
    fs::create_dir_all(workspace.join("assets/objects")).map_err(|error| error.to_string())?;
    let _objects = super::file_catalog::guard(workspace, true)?;
    super::file_catalog::recover(workspace)?;
    let catalog =
        super::ForecastCatalog::open_read_only(workspace, Path::new("assets/registry.sqlite"))
            .map_err(|error| error.to_string())?;
    let _forecasts = catalog
        .access_lock(true)
        .map_err(|error| error.to_string())?;
    catalog
        .recover_install()
        .map_err(|error| error.to_string())?;
    let active = super::run_cache::pointer_identity_unlocked(workspace)?;
    let mut report = HistoryPruneReport {
        before: before.to_rfc3339(),
        applied: false,
        runs: Vec::new(),
        protected_runs: Vec::new(),
        members: Vec::new(),
        reclaimable_bytes: 0,
    };
    if let Some(id) = &active {
        let record =
            super::run_cache::read_run_attempt(&workspace.join("runs").join(format!("{id}.toml")))?;
        if record.state != "completed" || record.operation.is_none() {
            return Err("active experiment has no completed scientific recipe".into());
        }
    }
    let mut pinned = BTreeSet::new();
    for id in configured_imerg {
        pinned.insert(
            super::imerg::registered_imerg_path_unlocked(workspace, id)?
                .strip_prefix(workspace)
                .map_err(|error| error.to_string())?
                .to_path_buf(),
        );
    }
    let runs = workspace.join("runs");
    if runs.exists() {
        for entry in fs::read_dir(&runs).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            if entry
                .file_type()
                .map_err(|error| error.to_string())?
                .is_symlink()
            {
                return Err("symlink in run history".into());
            }
            let path = entry.path();
            if path.extension().is_none_or(|extension| extension != "toml") {
                continue;
            }
            let attempt = super::run_cache::read_run_attempt(&path)?;
            let created = chrono::DateTime::parse_from_rfc3339(&attempt.created_at)
                .map_err(|error| error.to_string())?
                .to_utc();
            let replay_root =
                attempt.retained || active.as_deref() == Some(attempt.attempt_id.as_str());
            if replay_root {
                let operation = attempt
                    .operation
                    .as_ref()
                    .ok_or("retained experiment has no recipe")?;
                if operation.recipe.registered_inputs.len() != operation.inputs.len()
                    || operation
                        .recipe
                        .registered_inputs
                        .iter()
                        .map(|s| &s.path)
                        .collect::<BTreeSet<_>>()
                        != operation
                            .inputs
                            .iter()
                            .map(|s| &s.path)
                            .collect::<BTreeSet<_>>()
                    || operation
                        .inputs
                        .iter()
                        .map(|s| &s.path)
                        .collect::<BTreeSet<_>>()
                        .len()
                        != operation.inputs.len()
                {
                    return Err("retained experiment has incomplete immutable inputs".into());
                }
                for file in &operation.inputs {
                    let selected = operation
                        .recipe
                        .registered_inputs
                        .iter()
                        .find(|input| input.path == file.path)
                        .ok_or("retained input has no registered object")?;
                    if !["model", "forecast", "observed"].contains(&selected.object.as_str()) {
                        return Err("invalid retained object collection".into());
                    }
                    let member = selected
                        .member
                        .as_ref()
                        .ok_or("missing retained object member")?;
                    if member.components().count() != 1
                        || member
                            .components()
                            .any(|part| !matches!(part, Component::Normal(_)))
                    {
                        return Err("invalid retained object filename".into());
                    }
                    let relative = Path::new("assets/objects")
                        .join(&selected.object)
                        .join(member);
                    if super::digest_file(&workspace.join(&relative))?
                        != (file.sha256.clone(), file.size)
                    {
                        return Err("retained input failed integrity verification".into());
                    }
                    pinned.insert(relative);
                }
                validate_observations(workspace, &operation.recipe)?;
            }
            if replay_root
                || created >= before
                || matches!(attempt.state.as_str(), "preparing" | "running")
            {
                report.protected_runs.push(attempt.attempt_id);
            } else {
                report.runs.push(attempt.attempt_id);
                report.members.push(
                    path.strip_prefix(workspace)
                        .map_err(|error| error.to_string())?
                        .to_path_buf(),
                );
            }
        }
    }
    let entries = super::file_catalog::objects(workspace)?;
    let mut registered = BTreeSet::new();
    let mut remove_model = BTreeMap::new();
    for object in entries {
        registered.insert(object.file.path.clone());
        if super::digest_file(&workspace.join(&object.file.path))?
            != (object.file.sha256, object.file.size)
        {
            return Err("registered object failed integrity verification".into());
        }
        let created = chrono::DateTime::parse_from_rfc3339(&object.registered_at)
            .map_err(|error| error.to_string())?
            .to_utc();
        if object.collection == "model" && created < before && !pinned.contains(&object.file.path) {
            remove_model.insert(object.file.path.clone(), object.object_id);
            report.members.push(object.file.path);
        }
    }
    let mut remove_forecast = BTreeMap::new();
    for choice in catalog
        .asset_choices_unlocked()
        .map_err(|error| error.to_string())?
    {
        catalog
            .check_native_available_unlocked(&choice.asset_id)
            .map_err(|error| error.to_string())?;
        let relative = catalog
            .native_path_unlocked(&choice.asset_id)
            .map_err(|e| e.to_string())?;
        registered.insert(relative.clone());
        let created = chrono::DateTime::parse_from_rfc3339(&choice.registered_at)
            .map_err(|error| error.to_string())?
            .to_utc();
        if created < before && !pinned.contains(&relative) {
            remove_forecast.insert(relative.clone(), choice.asset_id);
            report.members.push(relative);
        }
    }
    for category in ["model", "forecast"] {
        let root = workspace.join("assets/objects").join(category);
        if !root.exists() {
            continue;
        }
        for entry in fs::read_dir(&root).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            if !entry
                .file_type()
                .map_err(|error| error.to_string())?
                .is_file()
            {
                return Err("unexpected entry in flat object collection".into());
            }
            let relative = entry
                .path()
                .strip_prefix(workspace)
                .map_err(|error| error.to_string())?
                .to_path_buf();
            if !registered.contains(&relative) && !pinned.contains(&relative) {
                report.members.push(relative);
            }
        }
    }
    for reference in &pinned {
        if !registered.contains(reference) {
            return Err(format!(
                "retained object is not cataloged: {}",
                reference.display()
            ));
        }
    }
    report.runs.sort();
    report.protected_runs.sort();
    report.members.sort();
    report.members.dedup();
    for member in &report.members {
        report.reclaimable_bytes = report
            .reclaimable_bytes
            .checked_add(bytes(&workspace.join(member))?)
            .ok_or("history size overflow")?;
    }
    if apply {
        report
            .members
            .sort_by_key(|member| usize::from(!member.starts_with("runs")));
        let intent = PruneIntent {
            members: report
                .members
                .iter()
                .map(|path| {
                    let (sha256, size) = super::digest_file(&workspace.join(path))?;
                    Ok(PruneMember {
                        path: path.clone(),
                        sha256,
                        size,
                        model: remove_model.get(path).cloned(),
                        forecast: remove_forecast.get(path).cloned(),
                    })
                })
                .collect::<Result<Vec<_>, String>>()?,
        };
        fs::create_dir_all(workspace.join("work")).map_err(|e| e.to_string())?;
        super::write_draft(&workspace.join("work/.prune-publication.toml"), &intent)?;
        super::sync_directory(&workspace.join("work"))?;
        prune_boundary("intent");
        finish_prune(workspace, &catalog, &intent)?;
        report.applied = true;
    }
    Ok(report)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn prune_crash_child() {
        let Ok(workspace) = std::env::var("MGB_TEST_PRUNE_WORKSPACE") else {
            return;
        };
        let workspace = Path::new(&workspace);
        if std::env::var("MGB_TEST_PRUNE_ACTION").as_deref() == Ok("recover") {
            recover_history(workspace).unwrap();
        } else {
            prune_history(
                workspace,
                "2100-01-01T00:00:00Z".parse().unwrap(),
                true,
                &[],
            )
            .unwrap();
        }
        panic!("prune fault boundary did not exit");
    }
    #[test]
    fn admitted_pruning_recovers_each_boundary_and_interrupted_recovery() {
        for phase in [
            "intent",
            "trash_created",
            "catalog_deleted",
            "member_moved",
            "trash_removed",
            "journal_removed",
        ] {
            fs::create_dir_all("runs").unwrap();
            let directory = tempfile::tempdir_in("runs").unwrap();
            let workspace = directory.path();
            fs::create_dir(workspace.join("assets")).unwrap();
            super::super::ObservationStore::create(
                &workspace.join("assets/registry.sqlite"),
                "UTC",
            )
            .unwrap();
            for id in ["first", "second"] {
                let source = workspace.join(id);
                fs::write(&source, id).unwrap();
                super::super::file_catalog::register(
                    workspace,
                    &source,
                    "model",
                    id,
                    "dat",
                    super::super::DatasetMetadata {
                        kind: "model_input".into(),
                        provider: None,
                        variable: None,
                        units: None,
                        operation_timezone: None,
                        first_at: None,
                        last_at: None,
                        sources: Vec::new(),
                    },
                )
                .unwrap();
            }
            let run_child = |action: &str, boundary: &str| {
                std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "store::history::tests::prune_crash_child"])
                    .env("MGB_TEST_PRUNE_WORKSPACE", workspace)
                    .env("MGB_TEST_PRUNE_ACTION", action)
                    .env("MGB_TEST_PRUNE_CRASH_AT", boundary)
                    .status()
                    .unwrap()
            };
            assert_eq!(run_child("prune", phase).code(), Some(79));
            if workspace.join("work/.prune-publication.toml").is_file() {
                assert_eq!(run_child("recover", "catalog_deleted").code(), Some(79));
            }
            recover_history(workspace).unwrap();
            recover_history(workspace).unwrap();
            assert!(
                super::super::file_catalog::objects(workspace)
                    .unwrap()
                    .is_empty()
            );
            assert!(!workspace.join("assets/objects/model/first.dat").exists());
            assert!(!workspace.join("assets/objects/model/second.dat").exists());
            assert_eq!(
                fs::read_to_string(workspace.join("first")).unwrap(),
                "first"
            );
            assert_eq!(
                fs::read_to_string(workspace.join("second")).unwrap(),
                "second"
            );
            assert!(!workspace.join("work/.prune-publication.toml").exists());
            assert!(!workspace.join("work/.prune-trash").exists());
        }
    }
    #[test]
    fn linked_managed_roots_fail_without_touching_external_data() {
        for root in [
            "cache",
            "runs",
            "assets/objects",
            "assets/objects/forecast",
            "assets/objects/model",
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
