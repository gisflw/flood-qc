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
                observations
                    .samples
                    .iter()
                    .filter(|s| s.series_id == *series_id)
                    .map(|sample| {
                        let value = match sample.value {
                            Some(ObservationValue::FlowM3s(v))
                                if site.quantity == RiverQuantity::Flow =>
                            {
                                Some(v)
                            }
                            Some(ObservationValue::LevelCm(v))
                                if site.quantity == RiverQuantity::Stage =>
                            {
                                Some(
                                    f64::from(v) / 100.0
                                        + stage_offset_m.ok_or_else(|| {
                                            ValueError("stage datum is unknown".into())
                                        })?,
                                )
                            }
                            None => None,
                            _ => return Err(ValueError("river site variable mismatch".into())),
                        };
                        Ok(RiverSample {
                            at: sample.observed_at,
                            value,
                        })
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
