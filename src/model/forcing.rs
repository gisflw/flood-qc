use super::{ModelError, configuration::Configuration};
use crate::store::{
    MiniTopology, OutletFallback, PreparedAdditionalForcing, RiverQuantity, RiverRole,
    RiverSampling,
};
use chrono::{Datelike, NaiveDate, NaiveDateTime, Timelike};
use std::{
    collections::{BTreeSet, HashSet},
    fs,
    path::Path,
};

#[derive(Clone, Debug)]
struct Boundary {
    id: String,
    catchment: usize,
    outlet: bool,
    stage: bool,
    interpolated: bool,
    series: Option<String>,
    row: String,
}
fn lines(path: &Path) -> Result<Vec<String>, String> {
    Ok(fs::read_to_string(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
        .map(str::to_owned)
        .collect())
}
fn number(s: &str) -> Result<f64, String> {
    s.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| "river parameter must be finite".into())
}
fn id(s: &str) -> Result<String, String> {
    if crate::store::river_id(s) {
        Ok(s.into())
    } else {
        Err("invalid river site or series ID".into())
    }
}
fn boundaries(path: &Path) -> Result<Vec<Boundary>, String> {
    let mut result = Vec::new();
    let mut ids = HashSet::new();
    let mut targets = HashSet::new();
    let content = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut pi = false;
    for raw in content.lines() {
        let s = raw.trim();
        if s.starts_with('#') {
            let cols: Vec<_> = s.trim_start_matches('#').split_whitespace().collect();
            if cols.first() == Some(&"boundary_id") {
                pi = cols
                    == [
                        "boundary_id",
                        "catchment",
                        "role",
                        "condition",
                        "mode",
                        "series_id",
                        "timescale_seconds",
                        "kp",
                    ];
                if cols.last() == Some(&"kp") && !pi {
                    return Err("invalid labelled boundary response header".into());
                }
            }
            continue;
        }
        if s.is_empty() {
            continue;
        }
        let f: Vec<_> = s.split_whitespace().collect();
        if f.len() < 5 {
            return Err("boundary requires explicit site, catchment, role and condition".into());
        }
        let site = id(f[0])?;
        let catchment = f[1]
            .parse::<usize>()
            .map_err(|_| "invalid boundary catchment")?;
        let outlet=match f[2] {"prescription"=>false,"downstream"=>true,_=>return Err("boundary role must be explicit prescription or downstream; set up each site for this model".into())};
        if catchment == 0 || !ids.insert(site.clone()) || !targets.insert((catchment, outlet)) {
            return Err("duplicate boundary site or catchment target".into());
        }
        let condition = f[3];
        if outlet && matches!(condition, "bankfull" | "slope") {
            if f.len() != 5 || condition == "slope" && number(f[4])? <= 0.0 {
                return Err("invalid outlet fallback".into());
            }
            number(f[4])?;
            result.push(Boundary {
                id: site,
                catchment,
                outlet,
                stage: true,
                interpolated: false,
                series: None,
                row: s.into(),
            });
            continue;
        }
        let stage = match condition {
            "stage" => true,
            "discharge" => false,
            _ => return Err("invalid boundary quantity".into()),
        };
        let interpolated = match f[4] {
            "instantaneous" => false,
            "interpolated" => true,
            _ => return Err("invalid boundary sampling".into()),
        };
        let series = id(f.get(5).ok_or("missing boundary series")?)?;
        if outlet {
            if f.len() != 6 && f.len() != 8 {
                return Err("invalid outlet hydraulic settings".into());
            }
            if f.len() == 8 {
                match f[6] {
                    "bankfull" => {
                        number(f[7])?;
                    }
                    "slope" if number(f[7])? > 0.0 => {}
                    _ => return Err("invalid outlet fallback".into()),
                }
            }
        } else {
            // Ops requires explicit response and labelled gain, including valid zero.
            if !pi
                || f.len() != 8
                || number(f[6])? <= 0.0
                || number(f[7])? < 0.0
                || stage && number(f[7])? != 0.0
            {
                return Err("local sites require explicit response_seconds and labelled kp".into());
            }
        }
        result.push(Boundary {
            id: site,
            catchment,
            outlet,
            stage,
            interpolated,
            series: Some(series),
            row: s.into(),
        });
    }
    Ok(result)
}
pub(super) fn boundary_references(path: &Path) -> Result<Vec<String>, String> {
    Ok(boundaries(path)?
        .into_iter()
        .filter_map(|b| b.series)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect())
}
pub(super) fn wind_references(path: &Path) -> Result<Vec<String>, String> {
    let mut ids = BTreeSet::new();
    let mut catchments = HashSet::new();
    for row in lines(path)? {
        let f: Vec<_> = row.split_whitespace().collect();
        if f.len() != 4
            || f[0]
                .parse::<usize>()
                .ok()
                .is_none_or(|n| n == 0 || !catchments.insert(n))
            || !(0.0..=360.0).contains(&number(f[1])?)
            || number(f[2])? < 0.0
        {
            return Err("invalid modern wind_parameters.txt".into());
        }
        let reference = id(f[3])?;
        if number(f[2])? > 0.0 {
            ids.insert(reference);
        }
    }
    Ok(ids.into_iter().collect())
}
pub(super) fn validate_boundary_geometry(
    files: &super::EngineDefinition,
    input: &Path,
    cfg: &Configuration,
    topology: &[MiniTopology],
    geometry_path: &Path,
) -> Result<(), String> {
    let geometry = fs::read_to_string(geometry_path).map_err(|e| e.to_string())?;
    let controls: Vec<_> = geometry
        .lines()
        .skip(1)
        .filter(|s| !s.trim().is_empty())
        .map(|line| {
            let fields: Vec<_> = line.split_whitespace().collect();
            let sub = fields
                .get(4)
                .and_then(|s| s.parse::<usize>().ok())
                .ok_or("invalid geometry subbasin")?;
            fields
                .get(13)
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|n| *n <= 1)
                .ok_or("invalid catchment routing method")?;
            Ok((
                sub >= cfg.model.first_subbasin && sub <= cfg.model.last_subbasin,
                // The committed runner sets the routing method globally.
                cfg.routing.routing_mode == 1,
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
    if cfg.routing.boundaries_enabled == 1 {
        for b in boundaries(&input.join(&files.boundaries))? {
            let node = topology
                .get(b.catchment - 1)
                .ok_or("boundary catchment outside selected geometry")?;
            let (active, inertial) = controls
                .get(b.catchment - 1)
                .copied()
                .ok_or("boundary geometry mismatch")?;
            if !active
                || !inertial && (b.outlet || b.stage)
                || b.outlet && node.downstream.is_some()
            {
                return Err(format!(
                    "site {} is incompatible with routing or outlet topology",
                    b.id
                ));
            }
        }
    }
    if cfg.routing.lateral_connections_enabled == 1 {
        let mut ids = HashSet::new();
        for row in lines(&input.join(&files.connectivity))? {
            let f: Vec<_> = row.split_whitespace().collect();
            if f.first() == Some(&"connection_id") {
                continue;
            }
            if f.len() != 8 || !ids.insert(id(f[0])?) || !matches!(f[3], "open" | "overbank") {
                return Err("invalid or repeated lateral connection".into());
            }
            for index in [1, 2] {
                let n = f[index]
                    .parse::<usize>()
                    .ok()
                    .and_then(|n| n.checked_sub(1))
                    .filter(|n| *n < controls.len())
                    .ok_or("connection catchment outside geometry")?;
                if controls[n] != (true, true) {
                    return Err("connections require active inertial catchments".into());
                }
            }
            if f[1] == f[2] || f[4..7].iter().any(|v| !matches!(number(v),Ok(n) if n>0.0)) {
                return Err("invalid lateral connection geometry".into());
            }
            number(f[7])?;
        }
        if ids.is_empty() {
            return Err("enabled lateral connections require at least one connection".into());
        }
    }
    if cfg.routing.wind_stress_enabled == 1 {
        wind_references(&input.join(&files.wind))?;
        for row in lines(&input.join(&files.wind))? {
            let f: Vec<_> = row.split_whitespace().collect();
            let n = f[0]
                .parse::<usize>()
                .map_err(|_| "invalid wind catchment")?;
            if n > topology.len() {
                return Err("wind catchment outside geometry".into());
            }
            if number(f[2])? > 0.0 && controls[n - 1] != (true, true) {
                return Err("wind stress requires active inertial catchments".into());
            }
        }
    }
    Ok(())
}
fn series(path: &Path, wind: bool) -> Result<Vec<(NaiveDateTime, Option<f64>)>, String> {
    let mut samples = Vec::new();
    for row in lines(path)? {
        let f: Vec<_> = row.split_whitespace().collect();
        if !matches!(f.len(), 4 | 5) || wind && f.len() != 5 {
            return Err("invalid timestamped river series".into());
        }
        let val = |i: usize| f[i].parse::<u32>().map_err(|_| "invalid river date");
        let at = NaiveDate::from_ymd_opt(
            f[0].parse().map_err(|_| "invalid river year")?,
            val(1)?,
            val(2)?,
        )
        .and_then(|d| d.and_hms_opt(val(3).ok()?, 0, 0))
        .ok_or("invalid river timestamp")?;
        if samples.last().is_some_and(|(p, _)| *p >= at) {
            return Err("river timestamps must increase strictly".into());
        }
        let value = if f.len() == 4 || f[4].eq_ignore_ascii_case("NA") {
            None
        } else {
            Some(number(f[4])?)
        };
        if wind && value.is_none_or(|v| !(0.0..=360.0).contains(&v)) {
            return Err("wind direction must be complete in [0,360]".into());
        }
        samples.push((at, value));
    }
    Ok(samples)
}
pub(super) fn validate_series_coverage(
    files: &super::EngineDefinition,
    input: &Path,
    cfg: &Configuration,
) -> Result<(), String> {
    let start = cfg.start()?;
    let end = cfg.end()? + chrono::Duration::hours(1);
    if cfg.routing.boundaries_enabled == 1 {
        for b in boundaries(&input.join(&files.boundaries))? {
            let Some(reference) = b.series else { continue };
            let values = series(
                &input
                    .join("boundary_series")
                    .join(format!("{reference}.txt")),
                false,
            )?;
            if cfg.routing.routing_mode == 0
                && !b.stage
                && values.iter().flat_map(|(_, v)| v).any(|v| *v < 0.0)
            {
                return Err("Muskingum flow observations cannot be negative".into());
            }
            if b.interpolated {
                let valid: Vec<_> = values.iter().filter(|(_, v)| v.is_some()).collect();
                if valid.len() < 2 || valid[0].0 > start || valid.last().unwrap().0 < end {
                    return Err(format!(
                        "site {} requires interpolated closing coverage through {end}",
                        b.id
                    ));
                }
            } else if values.iter().any(|(at, _)| {
                (*at - start).num_seconds() % i64::from(cfg.model.model_timestep) != 0
            }) {
                return Err(
                    "instantaneous boundary timestamps must align with model starts".into(),
                );
            }
        }
    }
    if cfg.routing.wind_stress_enabled == 1 {
        for reference in wind_references(&input.join(&files.wind))? {
            let values = series(
                &input
                    .join("wind_direction")
                    .join(format!("{reference}.txt")),
                true,
            )?;
            if values.is_empty() || values[0].0 > start || values.last().unwrap().0 < end {
                return Err(format!(
                    "wind {reference} requires explicit complete coverage through {end}"
                ));
            }
        }
    }
    Ok(())
}
pub(crate) fn write_additional_forcing(
    files: &super::EngineDefinition,
    input: &Path,
    forcing: &PreparedAdditionalForcing,
) -> Result<(), ModelError> {
    forcing
        .validate()
        .map_err(|e| ModelError::InvalidForcing(e.to_string()))?;
    write_inner(files, input, forcing).map_err(ModelError::InvalidForcing)
}
fn write_inner(
    files: &super::EngineDefinition,
    input: &Path,
    forcing: &PreparedAdditionalForcing,
) -> Result<(), String> {
    let path = input.join(&files.controls);
    let mut cfg = Configuration::read(&path)?;
    if !forcing.sites.is_empty() {
        // Local selections are explicit. Independent reviewed outlet hydraulics
        // survive unless the operator explicitly selects that outlet catchment.
        let inherited = if cfg.routing.boundaries_enabled == 1 {
            boundaries(&input.join(&files.boundaries))?
                .into_iter()
                .filter(|b| {
                    b.outlet
                        && !forcing.sites.iter().any(|p| {
                            p.site.role == RiverRole::Outlet && p.site.mini_id == b.catchment as i64
                        })
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let retained_ids: HashSet<_> = inherited.iter().map(|b| b.id.as_str()).collect();
        let retained_series: HashSet<_> = inherited
            .iter()
            .filter_map(|b| b.series.as_deref())
            .collect();
        for (index, p) in forcing.sites.iter().enumerate() {
            if retained_ids.contains(p.site.id.as_str()) {
                return Err("selected river site ID collides with an inherited outlet".into());
            }
            if retained_series.contains(format!("ops_site_{}", index + 1).as_str()) {
                return Err(
                    "generated boundary series ID collides with an inherited outlet series".into(),
                );
            }
        }
        fs::create_dir_all(input.join("boundary_series")).map_err(|e| e.to_string())?;
        let mut table = String::from(
            "# boundary_id catchment role condition mode series_id timescale_seconds kp\n",
        );
        use std::fmt::Write as _;
        for b in &inherited {
            writeln!(table, "{}", b.row).unwrap();
        }
        for (index, p) in forcing.sites.iter().enumerate() {
            let s = &p.site;
            let reference = format!("ops_site_{}", index + 1);
            let role = if s.role == RiverRole::Local {
                "prescription"
            } else {
                "downstream"
            };
            let quantity = if s.quantity == RiverQuantity::Flow {
                "discharge"
            } else {
                "stage"
            };
            let sampling = if s.sampling == RiverSampling::Instantaneous {
                "instantaneous"
            } else {
                "interpolated"
            };
            write!(
                table,
                "{} {} {role} {quantity} {sampling} {reference}",
                s.id, s.mini_id
            )
            .unwrap();
            if s.role == RiverRole::Local {
                write!(table, " {} {}", s.response_seconds, s.kp).unwrap();
            }
            if let Some(f) = &s.fallback {
                match f {
                    OutletFallback::Bankfull { offset_m } => {
                        write!(table, " bankfull {offset_m}").unwrap()
                    }
                    OutletFallback::Slope { metres_per_km } => {
                        write!(table, " slope {metres_per_km}").unwrap()
                    }
                }
            }
            writeln!(table).unwrap();
            let mut text = String::new();
            for v in &p.samples {
                writeln!(
                    text,
                    "{} {} {} {} {}",
                    v.at.year(),
                    v.at.month(),
                    v.at.day(),
                    v.at.hour(),
                    v.value.map(|v| v.to_string()).unwrap_or("NA".into())
                )
                .unwrap();
            }
            fs::write(
                input
                    .join("boundary_series")
                    .join(format!("{reference}.txt")),
                text,
            )
            .map_err(|e| e.to_string())?;
        }
        fs::write(input.join(&files.boundaries), table).map_err(|e| e.to_string())?;
        cfg.routing.boundaries_enabled = 1;
    }
    if !forcing.wind.is_empty() {
        use std::fmt::Write as _;
        let n = cfg.model.catchment_count;
        let total = forcing.timeline.bounds.len();
        let count = n.checked_mul(total).ok_or("wind count overflow")?;
        let mut speeds = if cfg.forcing.use_wind_timeseries == 1 {
            let bytes = fs::read(input.join("wind_speed.bin")).map_err(|e| e.to_string())?;
            if count.checked_mul(4) != Some(bytes.len()) {
                return Err("wind speed shape mismatch".into());
            }
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect::<Vec<_>>()
        } else {
            let climate = fs::read(input.join(&files.climatology)).map_err(|e| e.to_string())?;
            let mut values = Vec::with_capacity(count);
            for interval in &forcing.timeline.bounds {
                let record = 36 + interval.start.month0() as usize;
                let offset = record
                    .checked_mul(n)
                    .and_then(|n| n.checked_mul(4))
                    .ok_or("wind climatology offset overflow")?;
                let end = offset
                    .checked_add(n.checked_mul(4).ok_or("wind length overflow")?)
                    .ok_or("wind length overflow")?;
                values.extend(
                    climate
                        .get(offset..end)
                        .ok_or("wind climatology length mismatch")?
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|b| f32::from_le_bytes(*b)),
                );
            }
            values
        };
        let selected_catchments: HashSet<_> = forcing
            .wind
            .iter()
            .flat_map(|wind| wind.mapping.catchments.iter().copied())
            .collect();
        let inherited = if cfg.routing.wind_stress_enabled == 1 {
            lines(&input.join(&files.wind))?
                .into_iter()
                .filter(|row| {
                    row.split_whitespace()
                        .next()
                        .and_then(|v| v.parse::<i64>().ok())
                        .is_some_and(|n| !selected_catchments.contains(&n))
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let mut retained_references = HashSet::new();
        for row in &inherited {
            let f: Vec<_> = row.split_whitespace().collect();
            if number(f[2])? > 0.0 {
                retained_references.insert(f[3]);
            }
        }
        for index in 0..forcing.wind.len() {
            if retained_references.contains(format!("ops_wind_{}", index + 1).as_str()) {
                return Err(
                    "generated wind direction ID collides with an inherited wind reference".into(),
                );
            }
        }
        let mut parameters = String::new();
        for row in &inherited {
            writeln!(parameters, "{row}").unwrap();
        }
        fs::create_dir_all(input.join("wind_direction")).map_err(|e| e.to_string())?;
        for (index, wind) in forcing.wind.iter().enumerate() {
            let reference = format!("ops_wind_{}", index + 1);
            for catchment in &wind.mapping.catchments {
                let i = usize::try_from(*catchment)
                    .map_err(|_| "invalid wind catchment")?
                    .checked_sub(1)
                    .filter(|i| *i < n)
                    .ok_or("wind catchment outside geometry")?;
                writeln!(
                    parameters,
                    "{} {} {} {reference}",
                    catchment, wind.mapping.river_azimuth_degrees, wind.mapping.stress_coefficient
                )
                .unwrap();
                for (step, value) in wind.values.iter().take(total).enumerate() {
                    speeds[step * n + i] = value.speed_mps as f32;
                }
            }
            let mut text = String::new();
            for (at, value) in forcing
                .timeline
                .bounds
                .iter()
                .map(|i| i.start)
                .chain(forcing.timeline.bounds.last().map(|i| i.end))
                .zip(&wind.values)
            {
                writeln!(
                    text,
                    "{} {} {} {} {}",
                    at.year(),
                    at.month(),
                    at.day(),
                    at.hour(),
                    value.direction_degrees
                )
                .unwrap();
            }
            fs::write(
                input
                    .join("wind_direction")
                    .join(format!("{reference}.txt")),
                text,
            )
            .map_err(|e| e.to_string())?;
        }
        if speeds.iter().any(|v| !v.is_finite() || *v < 0.0) {
            return Err("wind speed must be finite and nonnegative; missing_policy=reject".into());
        }
        fs::write(
            input.join("wind_speed.bin"),
            speeds
                .into_iter()
                .flat_map(f32::to_le_bytes)
                .collect::<Vec<_>>(),
        )
        .map_err(|e| e.to_string())?;
        fs::write(input.join(&files.wind), parameters).map_err(|e| e.to_string())?;
        cfg.forcing.use_wind_timeseries = 1;
        cfg.routing.wind_stress_enabled = 1;
    }
    fs::write(path, cfg.serialize()).map_err(|e| e.to_string())?;
    let (_, topology) = crate::store::read_mini_topology(&input.join(&files.geometry))?;
    validate_boundary_geometry(files, input, &cfg, &topology, &input.join(&files.geometry))?;
    validate_series_coverage(files, input, &cfg)
}

pub(super) fn checkpoint_sites(
    files: &super::EngineDefinition,
    input: &Path,
    cfg: &Configuration,
) -> Result<Vec<(String, usize, bool)>, String> {
    if cfg.routing.boundaries_enabled == 0 {
        return Ok(Vec::new());
    }
    boundaries(&input.join(&files.boundaries))?
        .into_iter()
        .filter(|b| !b.outlet)
        .map(|b| {
            let gain = b
                .row
                .split_whitespace()
                .nth(7)
                .ok_or("missing checkpoint gain")?;
            Ok((b.id, b.catchment, number(gain)? > 0.0))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{
        ForcingSelections, IntervalAxis, PreparedSite, RiverSample, RiverSite, RiverSource,
        TimeInterval,
    };
    fn forcing() -> PreparedAdditionalForcing {
        let start: NaiveDateTime = "2026-07-10T00:00:00".parse().unwrap();
        PreparedAdditionalForcing {
            timeline: IntervalAxis {
                time_zone: "UTC".into(),
                bounds: Vec::from([TimeInterval {
                    start,
                    end: start + chrono::Duration::hours(1),
                }]),
            },
            sites: Vec::from([PreparedSite {
                site: RiverSite {
                    id: "gauge".into(),
                    mini_id: 1,
                    role: RiverRole::Local,
                    quantity: RiverQuantity::Flow,
                    sampling: RiverSampling::Instantaneous,
                    response_seconds: 3600.0,
                    kp: 0.0,
                    source: RiverSource::Observed {
                        series_id: "source:q".into(),
                        stage_offset_m: None,
                    },
                    fallback: None,
                },
                samples: Vec::from([
                    RiverSample {
                        at: start,
                        value: Some(0.0),
                    },
                    RiverSample {
                        at: start + chrono::Duration::hours(1),
                        value: None,
                    },
                ]),
            }]),
            wind: Vec::from([]),
        }
    }
    fn input() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        crate::model::test_inputs::install(dir.path());
        let path = dir.path().join("config.nml");
        let mut cfg = Configuration::read(&path).unwrap();
        cfg.routing.boundaries_enabled = 1;
        cfg.model.simulation_end = cfg.model.simulation_start.clone();
        fs::write(path, cfg.serialize()).unwrap();
        fs::write(
            dir.path().join("boundaries.txt"),
            "ocean 1 downstream bankfull 0.25\n",
        )
        .unwrap();
        dir
    }
    #[test]
    fn local_site_keeps_fixed_outlet_and_explicit_outlet_selection_overrides_it() {
        let dir = input();
        let files = super::super::river();
        let mut data = forcing();
        write_additional_forcing(files, dir.path(), &data).unwrap();
        let table = fs::read_to_string(dir.path().join("boundaries.txt")).unwrap();
        assert!(table.contains("ocean 1 downstream bankfull 0.25"));
        assert!(table.contains("gauge 1 prescription discharge instantaneous ops_site_1 3600 0"));
        let samples =
            fs::read_to_string(dir.path().join("boundary_series/ops_site_1.txt")).unwrap();
        assert!(samples.contains("2026 7 10 0 0\n"));
        assert!(samples.contains("2026 7 10 1 NA\n"));
        let mut outlet = data.sites[0].clone();
        outlet.site.id = "release".into();
        outlet.site.role = RiverRole::Outlet;
        outlet.site.source = RiverSource::Schedule {
            series_id: "operator_release".into(),
        };
        outlet.samples[0].value = Some(-5.0);
        data.sites.push(outlet);
        write_additional_forcing(files, dir.path(), &data).unwrap();
        let table = fs::read_to_string(dir.path().join("boundaries.txt")).unwrap();
        assert!(!table.contains("ocean"));
        assert!(table.contains("release 1 downstream discharge instantaneous ops_site_2"));
        let cfg_path = dir.path().join("config.nml");
        let mut cfg = Configuration::read(&cfg_path).unwrap();
        cfg.routing.routing_mode = 0;
        fs::write(cfg_path, cfg.serialize()).unwrap();
        assert!(write_additional_forcing(files, dir.path(), &data).is_err());
    }
    #[test]
    fn inherited_outlet_ids_and_series_are_never_overwritten_by_generated_sites() {
        let dir = input();
        let files = super::super::river();
        let mut data = forcing();
        data.sites[0].site.id = "ocean".into();
        let original = fs::read(dir.path().join("boundaries.txt")).unwrap();
        assert!(write_additional_forcing(files, dir.path(), &data).is_err());
        assert_eq!(
            fs::read(dir.path().join("boundaries.txt")).unwrap(),
            original
        );
        data.sites[0].site.id = "gauge".into();
        fs::create_dir_all(dir.path().join("boundary_series")).unwrap();
        fs::write(
            dir.path().join("boundaries.txt"),
            "ocean 1 downstream stage instantaneous ops_site_1\n",
        )
        .unwrap();
        let reference = dir.path().join("boundary_series/ops_site_1.txt");
        fs::write(&reference, "2026 7 10 0 17\n").unwrap();
        assert!(write_additional_forcing(files, dir.path(), &data).is_err());
        assert_eq!(fs::read_to_string(reference).unwrap(), "2026 7 10 0 17\n");
        assert!(
            ForcingSelections {
                sites: Vec::from([data.sites[0].site.clone(), data.sites[0].site.clone()]),
                wind: Vec::from([])
            }
            .validate()
            .is_err()
        );
    }
    #[test]
    fn generated_wind_uses_speed_vectors_parameters_and_explicit_direction_instants() {
        use crate::store::{PreparedWind, WindMapping, WindMissingPolicy, WindVector};
        let dir = input();
        let files = super::super::river();
        let mut data = forcing();
        data.sites.clear();
        data.wind = Vec::from([PreparedWind {
            mapping: WindMapping {
                catchments: Vec::from([1]),
                series_id: "wind".into(),
                river_azimuth_degrees: 90.0,
                stress_coefficient: 0.00002,
                missing_policy: WindMissingPolicy::Reject,
            },
            values: Vec::from([
                WindVector {
                    speed_mps: 0.0,
                    direction_degrees: 0.0,
                },
                WindVector {
                    speed_mps: 2.0,
                    direction_degrees: 90.0,
                },
            ]),
        }]);
        write_additional_forcing(files, dir.path(), &data).unwrap();
        assert_eq!(
            fs::read(dir.path().join("wind_speed.bin")).unwrap(),
            0_f32.to_le_bytes()
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("wind_parameters.txt")).unwrap(),
            "1 90 0.00002 ops_wind_1\n"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("wind_direction/ops_wind_1.txt")).unwrap(),
            "2026 7 10 0 0\n2026 7 10 1 90\n"
        );
        let cfg = Configuration::read(&dir.path().join("config.nml")).unwrap();
        assert_eq!(cfg.forcing.use_wind_timeseries, 1);
        assert_eq!(cfg.routing.wind_stress_enabled, 1);
    }
    #[test]
    fn wind_override_keeps_other_catchment_speed_direction_and_stress() {
        use crate::store::{PreparedWind, WindMapping, WindMissingPolicy, WindVector};
        let dir = input();
        let root = dir.path();
        let files = super::super::river();
        let path = root.join("config.nml");
        let mut cfg = Configuration::read(&path).unwrap();
        cfg.model.catchment_count = 2;
        cfg.forcing.use_wind_timeseries = 1;
        cfg.routing.wind_stress_enabled = 1;
        fs::write(&path, cfg.serialize()).unwrap();
        let mini = root.join("mini.gtp");
        let original = fs::read_to_string(&mini).unwrap();
        let mut row: Vec<_> = original
            .lines()
            .nth(1)
            .unwrap()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        row[0] = "2".into();
        row[1] = "2".into();
        row[2] = "1".into();
        row[3] = "1".into();
        fs::write(&mini, format!("{original}{}\n", row.join(" "))).unwrap();
        fs::write(root.join("climate.reg"), "catchment region\n1 1\n2 1\n").unwrap();
        let climate = fs::read(root.join("monthly_climatology.bin")).unwrap();
        fs::write(
            root.join("monthly_climatology.bin"),
            climate
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|b| [*b, *b])
                .flatten()
                .collect::<Vec<_>>(),
        )
        .unwrap();
        fs::write(
            root.join("flood_stage.bin"),
            [10_i32; 2]
                .into_iter()
                .flat_map(i32::to_le_bytes)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let area = fs::read(root.join("flood_area.bin")).unwrap();
        fs::write(root.join("flood_area.bin"), [area.clone(), area].concat()).unwrap();
        fs::write(
            root.join("wind_speed.bin"),
            [5_f32, 7.0]
                .into_iter()
                .flat_map(f32::to_le_bytes)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        fs::create_dir(root.join("wind_direction")).unwrap();
        fs::write(
            root.join("wind_parameters.txt"),
            "1 90 0.00002 A\n2 180 0.00003 B\n",
        )
        .unwrap();
        fs::write(
            root.join("wind_direction/A.txt"),
            "2026 7 10 0 0\n2026 7 10 1 0\n",
        )
        .unwrap();
        let b = "2026 7 10 0 45\n2026 7 10 1 90\n";
        fs::write(root.join("wind_direction/B.txt"), b).unwrap();
        super::super::input::validate_baseline(files, root, &mini).unwrap();
        let mut data = forcing();
        data.sites.clear();
        data.wind = Vec::from([PreparedWind {
            mapping: WindMapping {
                catchments: Vec::from([1]),
                series_id: "selected".into(),
                river_azimuth_degrees: 270.0,
                stress_coefficient: 0.00004,
                missing_policy: WindMissingPolicy::Reject,
            },
            values: Vec::from([
                WindVector {
                    speed_mps: 0.0,
                    direction_degrees: 0.0,
                },
                WindVector {
                    speed_mps: 2.0,
                    direction_degrees: 90.0,
                },
            ]),
        }]);
        write_additional_forcing(files, root, &data).unwrap();
        assert_eq!(
            fs::read(root.join("wind_speed.bin")).unwrap(),
            [0_f32, 7.0]
                .into_iter()
                .flat_map(f32::to_le_bytes)
                .collect::<Vec<_>>()
        );
        assert!(
            fs::read_to_string(root.join("wind_parameters.txt"))
                .unwrap()
                .contains("2 180 0.00003 B\n")
        );
        assert_eq!(
            fs::read_to_string(root.join("wind_direction/B.txt")).unwrap(),
            b
        );
        fs::write(
            root.join("wind_parameters.txt"),
            "1 90 0.00002 A\n2 180 0.00003 ops_wind_1\n",
        )
        .unwrap();
        let original = fs::read(root.join("wind_direction/ops_wind_1.txt")).unwrap();
        assert!(write_additional_forcing(files, root, &data).is_err());
        assert_eq!(
            fs::read(root.join("wind_direction/ops_wind_1.txt")).unwrap(),
            original
        );
    }
    #[test]
    fn inertial_routing_ignores_legacy_cell_flags_for_signed_flow_stage_and_wind() {
        use crate::store::{PreparedWind, WindMapping, WindMissingPolicy, WindVector};
        let dir = input();
        let root = dir.path();
        let files = super::super::river();
        let path = root.join("mini.gtp");
        let mut mini = fs::read_to_string(&path).unwrap();
        let row = mini.find('\n').unwrap() + 1;
        mini.replace_range(row + 160..row + 165, "    0");
        fs::write(path, mini).unwrap();
        let mut data = forcing();
        data.sites[0].samples[0].value = Some(-1.0);
        write_additional_forcing(files, root, &data).unwrap();
        data.sites[0].site.quantity = RiverQuantity::Stage;
        data.sites[0].site.source = RiverSource::Observed {
            series_id: "stage".into(),
            stage_offset_m: Some(0.0),
        };
        data.wind = Vec::from([PreparedWind {
            mapping: WindMapping {
                catchments: Vec::from([1]),
                series_id: "wind".into(),
                river_azimuth_degrees: 0.0,
                stress_coefficient: 0.00002,
                missing_policy: WindMissingPolicy::Reject,
            },
            values: Vec::from(
                [WindVector {
                    speed_mps: 0.0,
                    direction_degrees: 0.0,
                }; 2],
            ),
        }]);
        write_additional_forcing(files, root, &data).unwrap();
        assert!(
            fs::read_to_string(root.join("boundaries.txt"))
                .unwrap()
                .contains("gauge 1 prescription stage")
        );
        assert!(root.join("wind_parameters.txt").is_file());
    }
}
