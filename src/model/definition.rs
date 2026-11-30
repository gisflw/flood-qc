use serde::Deserialize;
use std::{collections::BTreeSet, path::Path, sync::OnceLock};

/// File roles belong to a qualified engine version, never to workspace setup.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EngineDefinition {
    pub id: String,
    pub controls: String,
    pub geometry: String,
    pub geometry_aliases: Vec<String>,
    pub soil: String,
    pub vegetation: String,
    pub floodplain: String,
    pub connectivity: String,
    pub azimuth: String,
    pub climatology: String,
    pub rain_correction: String,
    pub rating_curves: String,
    pub rainfall: String,
    pub observed_flow: String,
    pub reservoir_flow: String,
    pub wind: String,
    pub state_request: String,
    pub startup_controls: String,
    pub flow: String,
    pub level: String,
    pub depth: String,
    pub state_metadata: String,
    pub state_tables: [String; 5],
}

impl EngineDefinition {
    pub fn required_inputs(&self) -> [&str; 10] {
        [
            &self.controls,
            &self.geometry,
            &self.soil,
            &self.vegetation,
            &self.floodplain,
            &self.connectivity,
            &self.azimuth,
            &self.climatology,
            &self.rain_correction,
            &self.rating_curves,
        ]
    }
    pub fn captured_inputs(&self) -> Vec<&str> {
        let mut names = self.required_inputs().to_vec();
        names.extend([
            self.observed_flow.as_str(),
            &self.reservoir_flow,
            &self.wind,
        ]);
        names
    }
    fn parse(text: &str) -> Result<Self, String> {
        let value: Self = toml::from_str(text).map_err(|e| e.to_string())?;
        let mut names = value.captured_inputs();
        names.extend(value.geometry_aliases.iter().map(String::as_str));
        names.extend([
            value.rainfall.as_str(),
            &value.state_request,
            &value.startup_controls,
            &value.flow,
            &value.level,
            &value.depth,
            &value.state_metadata,
        ]);
        names.extend(value.state_tables.iter().map(String::as_str));
        let mut unique = BTreeSet::new();
        for name in names {
            if name.is_empty()
                || Path::new(name).file_name().is_none_or(|n| n != name)
                || name.contains(['/', '\\'])
                || !unique.insert(name)
            {
                return Err("invalid or repeated engine filename".into());
            }
        }
        Ok(value)
    }
}

pub(crate) fn definition(id: &str) -> Result<&'static EngineDefinition, String> {
    static REGIONAL: OnceLock<EngineDefinition> = OnceLock::new();
    let value = REGIONAL.get_or_init(|| {
        EngineDefinition::parse(include_str!("../../assets/engines/regional-rsh.toml"))
            .expect("bundled engine definition")
    });
    if id == value.id {
        Ok(value)
    } else {
        Err(format!("unsupported engine definition {id}"))
    }
}

pub(crate) fn regional() -> &'static EngineDefinition {
    definition("regional-rsh").expect("bundled regional engine")
}

pub(crate) fn stage_baseline(
    files: &EngineDefinition,
    source: &Path,
    geometry: &Path,
    target: &Path,
) -> Result<(), String> {
    std::fs::create_dir_all(target).map_err(|e| e.to_string())?;
    for name in files.captured_inputs() {
        if name == files.geometry {
            continue;
        }
        let path = source.join(name);
        if files.required_inputs().contains(&name) || path.is_file() {
            crate::store::copy_staged_tree(&path, &target.join(name))?;
        }
    }
    crate::store::copy_staged_tree(geometry, &target.join(&files.geometry))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_roles_are_version_data_and_reject_ambiguous_paths() {
        let text = include_str!("../../assets/engines/regional-rsh.toml");
        let other = text
            .replace("Cell.hig", "geometry.dat")
            .replace("YTUDO.MGB", "level.bin");
        let parsed = EngineDefinition::parse(&other).unwrap();
        assert_eq!(parsed.geometry, "geometry.dat");
        assert_eq!(parsed.level, "level.bin");
        assert!(parsed.required_inputs().contains(&"geometry.dat"));
        assert!(EngineDefinition::parse(&text.replace("Cell.hig", "../escape")).is_err());
        assert!(EngineDefinition::parse(&text.replace("Cell.hig", "PARHIG.hig")).is_err());
        assert!(definition("unknown").is_err());
    }
}
