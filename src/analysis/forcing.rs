use crate::store::{
    ForcingSelections, IntervalAxis, ObservationInputs, ObservationValue,
    PreparedAdditionalForcing, PreparedSite, PreparedWind, ReservoirSchedules, RiverQuantity,
    RiverSample, RiverSource, ValueError, WindObservations,
};

/// Resolve explicitly selected site data at their genuine instants. There is no
/// inferred observation/schedule precedence and no interval-label shift.
pub fn prepare_additional_forcing(
    timeline: &IntervalAxis,
    selections: &ForcingSelections,
    observations: &ObservationInputs,
    schedules: Option<&ReservoirSchedules>,
    wind: Option<&WindObservations>,
) -> Result<PreparedAdditionalForcing, ValueError> {
    selections.validate()?;
    for zone in schedules
        .map(|s| &s.time_zone)
        .into_iter()
        .chain(wind.map(|s| &s.time_zone))
    {
        if zone != &timeline.time_zone {
            return Err(ValueError("forcing and operation time zones differ".into()));
        }
    }
    if let Some(s) = schedules {
        s.validate()?;
    }
    if let Some(w) = wind {
        w.validate()?;
    }
    let mut sites = Vec::new();
    for site in &selections.sites {
        let mut samples = match &site.source {
            RiverSource::Observed {
                series_id,
                stage_offset_m,
            } => {
                let variable = if site.quantity == RiverQuantity::Flow {
                    "flow"
                } else {
                    "level"
                };
                let unit = if site.quantity == RiverQuantity::Flow {
                    "m3/s"
                } else {
                    "cm"
                };
                if !observations.series.iter().any(|s| {
                    s.series_id == *series_id
                        && s.variable == variable
                        && s.unit == unit
                        && s.interval_seconds.is_none()
                }) {
                    return Err(ValueError(format!(
                        "site {} requires instantaneous {variable} observations in {unit}: {series_id}",
                        site.id
                    )));
                }
                let selected = observations
                    .series
                    .iter()
                    .find(|s| s.series_id == *series_id)
                    .ok_or_else(|| ValueError("unknown river observation series".into()))?;
                let mut observed_times = std::collections::BTreeSet::new();
                if observations
                    .samples
                    .iter()
                    .filter(|s| s.series_id == *series_id)
                    .any(|s| !observed_times.insert(s.observed_at))
                {
                    return Err(ValueError(format!(
                        "conflicting or duplicate river observation {series_id}"
                    )));
                }
                let first = timeline
                    .bounds
                    .first()
                    .ok_or_else(|| ValueError("empty forcing axis".into()))?
                    .start;
                let closing = timeline.bounds.last().unwrap().end;
                let mut times: std::collections::BTreeSet<_> = observations
                    .samples
                    .iter()
                    .filter(|s| {
                        s.series_id == *series_id
                            && s.observed_at >= first
                            && s.observed_at <= closing
                    })
                    .map(|s| s.observed_at)
                    .collect();
                times.extend(
                    timeline
                        .bounds
                        .iter()
                        .map(|i| i.start)
                        .chain(std::iter::once(closing)),
                );
                times
                    .into_iter()
                    .map(|at| {
                        let sample = observations
                            .samples
                            .iter()
                            .find(|s| s.series_id == *series_id && s.observed_at == at);
                        let mut value = match sample.and_then(|s| s.value) {
                            Some(ObservationValue::FlowM3s(v))
                                if site.quantity == RiverQuantity::Flow =>
                            {
                                Some(v)
                            }
                            Some(ObservationValue::LevelCm(v))
                                if site.quantity == RiverQuantity::Stage =>
                            {
                                Some(f64::from(v))
                            }
                            None => None,
                            _ => {
                                return Err(ValueError(
                                    "river observation variable mismatch".into(),
                                ));
                            }
                        };
                        for edit in &observations.replacements {
                            crate::store::validate_replacement(edit)
                                .map_err(|e| ValueError(e.to_string()))?;
                            let applies = match edit.kind {
                                crate::store::ReplacementKind::Point => at == edit.start_at,
                                crate::store::ReplacementKind::Period => {
                                    at >= edit.start_at && edit.end_at.is_none_or(|end| at < end)
                                }
                            };
                            if edit.station_id == selected.station_id
                                && edit.variable == variable
                                && applies
                            {
                                value = edit.value;
                            }
                        }
                        if site.quantity == RiverQuantity::Stage {
                            value = value.map(|cm| cm / 100.0 + stage_offset_m.unwrap());
                        }
                        Ok(RiverSample { at, value })
                    })
                    .collect::<Result<Vec<_>, _>>()?
            }
            RiverSource::Schedule { series_id } => {
                let values: Vec<_> = schedules
                    .into_iter()
                    .flat_map(|s| &s.samples)
                    .filter(|s| s.series_id == *series_id)
                    .map(|s| RiverSample {
                        at: s.at,
                        value: s.flow_m3s,
                    })
                    .collect();
                if values.is_empty() {
                    return Err(ValueError(format!("unknown explicit schedule {series_id}")));
                }
                values
            }
        };
        samples.sort_by_key(|s| s.at);
        sites.push(PreparedSite {
            site: site.clone(),
            samples,
        });
    }
    let mut prepared_wind = Vec::new();
    for mapping in &selections.wind {
        let mut values = Vec::new();
        for at in timeline
            .bounds
            .iter()
            .map(|i| i.start)
            .chain(timeline.bounds.last().map(|i| i.end))
        {
            let v = wind
                .into_iter()
                .flat_map(|s| &s.samples)
                .find(|s| s.series_id == mapping.series_id && s.at == at)
                .and_then(|s| s.wind)
                .ok_or_else(|| {
                    ValueError(format!(
                        "wind {} missing at {}; missing_policy=reject",
                        mapping.series_id, at
                    ))
                })?;
            values.push(v);
        }
        prepared_wind.push(PreparedWind {
            mapping: mapping.clone(),
            values,
        });
    }
    let result = PreparedAdditionalForcing {
        timeline: timeline.clone(),
        sites,
        wind: prepared_wind,
    };
    result.validate()?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{
        ObservationReplacement, ObservationSample, ObservationSeries, ReplacementKind, RiverRole,
        RiverSampling, RiverSite, Station, TimeInterval,
    };
    use chrono::{Duration, NaiveDateTime};
    fn at(h: i64) -> NaiveDateTime {
        "2026-07-31T23:00:00".parse::<NaiveDateTime>().unwrap() + Duration::hours(h)
    }
    fn axis() -> IntervalAxis {
        IntervalAxis {
            time_zone: "UTC".into(),
            bounds: (0..3)
                .map(|h| TimeInterval {
                    start: at(h),
                    end: at(h + 1),
                })
                .collect(),
        }
    }
    fn site(quantity: RiverQuantity, role: RiverRole) -> RiverSite {
        RiverSite {
            id: format!("{quantity:?}"),
            mini_id: 1,
            role,
            quantity,
            sampling: RiverSampling::Instantaneous,
            response_seconds: 7200.0,
            kp: 0.0,
            source: RiverSource::Observed {
                series_id: if quantity == RiverQuantity::Flow {
                    "q"
                } else {
                    "z"
                }
                .into(),
                stage_offset_m: if quantity == RiverQuantity::Stage {
                    Some(5.0)
                } else {
                    None
                },
            },
            fallback: None,
        }
    }
    fn observations() -> ObservationInputs {
        ObservationInputs {
            stations: Vec::from([Station {
                station_id: "s".into(),
                provider_code: "test".into(),
                station_code: "s".into(),
                name: "S".into(),
                latitude: None,
                longitude: None,
            }]),
            series: [("q", "flow", "m3/s"), ("z", "level", "cm")]
                .into_iter()
                .map(|(id, v, u)| ObservationSeries {
                    series_id: id.into(),
                    station_id: "s".into(),
                    variable: v.into(),
                    state: "raw".into(),
                    unit: u.into(),
                    interval_seconds: None,
                    created_at: at(0),
                })
                .collect(),
            samples: Vec::from([
                ObservationSample {
                    series_id: "q".into(),
                    observed_at: at(0),
                    value: Some(ObservationValue::FlowM3s(10.0)),
                },
                ObservationSample {
                    series_id: "q".into(),
                    observed_at: at(3),
                    value: Some(ObservationValue::FlowM3s(30.0)),
                },
                ObservationSample {
                    series_id: "z".into(),
                    observed_at: at(0),
                    value: Some(ObservationValue::LevelCm(100)),
                },
            ]),
            ..Default::default()
        }
    }
    fn edit(
        id: &str,
        variable: &str,
        h: i64,
        end: Option<i64>,
        value: Option<f64>,
    ) -> ObservationReplacement {
        ObservationReplacement {
            replacement_id: id.into(),
            station_id: "s".into(),
            variable: variable.into(),
            kind: if end.is_some() {
                ReplacementKind::Period
            } else {
                ReplacementKind::Point
            },
            start_at: at(h),
            end_at: end.map(at),
            value,
            reason: "review".into(),
        }
    }
    #[test]
    fn explicit_sites_apply_ordered_edits_preserve_zero_signed_values_and_datum() {
        let mut obs = observations();
        obs.replacements = Vec::from([
            edit("period", "flow", 0, Some(3), Some(0.0)),
            edit("exclude", "flow", 1, None, None),
            edit("last", "flow", 1, None, Some(-7.0)),
            edit("stage_period", "level", 0, Some(3), Some(150.0)),
            edit("stage_zero", "level", 0, None, Some(0.0)),
            edit("closing_exclusion", "flow", 3, None, None),
        ]);
        let selection = ForcingSelections {
            sites: Vec::from([
                site(RiverQuantity::Flow, RiverRole::Local),
                site(RiverQuantity::Stage, RiverRole::Outlet),
            ]),
            wind: Vec::from([]),
        };
        let prepared = prepare_additional_forcing(&axis(), &selection, &obs, None, None).unwrap();
        assert_eq!(
            prepared.sites[0]
                .samples
                .iter()
                .map(|s| s.value)
                .collect::<Vec<_>>(),
            [Some(0.0), Some(-7.0), Some(0.0), None]
        );
        assert_eq!(
            prepared.sites[1]
                .samples
                .iter()
                .map(|s| s.value)
                .collect::<Vec<_>>(),
            [Some(5.0), Some(6.5), Some(6.5), None]
        );
        assert_eq!(prepared.sites[0].samples[0].at, at(0));
        assert_eq!(prepared.sites[0].samples.last().unwrap().at, at(3));
        let mut missing = selection;
        missing.sites[1].source = RiverSource::Observed {
            series_id: "z".into(),
            stage_offset_m: None,
        };
        assert!(prepare_additional_forcing(&axis(), &missing, &obs, None, None).is_err());
    }
    #[test]
    fn interpolated_missing_rows_bridge_valid_initial_and_closing_samples() {
        let mut selected = site(RiverQuantity::Flow, RiverRole::Local);
        selected.sampling = RiverSampling::Interpolated;
        let selections = ForcingSelections {
            sites: Vec::from([selected]),
            wind: Vec::from([]),
        };
        let obs = observations();
        let p = prepare_additional_forcing(&axis(), &selections, &obs, None, None).unwrap();
        assert_eq!(p.sites[0].samples[1].value, None);
        let mut no_closing = obs;
        no_closing.samples.retain(|s| s.observed_at != at(3));
        assert!(prepare_additional_forcing(&axis(), &selections, &no_closing, None, None).is_err());
        let old = "qobs = []\nreservoirs = []";
        assert!(toml::from_str::<ForcingSelections>(old).is_err());
    }
    #[test]
    fn wind_requires_start_and_closing_vectors_and_preserves_calm_zero() {
        use crate::store::{WindMapping, WindMissingPolicy, WindSample, WindVector};
        let selections = ForcingSelections {
            sites: Vec::from([]),
            wind: Vec::from([WindMapping {
                catchments: Vec::from([1]),
                series_id: "wind".into(),
                river_azimuth_degrees: 90.0,
                stress_coefficient: 0.00002,
                missing_policy: WindMissingPolicy::Reject,
            }]),
        };
        let mut wind = WindObservations {
            time_zone: "UTC".into(),
            samples: (0..=3)
                .map(|h| WindSample {
                    series_id: "wind".into(),
                    at: at(h),
                    wind: Some(WindVector {
                        speed_mps: if h == 0 { 0.0 } else { h as f64 },
                        direction_degrees: 90.0 * h as f64,
                    }),
                })
                .collect(),
        };
        let prepared = prepare_additional_forcing(
            &axis(),
            &selections,
            &ObservationInputs::default(),
            None,
            Some(&wind),
        )
        .unwrap();
        assert_eq!(prepared.wind[0].values[0].speed_mps, 0.0);
        assert_eq!(prepared.wind[0].values.len(), 4);
        wind.samples.pop();
        assert!(
            prepare_additional_forcing(
                &axis(),
                &selections,
                &ObservationInputs::default(),
                None,
                Some(&wind)
            )
            .unwrap_err()
            .to_string()
            .contains("missing_policy=reject")
        );
    }
}
