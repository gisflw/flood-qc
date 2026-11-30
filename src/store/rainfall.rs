use super::{TimeInterval, read_retained_manifest, read_run_identity, with_active_run};
use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, Metadata},
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RainfallCacheInfo {
    pub generation: String,
    pub reference: NaiveDateTime,
    pub time_zone: String,
    pub coverage: TimeInterval,
    pub scenarios: Vec<String>,
    pub(crate) zero_scenarios: Vec<String>,
}

fn info(root: &Path) -> Result<RainfallCacheInfo, String> {
    let run = read_retained_manifest(root)?;
    let doc = &run.recipe.document;
    let parse = |label: &str| {
        label
            .parse::<NaiveDateTime>()
            .map_err(|error| error.to_string())
    };
    Ok(RainfallCacheInfo {
        generation: read_run_identity(root)?,
        reference: parse(&doc.reference_time)?,
        time_zone: doc.time_zone.clone(),
        coverage: TimeInterval {
            start: parse(&doc.historical_first_end)?
                .checked_sub_signed(chrono::Duration::hours(1))
                .ok_or("rainfall interval overflow")?,
            end: parse(
                doc.forecast_last_end
                    .as_deref()
                    .unwrap_or(&doc.historical_last_end),
            )?,
        },
        scenarios: run
            .scenarios
            .iter()
            .filter(|scenario| scenario.state == "completed")
            .map(|scenario| scenario.id.clone())
            .collect(),
        zero_scenarios: doc
            .scenarios
            .iter()
            .filter(|scenario| {
                scenario.asset_id.is_none() && scenario.base.is_none() && scenario.edits.is_empty()
            })
            .map(|scenario| scenario.id.clone())
            .collect(),
    })
}

pub(crate) fn rainfall_cache_info(workspace: &Path) -> Result<Option<RainfallCacheInfo>, String> {
    with_active_run(workspace, info)
}

pub(crate) fn read_rainfall_cache<T>(
    workspace: &Path,
    read: impl FnOnce(&RainfallCacheInfo, &RainfallCacheFiles<'_>) -> Result<T, String>,
) -> Result<Option<T>, String> {
    with_active_run(workspace, |root| {
        read(&info(root)?, &RainfallCacheFiles { root })
    })
}

pub(crate) struct RainfallCacheFiles<'a> {
    root: &'a Path,
}
pub(crate) struct DecodedRainfallFile<T> {
    path: PathBuf,
    version: Option<FileVersion>,
    value: T,
}

impl RainfallCacheFiles<'_> {
    pub(crate) fn decode<'a, T>(
        &self,
        relative: &Path,
        cached: &'a mut Option<DecodedRainfallFile<T>>,
        decode: impl FnOnce(&Path) -> Result<T, String>,
    ) -> Result<&'a T, String> {
        if relative.as_os_str().is_empty()
            || relative
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err("invalid rainfall member path".into());
        }
        let mut path = self.root.to_path_buf();
        for component in relative.components() {
            path.push(component);
            if fs::symlink_metadata(&path)
                .map_err(|error| error.to_string())?
                .is_symlink()
            {
                return Err("symlink in rainfall product".into());
            }
        }
        let metadata = fs::metadata(&path).map_err(|error| error.to_string())?;
        if !metadata.is_file() {
            return Err("rainfall member must be a file".into());
        }
        let version = FileVersion::read(&metadata);
        let previous = cached.take().filter(|previous| {
            previous.path == path && version.is_some() && previous.version == version
        });
        let value = match previous {
            Some(previous) => previous.value,
            None => decode(&path)?,
        };
        if version.is_some()
            && FileVersion::read(&fs::metadata(&path).map_err(|error| error.to_string())?)
                != version
        {
            return Err("rainfall member changed while reading".into());
        }
        Ok(&cached
            .insert(DecodedRainfallFile {
                path,
                version,
                value,
            })
            .value)
    }
}

#[derive(PartialEq, Eq)]
struct FileVersion {
    device: u64,
    inode: u64,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl FileVersion {
    #[cfg(unix)]
    fn read(metadata: &Metadata) -> Option<Self> {
        use std::os::unix::fs::MetadataExt;
        Some(Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            size: metadata.len(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        })
    }

    #[cfg(not(unix))]
    fn read(_metadata: &Metadata) -> Option<Self> {
        // With no inode/change-time fingerprint, verify the expected digest on reuse.
        None
    }
}
