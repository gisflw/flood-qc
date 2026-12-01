use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::Read,
    path::{Component, Path, PathBuf},
};

pub(crate) const PREPARED_ENGINE: &str = if cfg!(windows) {
    "baseline/engine.exe"
} else {
    "baseline/engine"
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputReference {
    pub path: PathBuf,
    pub kind: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HotStartManifest {
    pub saved_at: chrono::NaiveDateTime,
    pub time_zone: String,
    pub scenario: String,
    pub engine_sha256: String,
    pub geometry_sha256: String,
    pub soil_sha256: String,
    pub files: Vec<InputReference>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScenarioFailure {
    pub stage: String,
    pub message: String,
    pub log_paths: Vec<PathBuf>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScenarioRecord {
    pub id: String,
    pub state: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub error: Option<ScenarioFailure>,
    pub stdout: Option<PathBuf>,
    pub stderr: Option<PathBuf>,
    pub simulation_result: Option<PathBuf>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperationManifest {
    #[serde(default)]
    pub preparation_sha256: Option<String>,
    pub state: String,
    pub recipe: super::ExecutionRecipe,
    pub inputs: Vec<InputReference>,
    pub scenarios: Vec<ScenarioRecord>,
    pub created_at: String,
    pub finished_at: Option<String>,
    pub error: Option<String>,
}

pub fn digest_file(path: &Path) -> Result<(String, u64), String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut size = 0u64;
    let mut buffer = [0; 65536];
    loop {
        let count = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
        size = size.checked_add(count as u64).ok_or("file size overflow")?;
    }
    Ok((format!("{:x}", hasher.finalize()), size))
}

fn valid_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

pub fn collect_inputs(root: &Path) -> Result<Vec<InputReference>, String> {
    collect_selected_inputs(root, &[Path::new("")])
}

pub(super) fn collect_selected_inputs(
    root: &Path,
    selected: &[&Path],
) -> Result<Vec<InputReference>, String> {
    fn visit(root: &Path, relative: &Path, output: &mut Vec<InputReference>) -> Result<(), String> {
        let mut entries = fs::read_dir(root.join(relative))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let path = relative.join(entry.file_name());
            let kind = entry.file_type().map_err(|e| e.to_string())?;
            if kind.is_symlink() {
                return Err(format!("symlink in input tree: {}", path.display()));
            }
            if kind.is_dir() {
                visit(root, &path, output)?;
            } else if kind.is_file() {
                // SQLite access guards contain no data and are recreated on open.
                if path
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().ends_with(".sqlite.lock"))
                    && root
                        .join(&path)
                        .metadata()
                        .map_err(|e| e.to_string())?
                        .len()
                        == 0
                {
                    let database =
                        PathBuf::from(root.join(&path).to_string_lossy().trim_end_matches(".lock"));
                    if database.is_file() {
                        continue;
                    }
                }
                let (sha256, size) = digest_file(&root.join(&path))?;
                output.push(InputReference {
                    kind: path
                        .components()
                        .next()
                        .ok_or("invalid path")?
                        .as_os_str()
                        .to_string_lossy()
                        .into_owned(),
                    path,
                    size,
                    sha256,
                });
            } else {
                return Err(format!("non-file in input tree: {}", path.display()));
            }
        }
        Ok(())
    }
    collect_input_roots(root, selected, visit)
}

fn collect_input_roots(
    root: &Path,
    paths: &[&Path],
    visit: fn(&Path, &Path, &mut Vec<InputReference>) -> Result<(), String>,
) -> Result<Vec<InputReference>, String> {
    let mut references = Vec::new();
    for path in paths {
        let mut current = root.to_path_buf();
        let mut missing = false;
        for component in path.components() {
            current.push(component.as_os_str());
            match fs::symlink_metadata(&current) {
                Ok(metadata) if metadata.file_type().is_symlink() => {
                    return Err("symlink in input tree".into());
                }
                Ok(metadata) if !metadata.is_dir() => return Err("invalid input directory".into()),
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    missing = true;
                    break;
                }
                Err(error) => return Err(error.to_string()),
            }
        }
        if !missing {
            visit(root, path, &mut references)?;
        }
    }
    Ok(references)
}

pub(super) fn validate_collected_inputs(
    root: &Path,
    inputs: &[InputReference],
    actual: Vec<InputReference>,
    exempt: &[&Path],
) -> Result<(), String> {
    let mut expected = std::collections::HashMap::new();
    for input in inputs {
        if expected.insert(&input.path, input).is_some() {
            return Err("invalid input reference".into());
        }
        input_file(root, input)?;
    }
    for entry in actual {
        if exempt.iter().any(|path| entry.path == *path) {
            continue;
        }
        if expected.remove(&entry.path) != Some(&entry) {
            return Err(format!(
                "input integrity mismatch or unreferenced file: {}",
                entry.path.display()
            ));
        }
    }
    if !expected.is_empty() {
        return Err("missing indexed input".into());
    }
    Ok(())
}

fn validate_complete_inputs(
    root: &Path,
    inputs: &[InputReference],
    exempt: &[&Path],
) -> Result<(), String> {
    validate_collected_inputs(root, inputs, collect_inputs(root)?, exempt)
}

pub fn verify_inputs(root: &Path, inputs: &[InputReference]) -> Result<(), String> {
    let mut paths = std::collections::HashSet::new();
    for input in inputs {
        if !paths.insert(&input.path) {
            return Err("invalid input reference".into());
        }
        let (path, _) = input_file(root, input)?;
        verify_input_contents(&path, input)?;
    }
    Ok(())
}

pub(super) fn input_file(
    root: &Path,
    input: &InputReference,
) -> Result<(PathBuf, Metadata), String> {
    if !valid_relative(&input.path)
        || input
            .path
            .components()
            .next()
            .is_none_or(|component| component.as_os_str() != input.kind.as_str())
        || input.sha256.len() != 64
        || !input
            .sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("invalid input reference".into());
    }
    let mut path = root.to_path_buf();
    let mut components = input.path.components().peekable();
    while let Some(component) = components.next() {
        path.push(component.as_os_str());
        let metadata = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if metadata.file_type().is_symlink() {
            return Err("symlink in input path".into());
        }
        if components.peek().is_none() && metadata.is_file() {
            return Ok((path, metadata));
        }
    }
    Err("input is not a regular file".into())
}

pub(super) fn verify_input_contents(path: &Path, input: &InputReference) -> Result<(), String> {
    let (hash, size) = digest_file(path)?;
    if hash != input.sha256 || size != input.size {
        return Err(format!(
            "input integrity mismatch: {}",
            input.path.display()
        ));
    }
    Ok(())
}

pub fn copy_tree(source: &Path, destination: &Path) -> Result<(), String> {
    copy_tree_inner(source, destination, true).map_err(|e| {
        format!(
            "copy {} to {}: {e}",
            source.display(),
            destination.display()
        )
    })
}

/// Copy into private staging. The caller discards the copy or syncs it before publication.
pub(crate) fn copy_staged_tree(source: &Path, destination: &Path) -> Result<(), String> {
    copy_tree_inner(source, destination, false).map_err(|e| {
        format!(
            "copy {} to {}: {e}",
            source.display(),
            destination.display()
        )
    })
}

fn copy_tree_inner(source: &Path, destination: &Path, sync: bool) -> Result<(), String> {
    let metadata = fs::symlink_metadata(source).map_err(|e| e.to_string())?;
    if metadata.file_type().is_symlink() {
        return Err(format!("symlink not permitted: {}", source.display()));
    }
    if metadata.is_dir() {
        fs::create_dir(destination).map_err(|e| e.to_string())?;
        for entry in fs::read_dir(source).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            copy_tree_inner(&entry.path(), &destination.join(entry.file_name()), sync)?;
        }
        if sync {
            sync_directory(destination)?;
        }
    } else if metadata.is_file() {
        let before = digest_file(source)?;
        let mut input = File::open(source).map_err(|e| e.to_string())?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination)
            .map_err(|e| e.to_string())?;
        std::io::copy(&mut input, &mut output).map_err(|e| e.to_string())?;
        output
            .set_permissions(metadata.permissions())
            .map_err(|e| e.to_string())?;
        if sync {
            output.sync_all().map_err(|e| e.to_string())?;
        }
        if digest_file(source)? != before || digest_file(destination)? != before {
            return Err(format!("input changed while copying: {}", source.display()));
        }
    } else {
        return Err(format!("invalid input type: {}", source.display()));
    }
    Ok(())
}

pub fn copy_working_inputs(source: &Path, destination: &Path) -> Result<(), String> {
    copy_tree(source, destination)?;
    make_working_input_writable(destination)
}

pub(crate) fn stage_working_inputs(source: &Path, destination: &Path) -> Result<(), String> {
    copy_staged_tree(source, destination)?;
    make_working_input_writable(destination)
}

fn make_working_input_writable(path: &Path) -> Result<(), String> {
    let metadata = fs::metadata(path).map_err(|e| e.to_string())?;
    let mut permissions = metadata.permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(permissions.mode() | 0o200);
    }
    #[cfg(not(unix))]
    permissions.set_readonly(false);
    fs::set_permissions(path, permissions).map_err(|e| e.to_string())?;
    if metadata.is_dir() {
        for entry in fs::read_dir(path).map_err(|e| e.to_string())? {
            make_working_input_writable(&entry.map_err(|e| e.to_string())?.path())?;
        }
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultReference {
    run_id: String,
}

fn managed_workspace(root: &Path) -> Option<&Path> {
    if root.file_name().is_some_and(|name| name == "cache")
        && root
            .parent()
            .is_some_and(|parent| parent.join(".cache.lock").is_file())
    {
        root.parent()
    } else if root
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|name| name == "work")
        && root
            .parent()
            .and_then(Path::parent)
            .is_some_and(|parent| parent.join(".cache.lock").is_file())
    {
        root.parent().and_then(Path::parent)
    } else {
        None
    }
}
pub(crate) fn read_run_identity(root: &Path) -> Result<String, String> {
    let id = if root
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|name| name == "work")
        && managed_workspace(root).is_some()
    {
        super::run_cache::run_stage_id(root)?.to_owned()
    } else {
        let reference: ResultReference = super::read_draft(&root.join("active.toml"))?;
        reference.run_id
    };
    if !super::run_cache::valid_run_id(&id) {
        return Err("invalid run reference".into());
    }
    Ok(id)
}
pub fn run_manifest_path(root: &Path) -> Result<PathBuf, String> {
    let id = read_run_identity(root)?;
    let workspace = managed_workspace(root).unwrap_or(root);
    let path = workspace.join("runs").join(format!("{id}.toml"));
    if !path.is_file() {
        return Err("missing authoritative run record".into());
    }
    Ok(path)
}
pub fn write_run_manifest(root: &Path, manifest: &OperationManifest) -> Result<(), String> {
    if manifest.state == "prepared" {
        return super::write_draft(&root.join("manifest.toml"), manifest);
    }
    let managed = managed_workspace(root);
    let workspace = managed.unwrap_or(root);
    let id = if managed.is_some() {
        if root.file_name().is_some_and(|name| name == "cache") {
            read_run_identity(root)?
        } else {
            super::run_cache::run_stage_id(root)?.to_owned()
        }
    } else {
        root.file_name()
            .and_then(|name| name.to_str())
            .filter(|id| super::run_cache::valid_run_id(id))
            .unwrap_or("standalone")
            .to_owned()
    };
    let path = workspace.join("runs").join(format!("{id}.toml"));
    let mut attempt = if path.is_file() {
        super::run_cache::read_run_attempt(&path)?
    } else {
        super::run_cache::RunAttemptManifest::new(id.clone())
    };
    attempt.state = manifest.state.clone();
    attempt.finished_at = manifest.finished_at.clone();
    attempt.error = manifest.error.clone();
    attempt.operation = Some(manifest.clone());
    super::run_cache::write_run_attempt(workspace, &attempt)?;
    if managed.is_none() {
        super::write_draft(&root.join("active.toml"), &ResultReference { run_id: id })?;
    }
    sync_directory(root)
}
pub fn read_retained_manifest(root: &Path) -> Result<OperationManifest, String> {
    let path = run_manifest_path(root)?;
    let manifest = super::run_cache::read_run_attempt(&path)?
        .operation
        .ok_or("run has no execution record")?;
    if !["completed", "failed"].contains(&manifest.state.as_str())
        || !manifest
            .scenarios
            .iter()
            .any(|scenario| scenario.state == "completed")
    {
        return Err("invalid retained run manifest".into());
    }
    Ok(manifest)
}

pub fn read_operation_manifest(root: &Path) -> Result<OperationManifest, String> {
    let manifest: OperationManifest = super::read_draft(&root.join("manifest.toml"))?;
    if manifest.state != "prepared"
        || manifest.scenarios.is_empty()
        || manifest
            .scenarios
            .iter()
            .any(|scenario| scenario.id.is_empty() || scenario.state != "pending")
    {
        return Err("invalid prepared manifest".into());
    }
    let mut scenario_ids = std::collections::HashSet::new();
    for scenario in &manifest.scenarios {
        let id = scenario.id.as_bytes();
        if scenario.started_at.is_some()
            || scenario.finished_at.is_some()
            || scenario.exit_code.is_some()
            || scenario.signal.is_some()
            || scenario.error.is_some()
            || scenario.stdout.is_some()
            || scenario.stderr.is_some()
            || scenario.simulation_result.is_some()
        {
            return Err("prepared scenario contains outcome fields".into());
        }
        if id.is_empty()
            || id.len() > 64
            || !id[0].is_ascii_alphanumeric()
            || !id
                .iter()
                .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_' || *byte == b'-')
            || !scenario_ids.insert(&scenario.id)
        {
            return Err("invalid or duplicate scenario ID".into());
        }
        let forcing = manifest
            .recipe
            .scenario_source(Path::new(""), &scenario.id)
            .join("forcing")
            .join(format!("{}.nc", scenario.id));
        if !manifest.inputs.iter().any(|input| input.path == forcing) {
            return Err("missing scenario forcing reference".into());
        }
    }
    if manifest.recipe.workspace_scenarios.is_none()
        && !manifest
            .inputs
            .iter()
            .any(|input| input.path == Path::new("request.toml"))
    {
        return Err("missing input reference: request.toml".into());
    }
    let required = Path::new(PREPARED_ENGINE);
    if !manifest.inputs.iter().any(|input| input.path == required) {
        return Err(format!("missing input reference: {}", required.display()));
    }
    validate_complete_inputs(
        root,
        &manifest.inputs,
        &[Path::new("manifest.toml"), Path::new("input-set.toml")],
    )?;
    if root.join("input-set.toml").is_file() {
        let frozen: super::InputSetManifest = super::read_draft(&root.join("input-set.toml"))?;
        let mut selected: Vec<_> = manifest
            .inputs
            .iter()
            .filter(|file| {
                super::input_sets::scientific_member(&file.path)
                    && !super::input_sets::transient_metadata(&file.path)
            })
            .cloned()
            .collect();
        for metadata in &frozen.metadata_snapshots {
            if !manifest.inputs.contains(metadata) {
                return Err("materialized metadata catalog differs from its selected index".into());
            }
        }
        let mut expected = frozen.files;
        if let Some(snapshot) = frozen.observation_snapshot {
            expected.push(snapshot);
        }
        selected.sort_by(|a, b| a.path.cmp(&b.path));
        expected.sort_by(|a, b| a.path.cmp(&b.path));
        if expected != selected
            || frozen.recipe != manifest.recipe
            || !manifest.inputs.contains(&frozen.engine)
        {
            return Err("input set disagrees with materialized preparation".into());
        }
    }
    Ok(manifest)
}

pub fn sync_directory(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    File::open(path)
        .and_then(|file| file.sync_all())
        .map_err(|e| e.to_string())?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

pub fn sync_tree(path: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if metadata.file_type().is_symlink() {
        return Err("symlink in generated tree".into());
    }
    if metadata.is_dir() {
        for entry in fs::read_dir(path).map_err(|e| e.to_string())? {
            sync_tree(&entry.map_err(|e| e.to_string())?.path())?;
        }
        return sync_directory(path);
    } else if !metadata.is_file() {
        return Err("unexpected generated file type".into());
    }
    File::open(path)
        .and_then(|file| file.sync_all())
        .map_err(|e| e.to_string())
}

pub(crate) fn finalize_cache_stage(stage: &Path, destination: &Path) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        renameat_with(CWD, stage, CWD, destination, RenameFlags::NOREPLACE)
            .map_err(|e| e.to_string())
    }
    #[cfg(windows)]
    {
        atomicwrites::move_atomic(stage, destination).map_err(|e| e.to_string())
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = (stage, destination);
        Err("atomic preparation finalization is not qualified on this platform".into())
    }
}

pub fn finalize_prepared(stage: &Path, destination: &Path) -> Result<(), String> {
    finalize_cache_stage(stage, destination)?;
    let parent = destination.parent().ok_or("destination has no parent")?;
    sync_directory(parent)
}

pub fn publish_directory<T>(
    destination: &Path,
    build: impl FnOnce(&Path) -> Result<T, String>,
) -> Result<T, String> {
    let name = destination.file_name().ok_or("destination has no name")?;
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty());
    let parent = parent
        .unwrap_or(Path::new("."))
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let destination = parent.join(name);
    if fs::symlink_metadata(&destination).is_ok() {
        return Err(format!(
            "destination already exists: {}",
            destination.display()
        ));
    }
    let stage = parent.join(format!(
        ".mgb-ops-{}-{}",
        std::process::id(),
        chrono::Utc::now().format("%Y%m%d%H%M%S%.9f")
    ));
    fs::create_dir(&stage).map_err(|e| e.to_string())?;
    let result = build(&stage).and_then(|value| {
        sync_tree(&stage)?;
        finalize_prepared(&stage, &destination)?;
        Ok(value)
    });
    if result.is_err()
        && let Err(error) = fs::remove_dir_all(&stage)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(format!(
            "{}; staging cleanup failed: {error}",
            result.err().unwrap()
        ));
    }
    result
}

#[cfg(all(test, any(target_os = "linux", windows)))]
mod tests {
    use super::finalize_prepared;
    #[test]
    fn finalization_never_replaces_existing_directory() {
        std::fs::create_dir_all("runs").unwrap();
        let root = tempfile::tempdir_in("runs").unwrap();
        let stage = root.path().join("stage");
        let destination = root.path().join("destination");
        std::fs::create_dir(&stage).unwrap();
        std::fs::create_dir(&destination).unwrap();
        assert!(finalize_prepared(&stage, &destination).is_err());
        assert!(stage.is_dir());
        assert!(destination.is_dir());
    }
}
