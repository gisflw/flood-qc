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
            let route = fields
                .get(13)
                .and_then(|s| s.parse::<u32>().ok())
                .filter(|n| *n <= 1)
                .ok_or("invalid catchment routing method")?;
            Ok((
                sub >= cfg.model.first_subbasin && sub <= cfg.model.last_subbasin,
                cfg.routing.routing_mode == 1 && route == 1,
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
            if f.len() != 8 || !ids.insert(id(f[0])?) || f[3] != "open" {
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
    let geometry = fs::read_to_string(input.join(&files.geometry)).map_err(|e| e.to_string())?;
    let routes: Vec<_> = geometry
        .lines()
        .skip(1)
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.split_whitespace().nth(13) == Some("1"))
        .collect();
    if cfg.routing.boundaries_enabled == 1 {
        for b in boundaries(&input.join(&files.boundaries))? {
            let Some(reference) = b.series else { continue };
            let values = series(
                &input
                    .join("boundary_series")
                    .join(format!("{reference}.txt")),
                false,
            )?;
            if (cfg.routing.routing_mode == 0
                || !routes.get(b.catchment - 1).copied().unwrap_or(false))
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
        fs::create_dir_all(input.join("boundary_series")).map_err(|e| e.to_string())?;
        let mut table = String::from(
            "# boundary_id catchment role condition mode series_id timescale_seconds kp\n",
        );
        use std::fmt::Write as _;
        for p in &forcing.sites {
            let s = &p.site;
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
                "{} {} {role} {quantity} {sampling} {}",
                s.id, s.mini_id, s.id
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
                input.join("boundary_series").join(format!("{}.txt", s.id)),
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
                .chunks_exact(4)
                .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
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
                        .chunks_exact(4)
                        .map(|b| f32::from_le_bytes(b.try_into().unwrap())),
                );
            }
            values
        };
        let mut parameters = String::new();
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
