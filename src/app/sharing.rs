use super::{ExecutionReport, OperationControl, OperationError};
use crate::store::{
    BundleManifest, copy_member, payload_index, publish_directory, read_input_set,
    read_retained_manifest, validate_bundle, write_draft,
};
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Serialize)]
pub struct RunBundleReport {
    pub root: PathBuf,
    pub run_id: String,
    pub has_inputs: bool,
}

fn absolute_parent(path: &Path) -> Result<PathBuf, String> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    parent
        .unwrap_or(Path::new("."))
        .canonicalize()
        .map_err(|e| e.to_string())
}

fn check_detached_destination(workspace: &Path, destination: &Path) -> Result<(), String> {
    let resolved_destination = absolute_parent(destination)?.join(
        destination
            .file_name()
            .ok_or("destination needs a filename")?,
    );
    let data = workspace.canonicalize().map_err(|e| e.to_string())?;
    let resolved_data = data.canonicalize().unwrap_or_else(|_| data.clone());
    for managed in ["cache", "assets", "runs", "work", "results"] {
        let managed_path = data.join(managed);
        if resolved_destination.starts_with(resolved_data.join(managed))
            || resolved_destination.starts_with(&managed_path)
            || managed_path
                .canonicalize()
                .is_ok_and(|path| resolved_destination.starts_with(path))
        {
            return Err(
                "bundle destination is inside the managed run cache or manifest archive".into(),
            );
        }
    }
    Ok(())
}

fn checked_bundle(root: &Path) -> Result<BundleManifest, String> {
    let bundle = validate_bundle(root)?;
    if crate::store::read_run_identity(root)? != bundle.run_id {
        return Err("bundle identity differs from authoritative run".into());
    }
    let expected = Path::new("runs").join(format!("{}.toml", bundle.run_id));
    let run = read_retained_manifest(root)?;
    for file in &bundle.files {
        if file.path.starts_with("runs") && file.path != expected {
            return Err("bundle contains another authoritative run record".into());
        }
        let allowed = file.path == expected
            || file.path == Path::new("active.toml")
            || bundle.has_inputs && file.path.starts_with("inputs")
            || run
                .scenarios
                .iter()
                .any(|scenario| file.path.starts_with(Path::new(&scenario.id)));
        if !allowed {
            return Err("unexpected file in run bundle".into());
        }
        if file.path.starts_with("inputs/runs")
            || file.path == Path::new("inputs/active.toml")
            || file
                .path
                .file_name()
                .is_some_and(|name| name == "input-set.toml" || name == "recipe.toml")
        {
            return Err("bundle contains a duplicate recipe authority".into());
        }
    }
    super::read_trial(root).map_err(|error| error.to_string())?;
    if bundle.has_inputs {
        read_input_set(root)?;
    }
    Ok(bundle)
}

pub fn export_run(
    run: &Path,
    inputs: Option<&Path>,
    destination: &Path,
) -> Result<RunBundleReport, String> {
    let root = run.canonicalize().map_err(|error| error.to_string())?;
    if root.file_name().is_some_and(|name| name == "cache")
        && let Some(workspace) = root.parent()
    {
        check_detached_destination(workspace, destination)?;
        return crate::store::with_available_run(workspace, &root, true, |root| {
            let record = crate::store::run_manifest_path(root)?;
            export_directory(root, inputs.or(Some(record.as_path())), destination)
        });
    }
    export_directory(&root, inputs, destination)
}
fn export_directory(
    run: &Path,
    inputs: Option<&Path>,
    destination: &Path,
) -> Result<RunBundleReport, String> {
    let parent = absolute_parent(destination)?;
    if parent.starts_with(run.canonicalize().map_err(|error| error.to_string())?) {
        return Err("bundle destination is inside its source run".into());
    }
    let id = crate::store::read_run_identity(run)?;
    let manifest = read_retained_manifest(run)?;
    if let Some(inputs) = inputs {
        let selected = read_input_set(inputs)?;
        if selected.id != id {
            return Err("inputs belong to a different experiment".into());
        }
        crate::store::validate_run_inputs(&manifest, &selected)?;
    }
    publish_directory(destination, |stage| {
        let mut attempt = crate::store::read_run_attempt(&crate::store::run_manifest_path(run)?)?;
        for scenario in &manifest.scenarios {
            if !super::series::valid_id(&scenario.id) {
                return Err("invalid scenario identity".into());
            }
            if scenario.state == "completed" {
                copy_member(run, Path::new(&scenario.id), stage)?;
            }
        }
        if let Some(inputs) = inputs {
            let target = stage.join("inputs");
            crate::store::save_input_set(inputs, &target)?;
            let exported =
                crate::store::read_run_attempt(&target.join("runs").join(format!("{id}.toml")))?;
            let original = attempt.operation.as_mut().ok_or("run has no recipe")?;
            let portable = exported.operation.ok_or("export has no recipe")?;
            original.inputs = portable.inputs;
            original.recipe.registered_inputs.clear();
            fs::remove_dir_all(target.join("runs")).map_err(|error| error.to_string())?;
            fs::remove_file(target.join("active.toml")).map_err(|error| error.to_string())?;
        }
        crate::store::write_run_attempt(stage, &attempt)?;
        #[derive(Serialize)]
        struct Active {
            run_id: String,
        }
        write_draft(&stage.join("active.toml"), &Active { run_id: id.clone() })?;
        let bundle = BundleManifest {
            run_id: id.clone(),
            has_inputs: inputs.is_some(),
            files: payload_index(stage)?,
        };
        write_draft(&stage.join("bundle.toml"), &bundle)?;
        checked_bundle(stage)?;
        Ok(RunBundleReport {
            root: destination.into(),
            run_id: id.clone(),
            has_inputs: inputs.is_some(),
        })
    })
}

pub fn import_run(workspace: &Path, source: &Path) -> Result<RunBundleReport, String> {
    let bundle = checked_bundle(source)?;
    let root = workspace
        .canonicalize()
        .map_err(|error| error.to_string())?
        .join("saved-runs");
    fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    import_run_to(workspace, source, &root.join(&bundle.run_id))
}
pub fn import_run_to(
    workspace: &Path,
    source: &Path,
    destination: &Path,
) -> Result<RunBundleReport, String> {
    let bundle = checked_bundle(source)?;
    check_detached_destination(workspace, destination)?;
    if absolute_parent(destination)?
        .starts_with(source.canonicalize().map_err(|error| error.to_string())?)
    {
        return Err("import destination is inside its source bundle".into());
    }
    publish_directory(destination, |stage| {
        for file in bundle
            .files
            .iter()
            .map(|file| file.path.as_path())
            .chain([Path::new("bundle.toml")])
        {
            copy_member(source, file, stage)?;
        }
        let copied = checked_bundle(stage)?;
        if copied.files != bundle.files
            || copied.run_id != bundle.run_id
            || copied.has_inputs != bundle.has_inputs
        {
            return Err("bundle changed while copying".into());
        }
        Ok(RunBundleReport {
            root: destination.into(),
            run_id: bundle.run_id.clone(),
            has_inputs: bundle.has_inputs,
        })
    })
}
pub fn regenerate_run(
    workspace: &Path,
    bundle: &Path,
    engine: &Path,
    control: &OperationControl,
) -> Result<ExecutionReport, OperationError> {
    control.check()?;
    let fail = |message| OperationError::Store {
        run_root: bundle.into(),
        message,
    };
    let metadata = checked_bundle(bundle).map_err(fail)?;
    if !metadata.has_inputs {
        return Err(fail(
            "bundle contains results only; scientific inputs are required".into(),
        ));
    }
    super::execute_input_set(workspace, bundle, engine, control)
}
