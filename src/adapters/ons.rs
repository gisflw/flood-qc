use super::local_hour;
use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, TimeZone, Timelike};
use chrono_tz::{America::Sao_Paulo, Tz};
use std::collections::{BTreeMap, BTreeSet};
pub(crate) struct OnsHour {
    pub(crate) local_hour: NaiveDateTime,
    pub(crate) inflow: Option<f64>,
    pub(crate) outflow: Option<f64>,
}
pub(crate) struct OnsMonth {
    pub(crate) reservoirs: BTreeMap<String, Vec<OnsHour>>,
    pub(crate) non_hourly: usize,
    pub(crate) invalid_flows: BTreeMap<String, usize>,
    pub(crate) conflicting_hours: BTreeSet<(String, NaiveDateTime)>,
}
#[cfg(test)]
pub(crate) fn parse_ons(
    bytes: &[u8],
    reservoirs: &BTreeSet<String>,
    start: NaiveDate,
    end: NaiveDate,
    zone: Tz,
) -> Result<OnsMonth, String> {
    let range = chua::acquisition::DateRange::new(start, end).map_err(|e| e.to_string())?;
    let parsed = chua::acquisition::providers::ons::hourly::parse_with_policy(
        bytes,
        reservoirs,
        range,
        chua::acquisition::providers::ons::hourly::OnsRecordPolicy::Review,
    )
    .map_err(|e| e.to_string())?;
    native_ons(
        &parsed.batches,
        &parsed.invalid_measurements,
        reservoirs,
        start,
        end,
        zone,
    )
}
fn source_hour(
    at: DateTime<FixedOffset>,
    zone: Tz,
) -> Result<Option<(NaiveDateTime, NaiveDateTime)>, String> {
    let source = at.with_timezone(&Sao_Paulo).naive_local();
    let hour = if source.hour() == 23
        && source.minute() == 59
        && source.second() == 0
        && source.nanosecond() == 0
    {
        source
            .date()
            .succ_opt()
            .ok_or("ONS date overflow")?
            .and_hms_opt(0, 0, 0)
            .unwrap()
    } else if source.minute() == 0 && source.second() == 0 && source.nanosecond() == 0 {
        source
    } else {
        return Ok(None);
    };
    let at = Sao_Paulo
        .from_local_datetime(&hour)
        .single()
        .ok_or("ambiguous or nonexistent ONS source hour")?
        .to_utc();
    Ok(Some((source, local_hour(at, zone)?)))
}
pub(crate) fn native_ons(
    batches: &[chua::acquisition::Batch],
    invalid: &[chua::acquisition::InvalidMeasurement],
    reservoirs: &BTreeSet<String>,
    start: NaiveDate,
    end: NaiveDate,
    zone: Tz,
) -> Result<OnsMonth, String> {
    let mut result = OnsMonth {
        reservoirs: BTreeMap::new(),
        non_hourly: 0,
        invalid_flows: BTreeMap::new(),
        conflicting_hours: BTreeSet::new(),
    };
    let mut rows =
        BTreeMap::<(String, NaiveDateTime), (NaiveDateTime, [Option<Option<f64>>; 2])>::new();
    let mut skipped = BTreeMap::<(String, NaiveDateTime), [usize; 2]>::new();
    for issue in invalid {
        if !reservoirs.contains(&issue.station)
            || !(start..=end).contains(&issue.at.with_timezone(&Sao_Paulo).date_naive())
        {
            continue;
        }
        if source_hour(issue.at, zone)?.is_some() {
            *result
                .invalid_flows
                .entry(issue.station.clone())
                .or_default() += 1;
        }
    }
    for batch in batches {
        let dataset = &batch.dataset;
        let station = dataset
            .station
            .as_ref()
            .ok_or("ONS source has no reservoir")?;
        if dataset.provider != "ons"
            || station.provider != "ons"
            || dataset.product != "hourly"
            || dataset.units != "m3/s"
            || dataset.statistic != "as_published"
            || !matches!(dataset.variable.as_str(), "inflow" | "outflow")
            || !batch.block.axes.is_empty()
        {
            return Err("inconsistent native ONS metadata".into());
        }
        if !reservoirs.contains(&station.code) {
            continue;
        }
        let component = usize::from(dataset.variable == "outflow");
        let aligned = chua::analysis::align_time(
            dataset,
            &batch.block,
            &chua::analysis::AlignmentOptions::new(
                Sao_Paulo.name().parse().map_err(|e| format!("{e}"))?,
            ),
        )
        .map_err(|e| e.to_string())?;
        for (time, value) in aligned.times.into_iter().zip(aligned.values) {
            let chua::analysis::AlignedTime::Instant { at, interval: None } = time else {
                return Err("expected native ONS instants".into());
            };
            let source = at.with_timezone(&Sao_Paulo).naive_local();
            if !(start..=end).contains(&source.date()) {
                continue;
            }
            let Some((source, hour)) = source_hour(at, zone)? else {
                skipped.entry((station.code.clone(), source)).or_default()[component] += 1;
                continue;
            };
            let value = if component == 1 && value.is_some_and(|v| v < 0.) {
                *result
                    .invalid_flows
                    .entry(station.code.clone())
                    .or_default() += 1;
                None
            } else {
                value
            };
            let row = rows
                .entry((station.code.clone(), source))
                .or_insert((hour, [None, None]));
            if row.1[component].is_some_and(|prior| prior != value) {
                result
                    .conflicting_hours
                    .insert((station.code.clone(), hour));
            } else {
                row.1[component] = Some(value);
            }
        }
    }
    result.non_hourly = skipped
        .values()
        .map(|counts| counts[0].max(counts[1]))
        .sum();
    let mut hours = BTreeMap::new();
    for ((id, _), (hour, values)) in rows {
        let values = (values[0].flatten(), values[1].flatten());
        if hours
            .insert((id.clone(), hour), values)
            .is_some_and(|prior| prior != values)
        {
            result.conflicting_hours.insert((id, hour));
        }
    }
    for ((id, local_hour), (inflow, outflow)) in hours {
        if !result.conflicting_hours.contains(&(id.clone(), local_hour)) {
            result.reservoirs.entry(id).or_default().push(OnsHour {
                local_hour,
                inflow,
                outflow,
            });
        }
    }
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ons_normalizes_day_end_and_distinguishes_zero_from_missing() {
        let input = b"id_reservatorio;din_instante;val_vazaoafluente;val_vazaodefluente\n\
            GAR ;2026-10-31 23:59:00;-5;0\n\
            GAR;2026-10-31 22:57:00;20;25\n\
            GAR;2026-11-01 01:00:00;2;3\n\
            GAR;2026-10-31 04:00:00;2;\n\
            GRFURN;2026-10-31 05:00:00;19;-625\n\
            GRFURN;2026-10-31 06:00:00;15;3\n";
        let date = "2026-10-31".parse().unwrap();
        let month = parse_ons(
            input,
            &BTreeSet::from(["GAR".into(), "GRFURN".into()]),
            date,
            date,
            Sao_Paulo,
        )
        .unwrap();
        assert_eq!(month.non_hourly, 1);
        let rows = &month.reservoirs["GAR"];
        let midnight = rows
            .iter()
            .find(|row| row.local_hour == "2026-11-01T00:00:00".parse().unwrap())
            .unwrap();
        assert_eq!(midnight.inflow, Some(-5.0));
        assert_eq!(midnight.outflow, Some(0.0));
        assert_eq!(
            rows.iter()
                .find(|row| row.local_hour.hour() == 4)
                .unwrap()
                .outflow,
            None
        );
        assert_eq!(month.invalid_flows, BTreeMap::from([("GRFURN".into(), 1)]));
        let rows = &month.reservoirs["GRFURN"];
        assert_eq!(rows[0].inflow, Some(19.0));
        assert_eq!(rows[0].outflow, None);
        assert_eq!(rows[1].outflow, Some(3.0));
    }
}
