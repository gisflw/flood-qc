use super::{
    IntervalAxis, ObservationError, ObservationInputs, ObservationSample, ObservationSeries,
    ObservationValue, Station,
};
use chrono::{TimeZone, Timelike};
use chua::analysis::{AlignedTime, AlignmentOptions, align_time};
use chua::store::{Collection, Selection, TimeBasis, Timezone};
use std::{collections::BTreeSet, path::Path};

/// Read an explicit station selection from an independently maintained collection.
/// Selected labels declare interval ends; source values remain in Chua.
pub fn read_chua_station_rainfall(
    collection: &Path,
    datasets: &[String],
    timeline: &IntervalAxis,
) -> Result<ObservationInputs, ObservationError> {
    let fail =
        |message: String| ObservationError(format!("Chua {}: {message}", collection.display()));
    timeline.validate().map_err(|e| fail(e.to_string()))?;
    let zone: chrono_tz::Tz = timeline
        .time_zone
        .parse()
        .map_err(|e: chrono_tz::ParseError| fail(e.to_string()))?;
    if datasets.is_empty() {
        return Err(fail("select at least one rainfall dataset".into()));
    }
    let source = Collection::open(collection).map_err(|e| fail(e.to_string()))?;
    let mut inputs = ObservationInputs::default();
    let mut stations = BTreeSet::new();
    let mut ids = BTreeSet::new();
    for id in datasets {
        if !ids.insert(id) {
            return Err(fail(format!("duplicate dataset {id}")));
        }
        let dataset = source.dataset(id).map_err(|e| fail(e.to_string()))?;
        if dataset.variable != "rain"
            || dataset.units != "mm"
            || dataset.statistic != "total"
            || dataset.attributes.get("interval").map(String::as_str) != Some("hourly")
            || dataset
                .attributes
                .get("cadence_seconds")
                .map(String::as_str)
                != Some("3600")
            || dataset
                .attributes
                .get("timestamp_position")
                .is_some_and(|p| p != "interval_end")
        {
            return Err(fail(format!(
                "{id}: requires hourly rain/mm/total, cadence_seconds=3600 and interval-end labels"
            )));
        }
        let station = dataset
            .station
            .as_ref()
            .ok_or_else(|| fail(format!("{id}: requires station metadata")))?;
        let station_id = format!("{}:{}", station.provider, station.code);
        if !stations.insert(station_id.clone()) {
            return Err(fail(format!(
                "{station_id}: select only one rainfall dataset per station"
            )));
        }
        let (Some(latitude), Some(longitude)) = (station.latitude, station.longitude) else {
            return Err(fail(format!("{id}: station coordinates required")));
        };
        if !latitude.is_finite()
            || !longitude.is_finite()
            || !(-90.0..=90.0).contains(&latitude)
            || !(-180.0..=180.0).contains(&longitude)
        {
            return Err(fail(format!("{id}: invalid station coordinates")));
        }
        // Bound reads in the dataset's native time basis; Chua keeps its own shared
        // read lease while replacing overlapping artifacts.
        let label = |at: chrono::NaiveDateTime| -> Result<String, ObservationError> {
            let instant = zone
                .from_local_datetime(&at)
                .single()
                .ok_or_else(|| fail(format!("ambiguous operation hour {at}")))?;
            match &dataset.time_basis {
                TimeBasis::OffsetTimestamps => Ok(instant.to_utc().to_rfc3339()),
                TimeBasis::LocalDateTime {
                    timezone: Timezone::FixedOffset(seconds),
                } => {
                    let offset = chrono::FixedOffset::east_opt(*seconds)
                        .ok_or_else(|| fail("invalid source offset".into()))?;
                    Ok(instant
                        .with_timezone(&offset)
                        .naive_local()
                        .format("%Y-%m-%dT%H:%M:%S")
                        .to_string())
                }
                TimeBasis::LocalDateTime {
                    timezone: Timezone::Iana(source_zone),
                } => Ok(instant
                    .with_timezone(source_zone)
                    .naive_local()
                    .format("%Y-%m-%dT%H:%M:%S")
                    .to_string()),
                TimeBasis::CalendarDate { .. } => {
                    Err(fail(format!("{id}: date-only rainfall is unsupported")))
                }
            }
        };
        let first = timeline
            .bounds
            .first()
            .ok_or_else(|| fail("empty rainfall interval".into()))?
            .end;
        let last = timeline
            .bounds
            .last()
            .ok_or_else(|| fail("empty rainfall interval".into()))?
            .end;
        let block = source
            .read(
                id,
                &Selection {
                    start: Some(label(first)?),
                    end: Some(label(last)?),
                    ..Selection::default()
                },
            )
            .map_err(|e| fail(e.to_string()))?;
        if !block.axes.is_empty() {
            return Err(fail(format!(
                "{id}: station rainfall must have no numeric axes"
            )));
        }
        inputs.stations.push(Station {
            station_id: station_id.clone(),
            provider_code: station.provider.clone(),
            station_code: station.code.clone(),
            name: station.name.clone().unwrap_or_else(|| station.code.clone()),
            latitude: Some(latitude),
            longitude: Some(longitude),
        });
        inputs.series.push(ObservationSeries {
            series_id: id.clone(),
            station_id,
            variable: "rain".into(),
            state: "raw".into(),
            unit: "mm".into(),
            interval_seconds: Some(3600),
            created_at: first,
        });
        let aligned = align_time(
            &dataset,
            &block,
            &AlignmentOptions::new(Timezone::Iana(zone)),
        )
        .map_err(|e| fail(e.to_string()))?;
        for (time, value) in aligned.times.iter().zip(aligned.values) {
            let AlignedTime::Instant { at, interval } = time else {
                return Err(fail(format!("{id}: date-only rainfall is unsupported")));
            };
            if interval
                .as_ref()
                .is_some_and(|b| b.end != *at || b.end - b.start != chrono::Duration::hours(1))
            {
                return Err(fail(format!(
                    "{id}: source intervals differ from the selected hourly interval-end interpretation"
                )));
            }
            let observed_at = at.naive_local();
            if observed_at.minute() != 0
                || observed_at.second() != 0
                || observed_at.nanosecond() != 0
                || zone.from_local_datetime(&observed_at).single().is_none()
                || value.is_some_and(|v| !v.is_finite() || v < 0.0)
            {
                return Err(fail(format!("{id}: invalid hourly rain at {at}")));
            }
            inputs.samples.push(ObservationSample {
                series_id: id.clone(),
                observed_at,
                value: value.map(ObservationValue::RainMm),
            });
        }
    }
    inputs
        .stations
        .sort_by(|a, b| a.station_id.cmp(&b.station_id));
    Ok(inputs)
}
