//! The boundary between Chua's provider-native data and Ops canonical values.
use chrono::{DateTime, NaiveDateTime, Timelike, Utc};
use chrono_tz::Tz;
use chua::acquisition::Batch;
use chua::analysis::{
    AlignedTime, AlignmentOptions, TemporalMethod, TemporalNormalizer, TemporalOptions,
    TimeInterval,
};
use chua::store::{Block, Dataset, TimeBasis};
use std::collections::BTreeMap;

pub(super) type Readings = BTreeMap<DateTime<Utc>, Option<f64>>;

pub(super) fn rows(
    batches: &[Batch],
    provider: &str,
    station: &str,
    product: &str,
    variable: &str,
    units: &str,
) -> Result<Readings, String> {
    let mut rows = Readings::new();
    for batch in batches {
        let dataset = &batch.dataset;
        if dataset.provider != provider
            || !dataset
                .station
                .as_ref()
                .is_some_and(|s| s.provider == provider && s.code == station)
            || dataset.product != product
            || dataset.variable != variable
            || dataset.units != units
            || dataset.statistic != "as_published"
            || !batch.block.axes.is_empty()
        {
            return Err("inconsistent native station metadata".into());
        }
        let aligned = chua::analysis::align_time(
            dataset,
            &batch.block,
            &AlignmentOptions::new(chua::store::Timezone::utc()),
        )
        .map_err(|e| e.to_string())?;
        for (time, value) in aligned.times.into_iter().zip(aligned.values) {
            let AlignedTime::Instant { at, interval: None } = time else {
                return Err("expected native station instants".into());
            };
            let at = at.to_utc();
            if rows.insert(at, value).is_some_and(|prior| prior != value) {
                return Err(format!("conflicting native station readings at {at}"));
            }
        }
    }
    Ok(rows)
}

pub(super) fn hour_end(at: DateTime<Utc>) -> Result<DateTime<Utc>, String> {
    let floor = at
        .with_minute(0)
        .unwrap()
        .with_second(0)
        .unwrap()
        .with_nanosecond(0)
        .unwrap();
    if at == floor {
        Ok(at)
    } else {
        floor
            .checked_add_signed(chrono::Duration::hours(1))
            .ok_or_else(|| "hour label overflow".into())
    }
}

pub(super) fn hourly(
    readings: Readings,
    zone: Tz,
    method: TemporalMethod,
) -> Result<Vec<(NaiveDateTime, Option<f64>)>, String> {
    let Some((&first, _)) = readings.first_key_value() else {
        return Ok(vec![]);
    };
    let last = *readings.last_key_value().unwrap().0;
    let start = hour_end(first)? - chrono::Duration::hours(1);
    let end = hour_end(last)?;
    let present = readings
        .keys()
        .map(|at| hour_end(*at))
        .collect::<Result<std::collections::BTreeSet<_>, _>>()?;
    let dataset = Dataset {
        id: "ops/points".into(),
        provider: "ops".into(),
        product: "points".into(),
        station: None,
        variable: "rain".into(),
        units: "mm".into(),
        statistic: "as_published".into(),
        time_basis: TimeBasis::OffsetTimestamps,
        attributes: Default::default(),
    };
    let (times, values) = readings
        .into_iter()
        .map(|(at, value)| (at.to_rfc3339(), value))
        .unzip();
    let block = Block {
        times,
        values,
        axes: vec![],
    };
    let mut options = TemporalOptions::new(
        TimeInterval {
            start: start.fixed_offset(),
            end: end.fixed_offset(),
        },
        method,
    );
    options.target_timezone = zone
        .name()
        .parse::<chua::store::Timezone>()
        .map_err(|e| e.to_string())?;
    let mut result = Vec::new();
    let mut emit = |normalized: chua::analysis::NormalizedBlock| {
        for (interval, value) in normalized.intervals.into_iter().zip(normalized.values) {
            if present.contains(&interval.end.to_utc()) {
                result.push((
                    super::local_hour(interval.end.to_utc(), zone)
                        .map_err(std::io::Error::other)?,
                    value,
                ));
            }
        }
        Ok(())
    };
    let mut engine = TemporalNormalizer::new(&dataset, &[], &options).map_err(|e| e.to_string())?;
    engine
        .push(&dataset, &block, &mut emit)
        .map_err(|e| e.to_string())?;
    engine.finish(&mut emit).map_err(|e| e.to_string())?;
    Ok(result)
}
