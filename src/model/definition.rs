use super::configuration::Configuration;
use serde::Deserialize;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// Protocol roles are tool-owned. Conditional and nested inputs are resolved from controls.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EngineDefinition {
    pub id: String,
    pub source_commit: String,
    pub controls: String,
    pub geometry: String,
    pub geometry_aliases: Vec<String>,
    pub soil: String,
    pub vegetation: String,
    pub climatology: String,
    pub climate_regions: String,
    pub flood_stage: String,
    pub flood_area: String,
    pub connectivity: String,
    pub boundaries: String,
    pub wind: String,
    pub rainfall: String,
    pub flow: String,
    pub level: String,
    pub depth: String,
    pub diagnostics: Vec<String>,
}
impl EngineDefinition {
    pub fn required_inputs(&self) -> Vec<&str> {
        vec![
            &self.controls,
            &self.geometry,
            &self.vegetation,
            &self.soil,
            &self.climate_regions,
            &self.climatology,
        ]
    }
    pub fn captured_inputs(&self) -> Vec<&str> {
        let mut names = self.required_inputs();
        names.extend([
            self.flood_stage.as_str(),
            &self.flood_area,
            &self.connectivity,
            &self.boundaries,
            &self.wind,
            "boundary_series",
            "wind_direction",
            "air_temperature.bin",
            "solar_radiation.bin",
            "relative_humidity.bin",
            "wind_speed.bin",
            "air_pressure.bin",
            "hru.def",
        ]);
        names
    }
    pub fn selected_inputs(&self, input: &Path) -> Result<Vec<PathBuf>, String> {
        let config = Configuration::read(&input.join(&self.controls))?;
        let mut names: Vec<PathBuf> = self
            .required_inputs()
            .into_iter()
            .map(PathBuf::from)
            .collect();
        if config.routing.routing_mode == 1 {
            names.extend([
                PathBuf::from(&self.flood_stage),
                PathBuf::from(&self.flood_area),
            ]);
        }
        if config.routing.lateral_connections_enabled == 1 {
            names.push((&self.connectivity).into());
        }
        if config.routing.boundaries_enabled == 1 {
            names.push((&self.boundaries).into());
            names.extend(
                super::forcing::boundary_references(&input.join(&self.boundaries))?
                    .into_iter()
                    .map(|id| Path::new("boundary_series").join(format!("{id}.txt"))),
            );
        }
        if config.routing.wind_stress_enabled == 1 {
            names.push((&self.wind).into());
            names.extend(
                super::forcing::wind_references(&input.join(&self.wind))?
                    .into_iter()
                    .map(|id| Path::new("wind_direction").join(format!("{id}.txt"))),
            );
        }
        for (enabled, name) in [
            (
                config.forcing.use_temperature_timeseries,
                "air_temperature.bin",
            ),
            (
                config.forcing.use_radiation_timeseries,
                "solar_radiation.bin",
            ),
            (
                config.forcing.use_humidity_timeseries,
                "relative_humidity.bin",
            ),
            (config.forcing.use_wind_timeseries, "wind_speed.bin"),
            (config.forcing.use_pressure_timeseries, "air_pressure.bin"),
        ] {
            if enabled == 1 {
                names.push(name.into());
            }
        }
        if input.join("hru.def").is_file() {
            names.push("hru.def".into());
        }
        names.sort();
        names.dedup();
        Ok(names)
    }
    fn parse(text: &str) -> Result<Self, String> {
        let value: Self = toml::from_str(text).map_err(|e| e.to_string())?;
        let mut names = value.captured_inputs();
        names.extend([
            value.rainfall.as_str(),
            &value.flow,
            &value.level,
            &value.depth,
        ]);
        names.extend(value.diagnostics.iter().map(String::as_str));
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
    static RIVER: OnceLock<EngineDefinition> = OnceLock::new();
    let value = RIVER.get_or_init(|| {
        EngineDefinition::parse(include_str!("../../assets/engines/mgb-core-river.toml"))
            .expect("bundled engine definition")
    });
    if id == value.id {
        Ok(value)
    } else {
        Err(format!(
            "unsupported engine definition {id}; configure a reviewed mgb-core-river model; legacy recipes cannot be converted"
        ))
    }
}
pub(crate) fn river() -> &'static EngineDefinition {
    definition("mgb-core-river").expect("bundled river engine")
}

pub(crate) fn stage_baseline(
    files: &EngineDefinition,
    source: &Path,
    geometry: &Path,
    soil: Option<&Path>,
    target: &Path,
) -> Result<(), String> {
    // Validate the reviewed model before freezing; filenames do not convert old formats.
    super::input::validate_baseline(files, source, &source.join(&files.geometry))?;
    super::input::validate_baseline_with_soil(files, source, geometry, soil)?;
    std::fs::create_dir_all(target).map_err(|e| e.to_string())?;
    for name in files.selected_inputs(source)? {
        if name == Path::new(&files.geometry) {
            continue;
        }
        let destination = target.join(&name);
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let selected = if name == Path::new(&files.soil) {
            soil.map(Path::to_path_buf)
                .unwrap_or_else(|| source.join(&name))
        } else {
            source.join(&name)
        };
        crate::store::copy_staged_tree(&selected, &destination)?;
    }
    crate::store::copy_staged_tree(geometry, &target.join(&files.geometry))?;
    super::input::validate_baseline(files, target, &target.join(&files.geometry))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn definition_has_one_modern_protocol_and_no_legacy_dispatch() {
        assert_eq!(super::river().id, "mgb-core-river");
        assert!(
            super::definition("regional-rsh")
                .unwrap_err()
                .contains("legacy recipes cannot be converted")
        );
        assert_eq!(super::river().geometry, "mini.gtp");
        assert!(super::river().geometry_aliases.is_empty());
    }
}
