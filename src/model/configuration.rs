//! The committed mgb-core namelist protocol. Ops owns dates, outputs and threads.
use chrono::{Datelike, NaiveDateTime, Timelike};
use std::{collections::BTreeMap, path::Path};
#[derive(Clone, Debug)]
pub(crate) struct Configuration {
    pub model: ModelControls,
    pub forcing: ForcingControls,
    pub routing: RoutingControls,
    pub output: OutputControls,
}
#[derive(Clone, Debug)]
pub(crate) struct ModelControls {
    pub simulation_start: String,
    pub simulation_end: String,
    pub model_timestep: u32,
    pub catchment_count: usize,
    pub hru_count: usize,
    pub subbasin_count: usize,
    pub climate_region_count: usize,
    pub first_subbasin: usize,
    pub last_subbasin: usize,
    pub et_method: u32,
    pub soil_method: u32,
    pub hotstart_read_mode: u32,
    pub hotstart_write_mode: u32,
    pub initial_soil_water_fraction: f64,
    pub unrestricted_et_soil_water_fraction: f64,
    pub canopy_storage_per_lai: f64,
    pub subsurface_drainage_timescale: f64,
}
#[derive(Clone, Debug)]
pub(crate) struct ForcingControls {
    pub use_temperature_timeseries: u32,
    pub use_radiation_timeseries: u32,
    pub use_humidity_timeseries: u32,
    pub use_wind_timeseries: u32,
    pub use_pressure_timeseries: u32,
    pub monthly_radiation_option: u32,
}
#[derive(Clone, Debug)]
pub(crate) struct RoutingControls {
    pub routing_mode: u32,
    pub thread_count: usize,
    pub downstream_boundary_slope: f64,
    pub courant_alpha: f64,
    pub reference_discharge_coefficient: f64,
    pub reference_discharge_exponent: f64,
    pub muskingum_substep_count: u32,
    pub boundaries_enabled: u32,
    pub lateral_connections_enabled: u32,
    pub wind_stress_enabled: u32,
}
#[derive(Clone, Debug)]
pub(crate) struct OutputControls {
    pub write_discharge: u32,
    pub write_water_surface_elevation: u32,
    pub write_flooded_level: u32,
    pub write_runoff: u32,
    pub write_soil_water: u32,
    pub write_soil_saturation: u32,
    pub write_total_water_storage: u32,
    pub write_surface_water: u32,
    pub write_evapotranspiration: u32,
    pub write_interception_evaporation: u32,
    pub write_soil_vegetation_evapotranspiration: u32,
    pub write_open_water_evaporation: u32,
    pub write_water_hru_evaporation: u32,
    pub write_potential_open_water_evaporation: u32,
    pub write_groundwater_storage: u32,
    pub write_subsurface_storage: u32,
    pub write_surface_storage: u32,
    pub write_interception_storage: u32,
    pub write_groundwater_flux: u32,
    pub write_subsurface_flux: u32,
    pub write_surface_flux: u32,
    pub write_flooded_area: u32,
}

fn tokens(text: &str) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut comment = false;
    for ch in text.chars() {
        if comment {
            if ch == '\n' {
                comment = false;
            } else {
                continue;
            }
        }
        if let Some(q) = quote {
            current.push(ch);
            if ch == q {
                quote = None;
            }
        } else if ch == '\'' || ch == '"' {
            quote = Some(ch);
            current.push(ch);
        } else if ch == '!' {
            comment = true;
        } else if ch.is_whitespace() || ch == ',' || "&=/".contains(ch) {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            if "&=/".contains(ch) {
                tokens.push(ch.to_string());
            }
        } else {
            current.push(ch);
        }
    }
    if quote.is_some() {
        return Err("unterminated namelist string".into());
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    Ok(tokens)
}
fn required<T: std::str::FromStr>(
    fields: &mut BTreeMap<String, String>,
    name: &str,
) -> Result<T, String> {
    let value = fields
        .remove(name)
        .ok_or_else(|| format!("config.nml: missing {name}"))?;
    value
        .replace(['d', 'D'], "e")
        .parse()
        .map_err(|_| format!("config.nml: invalid {name}"))
}
fn optional<T: std::str::FromStr>(
    fields: &mut BTreeMap<String, String>,
    name: &str,
    default: T,
) -> Result<T, String> {
    if fields.contains_key(name) {
        required(fields, name)
    } else {
        Ok(default)
    }
}
fn string(fields: &mut BTreeMap<String, String>, name: &str) -> Result<String, String> {
    let value = fields
        .remove(name)
        .ok_or_else(|| format!("config.nml: missing {name}"))?;
    if value.len() < 2
        || !(value.starts_with('"') && value.ends_with('"')
            || value.starts_with('\'') && value.ends_with('\''))
    {
        return Err(format!("config.nml: {name} requires a quoted string"));
    }
    Ok(value[1..value.len() - 1].into())
}
impl Configuration {
    pub fn read(path: &Path) -> Result<Self, String> {
        Self::parse(&std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?)
    }
    pub fn parse(text: &str) -> Result<Self, String> {
        let t = tokens(text)?;
        let mut groups = BTreeMap::new();
        let mut i = 0;
        while i < t.len() {
            if t[i] != "&" || i + 1 >= t.len() {
                return Err("invalid namelist group".into());
            }
            let group = t[i + 1].to_ascii_lowercase();
            i += 2;
            let mut fields = BTreeMap::new();
            while i < t.len() && t[i] != "/" && t[i] != "&" {
                if i + 2 >= t.len() || t[i + 1] != "=" {
                    return Err("invalid namelist assignment".into());
                }
                if fields
                    .insert(t[i].to_ascii_lowercase(), t[i + 2].clone())
                    .is_some()
                {
                    return Err("duplicate namelist key".into());
                }
                i += 3;
            }
            if t.get(i).map(String::as_str) == Some("/") {
                i += 1;
            } else if t.get(i).map(String::as_str) == Some("&")
                && t.get(i + 1).is_some_and(|s| s.eq_ignore_ascii_case("end"))
            {
                i += 2;
            } else {
                return Err("missing namelist terminator".into());
            }
            if groups.insert(group, fields).is_some() {
                return Err("duplicate namelist group".into());
            }
        }
        let mut fields = groups.remove("model").ok_or("missing &model")?;
        let model = ModelControls {
            simulation_start: string(&mut fields, "simulation_start")?,
            simulation_end: string(&mut fields, "simulation_end")?,
            model_timestep: required(&mut fields, "model_timestep")?,
            catchment_count: required(&mut fields, "catchment_count")?,
            hru_count: required(&mut fields, "hru_count")?,
            subbasin_count: required(&mut fields, "subbasin_count")?,
            climate_region_count: required(&mut fields, "climate_region_count")?,
            first_subbasin: required(&mut fields, "first_subbasin")?,
            last_subbasin: required(&mut fields, "last_subbasin")?,
            et_method: optional(&mut fields, "et_method", 1)?,
            soil_method: optional(&mut fields, "soil_method", 1)?,
            hotstart_read_mode: optional(&mut fields, "hotstart_read_mode", 0)?,
            hotstart_write_mode: optional(&mut fields, "hotstart_write_mode", 0)?,
            initial_soil_water_fraction: optional(
                &mut fields,
                "initial_soil_water_fraction",
                0.15,
            )?,
            unrestricted_et_soil_water_fraction: optional(
                &mut fields,
                "unrestricted_et_soil_water_fraction",
                0.80,
            )?,
            canopy_storage_per_lai: optional(&mut fields, "canopy_storage_per_lai", 0.4)?,
            subsurface_drainage_timescale: optional(
                &mut fields,
                "subsurface_drainage_timescale",
                10.0,
            )?,
        };
        if let Some(key) = fields.keys().next() {
            return Err(format!(
                "unsupported config.nml key {key}; reviewed modern inputs are required"
            ));
        }
        let mut fields = groups.remove("forcing").ok_or("missing &forcing")?;
        let forcing = ForcingControls {
            use_temperature_timeseries: optional(&mut fields, "use_temperature_timeseries", 0)?,
            use_radiation_timeseries: optional(&mut fields, "use_radiation_timeseries", 0)?,
            use_humidity_timeseries: optional(&mut fields, "use_humidity_timeseries", 0)?,
            use_wind_timeseries: optional(&mut fields, "use_wind_timeseries", 0)?,
            use_pressure_timeseries: optional(&mut fields, "use_pressure_timeseries", 0)?,
            monthly_radiation_option: optional(&mut fields, "monthly_radiation_option", 0)?,
        };
        if let Some(key) = fields.keys().next() {
            return Err(format!(
                "unsupported config.nml key {key}; reviewed modern inputs are required"
            ));
        }
        let mut fields = groups.remove("routing").ok_or("missing &routing")?;
        let routing = RoutingControls {
            routing_mode: required(&mut fields, "routing_mode")?,
            thread_count: required(&mut fields, "thread_count")?,
            downstream_boundary_slope: required(&mut fields, "downstream_boundary_slope")?,
            courant_alpha: required(&mut fields, "courant_alpha")?,
            reference_discharge_coefficient: optional(
                &mut fields,
                "reference_discharge_coefficient",
                0.333,
            )?,
            reference_discharge_exponent: optional(
                &mut fields,
                "reference_discharge_exponent",
                0.7,
            )?,
            muskingum_substep_count: optional(&mut fields, "muskingum_substep_count", 24)?,
            boundaries_enabled: optional(&mut fields, "boundaries_enabled", 0)?,
            lateral_connections_enabled: optional(&mut fields, "lateral_connections_enabled", 0)?,
            wind_stress_enabled: optional(&mut fields, "wind_stress_enabled", 0)?,
        };
        if let Some(key) = fields.keys().next() {
            return Err(format!(
                "unsupported config.nml key {key}; reviewed modern inputs are required"
            ));
        }
        let mut fields = groups.remove("output").ok_or("missing &output")?;
        let output = OutputControls {
            write_discharge: optional(&mut fields, "write_discharge", 0)?,
            write_water_surface_elevation: optional(
                &mut fields,
                "write_water_surface_elevation",
                0,
            )?,
            write_flooded_level: optional(&mut fields, "write_flooded_level", 0)?,
            write_runoff: optional(&mut fields, "write_runoff", 0)?,
            write_soil_water: optional(&mut fields, "write_soil_water", 0)?,
            write_soil_saturation: optional(&mut fields, "write_soil_saturation", 0)?,
            write_total_water_storage: optional(&mut fields, "write_total_water_storage", 0)?,
            write_surface_water: optional(&mut fields, "write_surface_water", 0)?,
            write_evapotranspiration: optional(&mut fields, "write_evapotranspiration", 0)?,
            write_interception_evaporation: optional(
                &mut fields,
                "write_interception_evaporation",
                0,
            )?,
            write_soil_vegetation_evapotranspiration: optional(
                &mut fields,
                "write_soil_vegetation_evapotranspiration",
                0,
            )?,
            write_open_water_evaporation: optional(&mut fields, "write_open_water_evaporation", 0)?,
            write_water_hru_evaporation: optional(&mut fields, "write_water_hru_evaporation", 0)?,
            write_potential_open_water_evaporation: optional(
                &mut fields,
                "write_potential_open_water_evaporation",
                0,
            )?,
            write_groundwater_storage: optional(&mut fields, "write_groundwater_storage", 0)?,
            write_subsurface_storage: optional(&mut fields, "write_subsurface_storage", 0)?,
            write_surface_storage: optional(&mut fields, "write_surface_storage", 0)?,
            write_interception_storage: optional(&mut fields, "write_interception_storage", 0)?,
            write_groundwater_flux: optional(&mut fields, "write_groundwater_flux", 0)?,
            write_subsurface_flux: optional(&mut fields, "write_subsurface_flux", 0)?,
            write_surface_flux: optional(&mut fields, "write_surface_flux", 0)?,
            write_flooded_area: optional(&mut fields, "write_flooded_area", 0)?,
        };
        if let Some(key) = fields.keys().next() {
            return Err(format!(
                "unsupported config.nml key {key}; reviewed modern inputs are required"
            ));
        }
        if !groups.is_empty() {
            return Err("unsupported namelist group".into());
        }
        let config = Self {
            model,
            forcing,
            routing,
            output,
        };
        config.validate()?;
        Ok(config)
    }
    pub fn validate(&self) -> Result<(), String> {
        let m = &self.model;
        let r = &self.routing;
        let f = &self.forcing;
        if m.catchment_count == 0
            || m.hru_count == 0
            || m.hru_count > 12
            || m.subbasin_count == 0
            || m.climate_region_count == 0
            || m.subbasin_count > 505
            || m.catchment_count > i32::MAX as usize
            || r.thread_count > i32::MAX as usize
            || m.first_subbasin == 0
            || m.first_subbasin > m.last_subbasin
            || m.last_subbasin > m.subbasin_count
            || m.model_timestep != 3600
            || m.et_method != 1
            || m.soil_method != 1
            || m.hotstart_read_mode > 1
            || m.hotstart_write_mode > 3
            || !m.initial_soil_water_fraction.is_finite()
            || !(0.0..=1.0).contains(&m.initial_soil_water_fraction)
            || !m.unrestricted_et_soil_water_fraction.is_finite()
            || !(0.1..=1.0).contains(&m.unrestricted_et_soil_water_fraction)
            || m.unrestricted_et_soil_water_fraction == 0.1
            || !m.canopy_storage_per_lai.is_finite()
            || m.canopy_storage_per_lai < 0.0
            || !m.subsurface_drainage_timescale.is_finite()
            || m.subsurface_drainage_timescale <= 0.0
            || r.routing_mode > 1
            || r.thread_count == 0
            || r.muskingum_substep_count == 0
            || !r.downstream_boundary_slope.is_finite()
            || r.downstream_boundary_slope < 0.0
            || !r.courant_alpha.is_finite()
            || r.courant_alpha <= 0.0
            || r.courant_alpha > 1.0
            || [
                r.reference_discharge_coefficient,
                r.reference_discharge_exponent,
            ]
            .iter()
            .any(|v| !v.is_finite() || *v <= 0.0)
            || [
                r.boundaries_enabled,
                r.lateral_connections_enabled,
                r.wind_stress_enabled,
                f.use_temperature_timeseries,
                f.use_radiation_timeseries,
                f.use_humidity_timeseries,
                f.use_wind_timeseries,
                f.use_pressure_timeseries,
            ]
            .iter()
            .any(|v| *v > 1)
            || f.monthly_radiation_option > 2
            || r.routing_mode == 0
                && (r.lateral_connections_enabled == 1 || r.wind_stress_enabled == 1)
        {
            return Err("invalid or unsupported modern model settings".into());
        }
        if [
            m.initial_soil_water_fraction,
            m.unrestricted_et_soil_water_fraction,
            m.canopy_storage_per_lai,
            m.subsurface_drainage_timescale,
            r.downstream_boundary_slope,
            r.reference_discharge_coefficient,
            r.reference_discharge_exponent,
        ]
        .iter()
        .any(|v| !(*v as f32).is_finite())
            || [
                self.output.write_discharge,
                self.output.write_water_surface_elevation,
                self.output.write_flooded_level,
                self.output.write_runoff,
                self.output.write_soil_water,
                self.output.write_soil_saturation,
                self.output.write_total_water_storage,
                self.output.write_surface_water,
                self.output.write_evapotranspiration,
                self.output.write_interception_evaporation,
                self.output.write_soil_vegetation_evapotranspiration,
                self.output.write_open_water_evaporation,
                self.output.write_water_hru_evaporation,
                self.output.write_potential_open_water_evaporation,
                self.output.write_groundwater_storage,
                self.output.write_subsurface_storage,
                self.output.write_surface_storage,
                self.output.write_interception_storage,
                self.output.write_groundwater_flux,
                self.output.write_subsurface_flux,
                self.output.write_surface_flux,
                self.output.write_flooded_area,
            ]
            .iter()
            .any(|v| *v > 1)
        {
            return Err(
                "model parameter exceeds engine precision or output flag is invalid".into(),
            );
        }
        self.start()?;
        self.end()?;
        if [self.start()?, self.end()?]
            .iter()
            .any(|t| t.minute() != 0 || !(1..=9999).contains(&t.year()))
        {
            return Err("Ops requires whole-hour engine labels in years 1 through 9999".into());
        }
        if self.end()? < self.start()? {
            return Err("engine end precedes start".into());
        }
        Ok(())
    }
    pub fn start(&self) -> Result<NaiveDateTime, String> {
        date(&self.model.simulation_start)
    }
    pub fn end(&self) -> Result<NaiveDateTime, String> {
        date(&self.model.simulation_end)
    }
    pub fn serialize(&self) -> String {
        let mut text = String::new();
        use std::fmt::Write as _;
        writeln!(text, "&model").unwrap();
        writeln!(
            text,
            " simulation_start = \"{}\"",
            self.model.simulation_start
        )
        .unwrap();
        writeln!(text, " simulation_end = \"{}\"", self.model.simulation_end).unwrap();
        writeln!(text, " model_timestep = {}", self.model.model_timestep).unwrap();
        writeln!(text, " catchment_count = {}", self.model.catchment_count).unwrap();
        writeln!(text, " hru_count = {}", self.model.hru_count).unwrap();
        writeln!(text, " subbasin_count = {}", self.model.subbasin_count).unwrap();
        writeln!(
            text,
            " climate_region_count = {}",
            self.model.climate_region_count
        )
        .unwrap();
        writeln!(text, " first_subbasin = {}", self.model.first_subbasin).unwrap();
        writeln!(text, " last_subbasin = {}", self.model.last_subbasin).unwrap();
        writeln!(text, " et_method = {}", self.model.et_method).unwrap();
        writeln!(text, " soil_method = {}", self.model.soil_method).unwrap();
        writeln!(
            text,
            " hotstart_read_mode = {}",
            self.model.hotstart_read_mode
        )
        .unwrap();
        writeln!(
            text,
            " hotstart_write_mode = {}",
            self.model.hotstart_write_mode
        )
        .unwrap();
        writeln!(
            text,
            " initial_soil_water_fraction = {}",
            self.model.initial_soil_water_fraction
        )
        .unwrap();
        writeln!(
            text,
            " unrestricted_et_soil_water_fraction = {}",
            self.model.unrestricted_et_soil_water_fraction
        )
        .unwrap();
        writeln!(
            text,
            " canopy_storage_per_lai = {}",
            self.model.canopy_storage_per_lai
        )
        .unwrap();
        writeln!(
            text,
            " subsurface_drainage_timescale = {}",
            self.model.subsurface_drainage_timescale
        )
        .unwrap();
        writeln!(text, "/").unwrap();
        writeln!(text, "&forcing").unwrap();
        writeln!(
            text,
            " use_temperature_timeseries = {}",
            self.forcing.use_temperature_timeseries
        )
        .unwrap();
        writeln!(
            text,
            " use_radiation_timeseries = {}",
            self.forcing.use_radiation_timeseries
        )
        .unwrap();
        writeln!(
            text,
            " use_humidity_timeseries = {}",
            self.forcing.use_humidity_timeseries
        )
        .unwrap();
        writeln!(
            text,
            " use_wind_timeseries = {}",
            self.forcing.use_wind_timeseries
        )
        .unwrap();
        writeln!(
            text,
            " use_pressure_timeseries = {}",
            self.forcing.use_pressure_timeseries
        )
        .unwrap();
        writeln!(
            text,
            " monthly_radiation_option = {}",
            self.forcing.monthly_radiation_option
        )
        .unwrap();
        writeln!(text, "/").unwrap();
        writeln!(text, "&routing").unwrap();
        writeln!(text, " routing_mode = {}", self.routing.routing_mode).unwrap();
        writeln!(text, " thread_count = {}", self.routing.thread_count).unwrap();
        writeln!(
            text,
            " downstream_boundary_slope = {}",
            self.routing.downstream_boundary_slope
        )
        .unwrap();
        writeln!(text, " courant_alpha = {}", self.routing.courant_alpha).unwrap();
        writeln!(
            text,
            " reference_discharge_coefficient = {}",
            self.routing.reference_discharge_coefficient
        )
        .unwrap();
        writeln!(
            text,
            " reference_discharge_exponent = {}",
            self.routing.reference_discharge_exponent
        )
        .unwrap();
        writeln!(
            text,
            " muskingum_substep_count = {}",
            self.routing.muskingum_substep_count
        )
        .unwrap();
        writeln!(
            text,
            " boundaries_enabled = {}",
            self.routing.boundaries_enabled
        )
        .unwrap();
        writeln!(
            text,
            " lateral_connections_enabled = {}",
            self.routing.lateral_connections_enabled
        )
        .unwrap();
        writeln!(
            text,
            " wind_stress_enabled = {}",
            self.routing.wind_stress_enabled
        )
        .unwrap();
        writeln!(text, "/").unwrap();
        writeln!(text, "&output").unwrap();
        writeln!(text, " write_discharge = {}", self.output.write_discharge).unwrap();
        writeln!(
            text,
            " write_water_surface_elevation = {}",
            self.output.write_water_surface_elevation
        )
        .unwrap();
        writeln!(
            text,
            " write_flooded_level = {}",
            self.output.write_flooded_level
        )
        .unwrap();
        writeln!(text, " write_runoff = {}", self.output.write_runoff).unwrap();
        writeln!(text, " write_soil_water = {}", self.output.write_soil_water).unwrap();
        writeln!(
            text,
            " write_soil_saturation = {}",
            self.output.write_soil_saturation
        )
        .unwrap();
        writeln!(
            text,
            " write_total_water_storage = {}",
            self.output.write_total_water_storage
        )
        .unwrap();
        writeln!(
            text,
            " write_surface_water = {}",
            self.output.write_surface_water
        )
        .unwrap();
        writeln!(
            text,
            " write_evapotranspiration = {}",
            self.output.write_evapotranspiration
        )
        .unwrap();
        writeln!(
            text,
            " write_interception_evaporation = {}",
            self.output.write_interception_evaporation
        )
        .unwrap();
        writeln!(
            text,
            " write_soil_vegetation_evapotranspiration = {}",
            self.output.write_soil_vegetation_evapotranspiration
        )
        .unwrap();
        writeln!(
            text,
            " write_open_water_evaporation = {}",
            self.output.write_open_water_evaporation
        )
        .unwrap();
        writeln!(
            text,
            " write_water_hru_evaporation = {}",
            self.output.write_water_hru_evaporation
        )
        .unwrap();
        writeln!(
            text,
            " write_potential_open_water_evaporation = {}",
            self.output.write_potential_open_water_evaporation
        )
        .unwrap();
        writeln!(
            text,
            " write_groundwater_storage = {}",
            self.output.write_groundwater_storage
        )
        .unwrap();
        writeln!(
            text,
            " write_subsurface_storage = {}",
            self.output.write_subsurface_storage
        )
        .unwrap();
        writeln!(
            text,
            " write_surface_storage = {}",
            self.output.write_surface_storage
        )
        .unwrap();
        writeln!(
            text,
            " write_interception_storage = {}",
            self.output.write_interception_storage
        )
        .unwrap();
        writeln!(
            text,
            " write_groundwater_flux = {}",
            self.output.write_groundwater_flux
        )
        .unwrap();
        writeln!(
            text,
            " write_subsurface_flux = {}",
            self.output.write_subsurface_flux
        )
        .unwrap();
        writeln!(
            text,
            " write_surface_flux = {}",
            self.output.write_surface_flux
        )
        .unwrap();
        writeln!(
            text,
            " write_flooded_area = {}",
            self.output.write_flooded_area
        )
        .unwrap();
        writeln!(text, "/").unwrap();
        text
    }
}
fn date(s: &str) -> Result<NaiveDateTime, String> {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M")
        .map_err(|_| "invalid engine timestamp".into())
}
