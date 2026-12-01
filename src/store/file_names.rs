use std::{collections::HashSet, fs, path::Path};

/// Allocate a readable name. The caller publishes create-only and owns recovery
/// of its staged payload; this lookup alone does not reserve a directory entry.
pub(super) fn available(
    root: &Path,
    label: &str,
    extension: &str,
    reserved: &HashSet<String>,
) -> Result<String, String> {
    let label: String = label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .take(180)
        .collect();
    let label = label.trim_matches(['-', '_']);
    let label = if label.is_empty() { "input" } else { label };
    let upper = label.to_ascii_uppercase();
    let reserved_label = ["CON", "PRN", "AUX", "NUL"].contains(&upper.as_str())
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && matches!(upper.as_bytes()[3], b'1'..=b'9'));
    let label = if reserved_label {
        format!("{label}-input")
    } else {
        label.into()
    };
    let mut occupied = fs::read_dir(root)
        .map_err(|e| e.to_string())?
        .map(|entry| entry.map(|e| e.file_name().to_string_lossy().to_ascii_lowercase()))
        .collect::<Result<HashSet<_>, _>>()
        .map_err(|e| e.to_string())?;
    occupied.extend(reserved.iter().map(|name| name.to_ascii_lowercase()));
    for number in 1u64.. {
        let name = if number == 1 {
            format!("{label}.{extension}")
        } else {
            format!("{label}-{number}.{extension}")
        };
        if !occupied.contains(&name.to_ascii_lowercase()) {
            return Ok(name);
        }
    }
    Err("object filename space exhausted".into())
}

pub(super) async fn registered(
    connection: &turso::Connection,
    collection: &str,
) -> Result<HashSet<String>, String> {
    let mut rows = connection
        .query(
            "SELECT file_name FROM registered_object WHERE collection=?1
         UNION ALL SELECT object_id || '.nc' FROM observation_dataset WHERE ?1='observed'
         UNION ALL SELECT file_name FROM forecast_asset WHERE ?1='forecast'",
            [collection],
        )
        .await
        .map_err(|e| e.to_string())?;
    let mut names = HashSet::new();
    while let Some(row) = rows.next().await.map_err(|e| e.to_string())? {
        let turso::Value::Text(name) = row.get_value(0).map_err(|e| e.to_string())? else {
            return Err("invalid registered filename".into());
        };
        names.insert(name);
    }
    Ok(names)
}
