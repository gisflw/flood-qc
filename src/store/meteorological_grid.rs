//! Declared interval-supported meteorological grids. This does not select a
//! provider, aggregation formula, interpolation recipe or model forcing.
use super::{DatasetMetadata, DatasetSource, GridSeries, ScalarVariable, StationSampling};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct MeteorologicalGridDataset {
    pub variable: ScalarVariable,
    pub data: GridSeries,
    /// CF cell method, chosen explicitly by the normalizer for interval values.
    pub statistic: GridStatistic,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GridStatistic {
    Mean,
    Accumulation,
    Minimum,
    Maximum,
}
impl GridStatistic {
    fn name(self) -> &'static str {
        match self {
            Self::Mean => "mean",
            Self::Accumulation => "sum",
            Self::Minimum => "minimum",
            Self::Maximum => "maximum",
        }
    }
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "mean" => Ok(Self::Mean),
            "sum" => Ok(Self::Accumulation),
            "minimum" => Ok(Self::Minimum),
            "maximum" => Ok(Self::Maximum),
            _ => Err("unsupported grid cell method".into()),
        }
    }
}
impl MeteorologicalGridDataset {
    pub fn validate(&self) -> Result<(), String> {
        self.variable.validate()?;
        self.data.validate().map_err(|e| e.to_string())?;
        let StationSampling::IntervalEnding { seconds } = self.variable.sampling else {
            return Err("meteorological grid intervals require declared interval support".into());
        };
        if self
            .data
            .timeline
            .bounds
            .iter()
            .any(|b| (b.end - b.start).num_seconds() != i64::from(seconds))
            || self
                .data
                .values
                .iter()
                .zip(&self.data.valid)
                .any(|(v, valid)| {
                    *valid
                        && self
                            .variable
                            .valid_range
                            .is_some_and(|[a, b]| *v < a || *v > b)
                })
        {
            return Err("meteorological grid support or declared range disagrees".into());
        }
        Ok(())
    }
}
pub fn write_meteorological_grid(
    path: &Path,
    data: &MeteorologicalGridDataset,
) -> Result<(), String> {
    data.validate()?;
    super::netcdf::write_variable_grid(
        path,
        &data.data,
        "meteorological_grid",
        &data.variable.name,
        &data.variable.units,
        Some(&data.variable),
        Some(data.statistic.name()),
    )
    .map_err(|e| e.to_string())
}
pub fn read_meteorological_grid(path: &Path) -> Result<MeteorologicalGridDataset, String> {
    let ds = terrio::multidim::open(path.to_str().ok_or("non-UTF8 grid path")?)
        .map_err(|e| e.to_string())?;
    let variable = super::meteorology::read_declaration(&ds)?;
    let data = super::netcdf::read_variable_grid(
        path,
        "meteorological_grid",
        &variable.name,
        &variable.units,
    )
    .map_err(|e| e.to_string())?;
    let statistic = GridStatistic::parse(
        ds.root.attributes["cell_method"]
            .as_str()
            .ok_or("missing grid cell method")?,
    )?;
    if ds
        .array(&variable.name)
        .map_err(|e| e.to_string())?
        .info
        .attributes["cell_methods"]
        != format!("time: {}", statistic.name())
    {
        return Err("grid cell method disagrees with its value variable".into());
    }
    let result = MeteorologicalGridDataset {
        variable,
        data,
        statistic,
    };
    result.validate()?;
    Ok(result)
}
pub fn register_meteorological_grid(
    workspace: &Path,
    data: &MeteorologicalGridDataset,
    sources: Vec<DatasetSource>,
) -> Result<PathBuf, String> {
    data.validate()?;
    if sources.is_empty() {
        return Err("meteorological grid intake requires source provenance".into());
    }
    std::fs::create_dir_all(workspace.join("work")).map_err(|e| e.to_string())?;
    let temporary = tempfile::tempdir_in(workspace.join("work")).map_err(|e| e.to_string())?;
    let path = temporary.path().join("grid.nc");
    write_meteorological_grid(&path, data)?;
    let checked = read_meteorological_grid(&path)?;
    if checked.variable != data.variable
        || checked.statistic != data.statistic
        || checked.data.timeline != data.data.timeline
        || checked.data.grid != data.data.grid
        || checked.data.valid != data.data.valid
        || checked.data.provenance != data.data.provenance
        || checked
            .data
            .values
            .iter()
            .zip(&data.data.values)
            .zip(&data.data.valid)
            .any(|((a, b), valid)| *valid && a.to_bits() != b.to_bits())
    {
        return Err("meteorological grid readback disagrees".into());
    }
    let bounds = &data.data.timeline.bounds;
    let object = super::file_catalog::register_revision(
        workspace,
        &path,
        "observed",
        &data.variable.name,
        "nc",
        DatasetMetadata {
            kind: "meteorological_grid".into(),
            provider: Some(
                sources
                    .iter()
                    .map(|s| s.provider.clone())
                    .collect::<std::collections::BTreeSet<_>>()
                    .into_iter()
                    .collect::<Vec<_>>()
                    .join(","),
            ),
            variable: Some(data.variable.name.clone()),
            units: Some(data.variable.units.clone()),
            operation_timezone: Some(data.data.timeline.time_zone.clone()),
            first_at: bounds.first().map(|b| b.start.to_string()),
            last_at: bounds.last().map(|b| b.end.to_string()),
            sources,
        },
    )?;
    Ok(workspace.join(object.file.path))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_temperature_grid_has_declared_support_masks_and_provenance_revisions() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("assets")).unwrap();
        super::super::ObservationStore::create(&root.path().join("assets/registry.sqlite"), "UTC")
            .unwrap();
        let start = "2026-01-01T00:00:00"
            .parse::<chrono::NaiveDateTime>()
            .unwrap();
        let grid = super::super::RegularGridSpec {
            requested_bbox: [0., 0., 2., 1.],
            resolution_degrees: 1.,
            latitudes: vec![0.5],
            longitudes: vec![0.5, 1.5],
            effective_bbox: [0., 0., 2., 1.],
        };
        let data = MeteorologicalGridDataset {
            variable: ScalarVariable {
                name: "temperature".into(),
                units: "degree_Celsius".into(),
                sampling: StationSampling::IntervalEnding { seconds: 3600 },
                valid_range: None,
            },
            statistic: GridStatistic::Mean,
            data: GridSeries {
                timeline: super::super::IntervalAxis {
                    time_zone: "UTC".into(),
                    bounds: vec![
                        super::super::TimeInterval {
                            start,
                            end: start + chrono::Duration::hours(1),
                        },
                        super::super::TimeInterval {
                            start: start + chrono::Duration::hours(1),
                            end: start + chrono::Duration::hours(2),
                        },
                    ],
                },
                grid,
                values: vec![-8.125, 0., 0., 1.5],
                valid: vec![true, true, false, true],
                provenance: super::super::Provenance {
                    source_ids: vec!["fixture".into()],
                    processing: serde_json::Value::Null,
                },
            },
        };
        let source = DatasetSource {
            provider: "fixture".into(),
            source_id: "temperature-source".into(),
            sha256: "a".repeat(64),
            byte_length: 10,
            request_start: None,
            request_end: None,
        };
        let path = register_meteorological_grid(root.path(), &data, vec![source.clone()]).unwrap();
        let read = read_meteorological_grid(&path).unwrap();
        assert_eq!(read.data.values[0], -8.125);
        assert_eq!(read.data.values[1], 0.);
        assert!(read.data.values[2].is_nan());
        assert!(!read.data.valid[2]);
        assert_eq!(read.statistic, GridStatistic::Mean);
        let mut revision = source;
        revision.sha256 = "b".repeat(64);
        let updated = register_meteorological_grid(root.path(), &data, vec![revision]).unwrap();
        assert_ne!(path, updated);
        let mut invalid = data;
        invalid.variable.sampling = StationSampling::Instantaneous;
        assert!(invalid.validate().is_err());
    }
}
