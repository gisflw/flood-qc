use super::{GridSeries, digest_file, read_grid_series};
use chrono::{Duration, Timelike};
use std::path::{Path, PathBuf};

fn valid(id: &str) -> bool {
    id.starts_with("imerg-")
        && id.len() <= 128
        && id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}
fn validate_day(series: &GridSeries) -> Result<chrono::NaiveDate, String> {
    series.validate().map_err(|e| e.to_string())?;
    let zone: chrono_tz::Tz = series
        .timeline
        .time_zone
        .parse()
        .map_err(|e: chrono_tz::ParseError| e.to_string())?;
    if zone != chrono_tz::UTC {
        return Err("IMERG registrations require UTC interval labels".into());
    }
    if series.timeline.bounds.len() != 24 {
        return Err("register a complete 24-hour regional UTC day".into());
    }
    let start = series.timeline.bounds[0].start;
    if start.time().num_seconds_from_midnight() != 0 {
        return Err("IMERG day must begin at UTC midnight".into());
    }
    for (index, bound) in series.timeline.bounds.iter().enumerate() {
        if bound.start != start + Duration::hours(index as i64)
            || bound.end != start + Duration::hours(index as i64 + 1)
        {
            return Err("IMERG day has missing or irregular hourly intervals".into());
        }
    }
    if series
        .provenance
        .processing
        .get("product")
        .and_then(|v| v.as_str())
        .is_none_or(|v| !v.starts_with("GPM_3IMERG"))
    {
        return Err("missing IMERG product provenance".into());
    }
    if series
        .values
        .iter()
        .zip(&series.valid)
        .any(|(v, ok)| *ok && *v < 0.)
    {
        return Err("negative IMERG precipitation".into());
    }
    Ok(start.date())
}
pub fn register_imerg_day(workspace: &Path, source: &Path) -> Result<String, String> {
    let (sha256, byte_length) = digest_file(source)?;
    register_imerg_day_with_sources(
        workspace,
        source,
        vec![super::DatasetSource {
            provider: "canonical_import".into(),
            source_id: source
                .file_name()
                .ok_or("missing import filename")?
                .to_string_lossy()
                .into_owned(),
            sha256,
            byte_length,
            request_start: None,
            request_end: None,
        }],
    )
}
pub(crate) fn register_imerg_day_with_sources(
    workspace: &Path,
    source: &Path,
    sources: Vec<super::DatasetSource>,
) -> Result<String, String> {
    let series = read_grid_series(source).map_err(|e| e.to_string())?;
    let utc_day = validate_day(&series)?;
    let product = series.provenance.processing["product"]
        .as_str()
        .ok_or("missing product")?;
    let label = product
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>();
    let label = format!("imerg-{label}-{}", utc_day.format("%Y%m%d"));
    if sources.iter().any(|s| s.provider == "nasa") {
        let start = series.timeline.bounds[0].start.and_utc();
        if product != "GPM_3IMERGHHE.07"
            || sources.len() != 48
            || sources
                .iter()
                .map(|s| &s.source_id)
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                != 48
        {
            return Err("IMERG Early V07 day requires 48 distinct half-hour sources".into());
        }
        for (index, source) in sources.iter().enumerate() {
            let at = start + chrono::Duration::minutes(index as i64 * 30);
            let from = source
                .request_start
                .as_deref()
                .ok_or("missing IMERG source start")?
                .parse::<chrono::DateTime<chrono::Utc>>()
                .map_err(|e| e.to_string())?;
            let to = source
                .request_end
                .as_deref()
                .ok_or("missing IMERG source end")?
                .parse::<chrono::DateTime<chrono::Utc>>()
                .map_err(|e| e.to_string())?;
            if from != at || to != at + chrono::Duration::minutes(30) || source.provider != "nasa" {
                return Err("IMERG source intervals disagree with day".into());
            }
        }
    }
    let object = super::file_catalog::register_revision(
        workspace,
        source,
        "observed",
        &label,
        "nc",
        super::DatasetMetadata {
            kind: "imerg_day".into(),
            provider: Some("nasa".into()),
            variable: Some("precipitation".into()),
            units: Some("mm".into()),
            operation_timezone: Some("UTC".into()),
            first_at: Some(series.timeline.bounds[0].start.to_string()),
            last_at: Some(
                series
                    .timeline
                    .bounds
                    .last()
                    .ok_or("empty IMERG day")?
                    .end
                    .to_string(),
            ),
            sources,
        },
    )?;
    Ok(object.object_id)
}
pub fn registered_imerg_path(workspace: &Path, id: &str) -> Result<PathBuf, String> {
    let _guard = super::file_catalog::guard(workspace, false)?;
    registered_imerg_path_unlocked(workspace, id)
}
pub(super) fn registered_imerg_path_unlocked(
    workspace: &Path,
    id: &str,
) -> Result<PathBuf, String> {
    if !valid(id) {
        return Err("invalid IMERG object ID".into());
    }
    let object = super::file_catalog::object(workspace, id)?;
    if object.collection != "observed" || object.metadata.kind != "imerg_day" {
        return Err("object is not an IMERG day".into());
    }
    let path = workspace.join(object.file.path);
    validate_day(&read_grid_series(&path).map_err(|e| e.to_string())?)?;
    Ok(path)
}
pub fn registered_imerg(workspace: &Path, id: &str) -> Result<GridSeries, String> {
    read_grid_series(&registered_imerg_path(workspace, id)?).map_err(|e| e.to_string())
}
pub fn registered_imerg_choices(workspace: &Path) -> Result<Vec<String>, String> {
    if !workspace.join("assets/registry.sqlite").is_file() {
        return Ok(Vec::new());
    }
    let _guard = super::file_catalog::guard(workspace, false)?;
    let mut choices = Vec::new();
    for object in super::file_catalog::objects(workspace)? {
        if object.metadata.kind == "imerg_day" {
            registered_imerg_path_unlocked(workspace, &object.object_id)?;
            choices.push(object.object_id);
        }
    }
    choices.sort();
    Ok(choices)
}
