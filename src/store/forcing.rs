use super::{IntervalAxis, ValueError};
use chrono::{Duration, NaiveDateTime, TimeZone, Timelike};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::Path};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ForcingSelections {
    pub sites: Vec<RiverSite>,
    pub wind: Vec<WindMapping>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiverRole {
    Local,
    Outlet,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiverQuantity {
    Flow,
    Stage,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiverSampling {
    Instantaneous,
    Interpolated,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RiverSource {
    Observed {
        series_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        stage_offset_m: Option<f64>,
    },
    Schedule {
        series_id: String,
    },
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum OutletFallback {
    Bankfull { offset_m: f64 },
    Slope { metres_per_km: f64 },
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RiverSite {
    pub id: String,
    pub mini_id: i64,
    pub role: RiverRole,
    pub quantity: RiverQuantity,
    pub sampling: RiverSampling,
    pub response_seconds: f64,
    pub kp: f64,
    pub source: RiverSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback: Option<OutletFallback>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindMissingPolicy {
    Reject,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindMapping {
    pub catchments: Vec<i64>,
    pub series_id: String,
    pub river_azimuth_degrees: f64,
    pub stress_coefficient: f64,
    pub missing_policy: WindMissingPolicy,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseExtrapolationMethod {
    Linear,
    Logarithmic,
    Exponential,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseExtrapolation {
    pub method: ReleaseExtrapolationMethod,
    pub start_at: NaiveDateTime,
    pub end_at: NaiveDateTime,
    pub start_m3s: f64,
    pub end_m3s: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReservoirSchedules {
    pub time_zone: String,
    pub samples: Vec<ReservoirScheduleSample>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReservoirScheduleSample {
    pub series_id: String,
    pub at: NaiveDateTime,
    pub flow_m3s: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindObservations {
    pub time_zone: String,
    pub samples: Vec<WindSample>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindSample {
    pub series_id: String,
    pub at: NaiveDateTime,
    pub wind: Option<WindVector>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindVector {
    pub speed_mps: f64,
    pub direction_degrees: f64,
}

impl WindVector {
    pub fn validate(self) -> Result<(), ValueError> {
        if valid_flow(self.speed_mps) && (0.0..=360.0).contains(&self.direction_degrees) {
            Ok(())
        } else {
            Err(ValueError("invalid wind speed or direction".into()))
        }
    }
}

pub(crate) fn valid_flow(value: f64) -> bool {
    value >= 0.0 && (value as f32).is_finite()
}

pub(crate) fn whole_hour(time: NaiveDateTime) -> bool {
    time.minute() == 0 && time.second() == 0 && time.nanosecond() == 0
}

fn saved_samples<'a>(
    time_zone: &str,
    samples: impl Iterator<Item = (&'a str, NaiveDateTime)>,
) -> Result<(), ValueError> {
    let zone = time_zone
        .parse::<chrono_tz::Tz>()
        .map_err(|_| ValueError("invalid forcing timezone".into()))?;
    let mut seen = HashSet::new();
    for (id, at) in samples {
        if id.trim().is_empty()
            || !whole_hour(at)
            || zone.from_local_datetime(&at).single().is_none()
            || !seen.insert((id, at))
        {
            return Err(ValueError(format!(
                "invalid or duplicate forcing sample {id} {at}"
            )));
        }
    }
    Ok(())
}

impl ReservoirSchedules {
    pub fn validate(&self) -> Result<(), ValueError> {
        saved_samples(
            &self.time_zone,
            self.samples
                .iter()
                .map(|row| (row.series_id.as_str(), row.at)),
        )?;
        if self
            .samples
            .iter()
            .flat_map(|row| row.flow_m3s)
            .any(|value| !valid_flow(value))
        {
            return Err(ValueError("invalid scheduled reservoir release".into()));
        }
        Ok(())
    }
}

impl WindObservations {
    pub fn validate(&self) -> Result<(), ValueError> {
        saved_samples(
            &self.time_zone,
            self.samples
                .iter()
                .map(|row| (row.series_id.as_str(), row.at)),
        )?;
        for wind in self.samples.iter().flat_map(|row| row.wind) {
            wind.validate()?;
        }
        Ok(())
    }
}

pub fn write_reservoir_schedules(
    path: &Path,
    schedules: &ReservoirSchedules,
) -> Result<(), ValueError> {
    schedules.validate()?;
    let contents = toml::to_string(schedules).map_err(|e| ValueError(e.to_string()))?;
    super::write_atomic(path, contents.as_bytes()).map_err(ValueError)
}

pub fn write_wind_observations(path: &Path, wind: &WindObservations) -> Result<(), ValueError> {
    wind.validate()?;
    let contents = toml::to_string(wind).map_err(|e| ValueError(e.to_string()))?;
    super::write_atomic(path, contents.as_bytes()).map_err(ValueError)
}

pub fn read_reservoir_schedules(path: &Path) -> Result<ReservoirSchedules, ValueError> {
    let contents = std::fs::read_to_string(path).map_err(|e| ValueError(e.to_string()))?;
    let schedules: ReservoirSchedules =
        toml::from_str(&contents).map_err(|e| ValueError(e.to_string()))?;
    schedules.validate()?;
    Ok(schedules)
}

pub fn read_wind_observations(path: &Path) -> Result<WindObservations, ValueError> {
    if std::fs::read(path)
        .map_err(|e| ValueError(e.to_string()))?
        .starts_with(b"\x89HDF")
    {
        return super::read_station_wind(path).map_err(ValueError);
    }
    let contents = std::fs::read_to_string(path).map_err(|e| ValueError(e.to_string()))?;
    let wind: WindObservations =
        toml::from_str(&contents).map_err(|e| ValueError(e.to_string()))?;
    wind.validate()?;
    Ok(wind)
}

pub(crate) fn river_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
impl RiverSite {
    pub fn validate(&self) -> Result<(), ValueError> {
        if !river_id(&self.id)
            || self.mini_id <= 0
            || !self.response_seconds.is_finite()
            || self.response_seconds <= 0.0
            || !self.kp.is_finite()
            || self.kp < 0.0
            || self.quantity == RiverQuantity::Stage && self.kp != 0.0
            || self.role == RiverRole::Local && self.fallback.is_some()
        {
            return Err(ValueError(
                "invalid explicit river site target/response".into(),
            ));
        }
        match &self.source {
            RiverSource::Observed {
                series_id,
                stage_offset_m,
            } => {
                if series_id.is_empty()
                    || stage_offset_m.is_some_and(|v| !v.is_finite())
                    || self.quantity == RiverQuantity::Stage && stage_offset_m.is_none()
                    || self.quantity == RiverQuantity::Flow && stage_offset_m.is_some()
                {
                    return Err(ValueError("stage observations require an explicit geometry datum offset; flow observations use m3/s".into()));
                }
            }
            RiverSource::Schedule { series_id } => {
                if series_id.is_empty() || self.quantity != RiverQuantity::Flow {
                    return Err(ValueError("schedules require explicit flow sites".into()));
                }
            }
        }
        match self.fallback {
            Some(OutletFallback::Bankfull { offset_m }) if !offset_m.is_finite() => {
                return Err(ValueError("invalid bankfull offset".into()));
            }
            Some(OutletFallback::Slope { metres_per_km })
                if !metres_per_km.is_finite() || metres_per_km <= 0.0 =>
            {
                return Err(ValueError(
                    "outlet slope must be finite and positive".into(),
                ));
            }
            _ => {}
        }
        Ok(())
    }
}
impl ForcingSelections {
    pub fn validate(&self) -> Result<(), ValueError> {
        let mut ids = HashSet::new();
        let mut targets = HashSet::new();
        for site in &self.sites {
            site.validate()?;
            if !ids.insert(&site.id) || !targets.insert((site.mini_id, site.role as u8)) {
                return Err(ValueError(
                    "duplicate river site ID or catchment target".into(),
                ));
            }
        }
        let mut wind = HashSet::new();
        for map in &self.wind {
            if map.series_id.is_empty()
                || map.catchments.is_empty()
                || !map.river_azimuth_degrees.is_finite()
                || !(0.0..=360.0).contains(&map.river_azimuth_degrees)
                || !map.stress_coefficient.is_finite()
                || map.stress_coefficient < 0.0
                || map
                    .catchments
                    .iter()
                    .any(|id| *id <= 0 || !wind.insert(*id))
            {
                return Err(ValueError(
                    "invalid or repeated wind catchment mapping".into(),
                ));
            }
        }
        Ok(())
    }
    pub fn is_empty(&self) -> bool {
        self.sites.is_empty() && self.wind.is_empty()
    }
}
impl ReleaseExtrapolation {
    pub fn validate(&self) -> Result<(), ValueError> {
        if !whole_hour(self.start_at)
            || !whole_hour(self.end_at)
            || self.start_at > self.end_at
            || !valid_flow(self.start_m3s)
            || !valid_flow(self.end_m3s)
            || (self.method == ReleaseExtrapolationMethod::Exponential
                && (self.start_m3s == 0.0 || self.end_m3s == 0.0))
            || (self.method == ReleaseExtrapolationMethod::Logarithmic
                && self.start_at == self.end_at
                && self.start_m3s != self.end_m3s)
        {
            return Err(ValueError(
                "invalid reservoir extrapolation interval or flows".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RiverSample {
    pub at: NaiveDateTime,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedSite {
    pub site: RiverSite,
    pub samples: Vec<RiverSample>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedWind {
    pub mapping: WindMapping,
    pub values: Vec<WindVector>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedAdditionalForcing {
    pub timeline: IntervalAxis,
    pub sites: Vec<PreparedSite>,
    pub wind: Vec<PreparedWind>,
}
impl PreparedAdditionalForcing {
    pub fn validate(&self) -> Result<(), ValueError> {
        self.timeline.validate()?;
        if self
            .timeline
            .bounds
            .iter()
            .any(|i| !whole_hour(i.start) || i.end - i.start != Duration::hours(1))
            || self
                .timeline
                .bounds
                .windows(2)
                .any(|p| p[0].end != p[1].start)
        {
            return Err(ValueError(
                "river forcing requires contiguous hourly intervals".into(),
            ));
        }
        ForcingSelections {
            sites: self.sites.iter().map(|s| s.site.clone()).collect(),
            wind: self.wind.iter().map(|w| w.mapping.clone()).collect(),
        }
        .validate()?;
        for prepared in &self.sites {
            saved_samples(
                &self.timeline.time_zone,
                prepared
                    .samples
                    .iter()
                    .map(|s| (prepared.site.id.as_str(), s.at)),
            )?;
            if prepared.samples.windows(2).any(|p| p[0].at >= p[1].at)
                || prepared
                    .samples
                    .iter()
                    .flat_map(|s| s.value)
                    .any(|v| !v.is_finite())
            {
                return Err(ValueError("invalid instantaneous river samples".into()));
            }
            if prepared.site.sampling == RiverSampling::Interpolated {
                let samples: Vec<_> = prepared
                    .samples
                    .iter()
                    .filter(|s| s.value.is_some())
                    .collect();
                if samples.len() < 2
                    || samples[0].at > self.timeline.bounds[0].start
                    || samples.last().unwrap().at < self.timeline.bounds.last().unwrap().end
                    || samples.len() != prepared.samples.len()
                {
                    return Err(ValueError("interpolated river series requires valid closing coverage through the final interval end".into()));
                }
            }
        }
        for wind in &self.wind {
            if wind.values.len() != self.timeline.bounds.len() + 1 {
                return Err(ValueError(
                    "wind coverage missing; missing_policy=reject".into(),
                ));
            }
            for v in &wind.values {
                v.validate()?;
            }
        }
        Ok(())
    }
}
#[cfg(test)]
mod persistence_tests {
    use super::*;

    #[test]
    fn toml_roundtrip_preserves_missing_and_zero() {
        let dir = tempfile::tempdir().unwrap();
        let at = NaiveDateTime::parse_from_str("2026-01-01T00:00:00", "%Y-%m-%dT%H:%M:%S").unwrap();
        let wind = WindObservations {
            time_zone: "UTC".into(),
            samples: vec![
                WindSample {
                    series_id: "s".into(),
                    at,
                    wind: None,
                },
                WindSample {
                    series_id: "s".into(),
                    at: at + Duration::hours(1),
                    wind: Some(WindVector {
                        speed_mps: 0.0,
                        direction_degrees: 0.0,
                    }),
                },
            ],
        };
        let path = dir.path().join("wind.toml");
        write_wind_observations(&path, &wind).unwrap();
        assert_eq!(read_wind_observations(&path).unwrap(), wind);
        let schedule = ReservoirSchedules {
            time_zone: "UTC".into(),
            samples: vec![
                ReservoirScheduleSample {
                    series_id: "r".into(),
                    at,
                    flow_m3s: None,
                },
                ReservoirScheduleSample {
                    series_id: "r".into(),
                    at: at + Duration::hours(1),
                    flow_m3s: Some(0.0),
                },
            ],
        };
        let path = dir.path().join("reservoir.toml");
        write_reservoir_schedules(&path, &schedule).unwrap();
        assert_eq!(read_reservoir_schedules(&path).unwrap(), schedule);
    }
}
