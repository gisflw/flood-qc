use crate::store::{
    DatasetSource, GridSeries, IntervalAxis, Provenance, RegularGridSpec, TimeInterval,
};
use chrono::{DateTime, Duration, Utc};
use chrono_tz::Tz;
use serde::Serialize;
use std::collections::BTreeSet;

pub(crate) struct NormalizedImerg {
    pub(crate) series: GridSeries,
    pub(crate) sources: Vec<DatasetSource>,
    _source_artifacts: Vec<chua::acquisition::SourceArtifact>,
}

#[derive(Serialize)]
struct ImergProcessing {
    product: &'static str,
    operation_timezone: &'static str,
    half_hour_rate_units: &'static str,
    hour_depth: &'static str,
    missing: &'static str,
    granule_sha256: Vec<(String, String)>,
}

pub(crate) fn normalize_native_imerg(
    mut sources: Vec<chua::acquisition::NativeSource>,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    bbox: [f64; 4],
    zone: Tz,
) -> Result<NormalizedImerg, String> {
    use chua::acquisition::{Source, SourceKind};
    use chua::analysis::{TemporalMethod, TemporalNormalizer, TemporalOptions};
    let source_artifacts = sources
        .iter()
        .flat_map(|source| source.source_artifacts.iter().cloned())
        .collect();
    sources.retain(|source| source.receipt.kind == SourceKind::Data);
    if end - start != Duration::days(1) || sources.len() != 48 {
        return Err("IMERG requires 48 half-hour sources for a complete UTC day".into());
    }
    sources.sort_by_key(|source| source.receipt.intervals.first().map(|i| i.start));
    let mut identities = BTreeSet::new();
    for (index, source) in sources.iter().enumerate() {
        let at = start + Duration::minutes(index as i64 * 30);
        let receipt = &source.receipt;
        let [interval] = receipt.intervals.as_slice() else {
            return Err("IMERG source must declare one half-hour interval".into());
        };
        if receipt.source != Source::Imerg
            || interval.start != at
            || interval.end != at + Duration::minutes(30)
            || !identities.insert(receipt.identity.as_str())
            || source.batches.len() != 1
        {
            return Err("IMERG source identity or half-hour coverage differs".into());
        }
        let batch = &source.batches[0];
        if batch.dataset.provider != "nasa"
            || batch.dataset.product != "imerg-early-v07"
            || batch.dataset.variable != "precipitation_rate"
            || batch.dataset.units != "mm/hr"
            || batch.dataset.statistic != "mean"
            || batch.dataset.station.is_some()
            || batch.block.times.len() != 1
            || batch.block.times[0].parse::<DateTime<Utc>>().ok() != Some(at)
            || batch.block.values.iter().flatten().any(|v| *v < 0.)
        {
            return Err("inconsistent native IMERG measurement metadata".into());
        }
    }
    let first = &sources[0].batches[0];
    let [lat, lon] = first.block.axes.as_slice() else {
        return Err("IMERG requires latitude and longitude axes".into());
    };
    if lat.name != "latitude"
        || lat.units != "degrees_north"
        || lon.name != "longitude"
        || lon.units != "degrees_east"
        || lat.values.is_empty()
        || lon.values.is_empty()
    {
        return Err("invalid native IMERG axes".into());
    }
    let grid = RegularGridSpec {
        requested_bbox: bbox,
        resolution_degrees: 0.1,
        effective_bbox: [
            lon.values[0] - 0.05,
            lat.values[0] - 0.05,
            lon.values[lon.values.len() - 1] + 0.05,
            lat.values[lat.values.len() - 1] + 0.05,
        ],
        latitudes: lat.values.clone(),
        longitudes: lon.values.clone(),
    };
    grid.validate().map_err(|e| e.to_string())?;
    let mut options = TemporalOptions::new(
        chua::analysis::TimeInterval {
            start: start.fixed_offset(),
            end: end.fixed_offset(),
        },
        TemporalMethod::Integrate,
    );
    options.output_units = Some("mm".into());
    options.require_complete_intervals = true;
    let mut engine = TemporalNormalizer::new(&first.dataset, &first.block.axes, &options)
        .map_err(|e| e.to_string())?;
    let mut intervals = vec![];
    let mut values = vec![];
    for source in &sources {
        let batch = &source.batches[0];
        engine
            .push(&batch.dataset, &batch.block, |block| {
                intervals.extend(block.intervals);
                values.extend(block.values);
                Ok(())
            })
            .map_err(|e| e.to_string())?;
    }
    engine
        .finish(|block| {
            intervals.extend(block.intervals);
            values.extend(block.values);
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    let source_ids = sources
        .iter()
        .map(|source| source.receipt.identity.clone())
        .collect::<Vec<_>>();
    let checksums = sources
        .iter()
        .map(|source| {
            (
                source.receipt.identity.clone(),
                source.receipt.sha256.clone(),
            )
        })
        .collect::<Vec<_>>();
    let receipts = sources
        .into_iter()
        .map(|source| {
            let interval = &source.receipt.intervals[0];
            DatasetSource {
                provider: "nasa".into(),
                source_id: source.receipt.identity,
                sha256: source.receipt.sha256,
                byte_length: source.receipt.byte_length,
                request_start: Some(interval.start.to_rfc3339()),
                request_end: Some(interval.end.to_rfc3339()),
            }
        })
        .collect();
    let series = GridSeries {
        timeline: IntervalAxis {
            time_zone: "UTC".into(),
            bounds: intervals
                .into_iter()
                .map(|i| TimeInterval {
                    start: i.start.naive_utc(),
                    end: i.end.naive_utc(),
                })
                .collect(),
        },
        grid,
        valid: values.iter().map(Option::is_some).collect(),
        values: values.into_iter().map(|v| v.unwrap_or(f64::NAN)).collect(),
        provenance: Provenance {
            source_ids,
            processing: serde_json::to_value(ImergProcessing {
                product: "GPM_3IMERGHHE.07",
                operation_timezone: zone.name(),
                half_hour_rate_units: "mm/hr",
                hour_depth: "sum of both half-hour rates multiplied by 0.5 hours",
                missing: "missing if either half hour is missing at the cell",
                granule_sha256: checksums,
            })
            .map_err(|error| error.to_string())?,
        },
    };
    series.validate().map_err(|e| e.to_string())?;
    Ok(NormalizedImerg {
        series,
        sources: receipts,
        _source_artifacts: source_artifacts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeDelta;
    use rust_hdf5::H5File;
    use std::{collections::BTreeMap, path::Path};
    fn imerg_catalog(
        bytes: &[u8],
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<
        BTreeMap<DateTime<Utc>, chua::acquisition::providers::nasa::imerg_early::ImergGranule>,
        String,
    > {
        let granules =
            chua::acquisition::providers::nasa::imerg_early::parse_catalog(bytes, start, end)?;
        let mut at = start;
        while at < end {
            if !granules.contains_key(&at) {
                return Err("missing IMERG half hour".into());
            }
            at += Duration::minutes(30);
        }
        Ok(granules)
    }
    struct ImergField {
        grid: RegularGridSpec,
        rates: Vec<Option<f64>>,
    }
    fn read_imerg_granule(path: &Path, bbox: [f64; 4]) -> Result<ImergField, String> {
        let field =
            chua::acquisition::providers::nasa::imerg_early::read_imerg_granule(path, bbox)?;
        let grid = RegularGridSpec {
            requested_bbox: bbox,
            resolution_degrees: 0.1,
            effective_bbox: [
                field.longitudes[0] - 0.05,
                field.latitudes[0] - 0.05,
                field.longitudes[field.longitudes.len() - 1] + 0.05,
                field.latitudes[field.latitudes.len() - 1] + 0.05,
            ],
            latitudes: field.latitudes,
            longitudes: field.longitudes,
        };
        Ok(ImergField {
            grid,
            rates: field.rates,
        })
    }
    fn imerg_hour_depth<'a>(
        first: &'a ImergField,
        second: &'a ImergField,
    ) -> Result<impl Iterator<Item = Option<f64>> + 'a, String> {
        if first.grid != second.grid {
            return Err("IMERG grids differ".into());
        }
        Ok(first
            .rates
            .iter()
            .zip(&second.rates)
            .map(|(a, b)| a.zip(*b).map(|(a, b)| (a + b) * 0.5)))
    }

    use serde_json::{Map, Value};

    #[test]
    fn discovery_requires_both_halves_and_a_trusted_data_link() {
        let start: DateTime<Utc> = "2026-11-22T00:00:00Z".parse().unwrap();
        let end = start + TimeDelta::hours(1);
        let entry = |minute, end_minute, offset| {
            let id = format!(
                "3B-HHR-E.MS.MRG.3IMERG.20261122-S00{minute}00-E00{end_minute}59.{offset}.V07C.HDF5"
            );
            let link = |href: String| {
                BTreeMap::from([
                    (
                        "rel",
                        String::from("http://esipfed.org/ns/fedsearch/1.1/data#"),
                    ),
                    ("href", href),
                ])
            };
            let links = [
                link(format!("https://example.org/{id}")),
                link(format!(
                    "https://data.gesdisc.earthdata.nasa.gov/data/GPM_L3/GPM_3IMERGHHE.07/2026/326/{id}"
                )),
            ];
            Value::Object(Map::from_iter([
                ("producer_granule_id".into(), Value::from(id)),
                (
                    "time_start".into(),
                    Value::from(format!("2026-11-22T00:{minute}:00.000Z")),
                ),
                (
                    "time_end".into(),
                    Value::from(format!("2026-11-22T00:{end_minute}:59.999Z")),
                ),
                ("links".into(), serde_json::to_value(links).unwrap()),
            ]))
        };
        let first = entry("00", "29", "0000");
        let second = entry("30", "59", "0030");
        let catalog = |entries| {
            serde_json::to_vec(&BTreeMap::from([(
                "feed",
                BTreeMap::from([("entry", entries)]),
            )]))
            .unwrap()
        };
        let granules =
            imerg_catalog(&catalog(vec![second.clone(), first.clone()]), start, end).unwrap();
        assert_eq!(
            granules[&start].url.host_str(),
            Some("data.gesdisc.earthdata.nasa.gov")
        );
        let partial = catalog(vec![first.clone()]);
        assert!(imerg_catalog(&partial, start, end).is_err());
        let mut untrusted = first;
        untrusted["links"].as_array_mut().unwrap().pop();
        let unexpected_host = catalog(vec![untrusted, second]);
        assert!(imerg_catalog(&unexpected_host, start, end).is_err());
    }

    fn native_imerg(path: &Path, cells: [f32; 4]) {
        let file = H5File::create(path).unwrap();
        let group = file.create_group("Grid").unwrap();
        for (name, size, origin) in [("lon", 3600, -179.95), ("lat", 1800, -89.95)] {
            let values = (0..size)
                .map(|i| (origin + i as f64 * 0.1) as f32)
                .collect::<Vec<_>>();
            group
                .new_dataset::<f32>()
                .shape([size])
                .create(name)
                .unwrap()
                .write_raw(&values)
                .unwrap();
        }
        let rates = group
            .new_dataset::<f32>()
            .shape([1, 3600, 1800])
            .chunk(&[1, 64, 64])
            .deflate(1)
            .create("precipitation")
            .unwrap();
        rates
            .new_attr::<u8>()
            .create("Units")
            .unwrap()
            .write_string("mm/hr")
            .unwrap();
        rates
            .new_attr::<f32>()
            .create("_FillValue")
            .unwrap()
            .write_numeric(&-9999.9_f32)
            .unwrap();
        rates
            .write_slice(
                &[0, 0, 0],
                &[1, 2, 2],
                &[cells[0], cells[2], cells[1], cells[3]],
            )
            .unwrap();
        file.close().unwrap();
    }

    #[test]
    fn native_grid_crop_transposes_and_requires_two_valid_rates() {
        let bbox = [-180.0, -90.0, -179.8, -89.8];
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.HDF5");
        let second = dir.path().join("second.HDF5");
        native_imerg(&first, [0.0, 4.0, -9999.9, 16.0]);
        native_imerg(&second, [0.0, 8.0, 32.0, -9999.9]);
        let first = read_imerg_granule(&first, bbox).unwrap();
        let second = read_imerg_granule(&second, bbox).unwrap();
        assert_eq!(first.grid.latitudes.len(), 2);
        assert_eq!(first.grid.longitudes.len(), 2);
        assert_eq!(first.rates, [Some(0.0), Some(4.0), None, Some(16.0)]);
        assert_eq!(
            imerg_hour_depth(&first, &second)
                .unwrap()
                .collect::<Vec<_>>(),
            [Some(0.0), Some(6.0), None, None]
        );
    }

    #[test]
    fn full_native_day_publishes_48_receipts_masks_missing_halves_and_replays_without_raw() {
        use chrono::TimeZone;
        std::fs::create_dir_all("runs").unwrap();
        let directory = tempfile::tempdir_in("runs").unwrap();
        crate::store::ObservationStore::create(
            &directory.path().join("assets/registry.sqlite"),
            "UTC",
        )
        .unwrap();
        let scratch = directory.path().join("scratch");
        let first = directory.path().join("first.HDF5");
        let second = directory.path().join("second.HDF5");
        native_imerg(&first, [0., 4., -9999.9, 16.]);
        native_imerg(&second, [0., 8., 32., -9999.9]);
        let start = Utc.with_ymd_and_hms(2026, 11, 22, 0, 0, 0).unwrap();
        let end = start + Duration::days(1);
        let bbox = [-180., -90., -179.8, -89.8];
        let mut sources = Vec::new();
        for index in 0..48 {
            let mut request = chua::acquisition::Request::new(
                chua::acquisition::Source::Imerg,
                chua::acquisition::DateRange::new(start.date_naive(), start.date_naive()).unwrap(),
            );
            request.bbox = Some(bbox);
            request.cycle = Some(start + Duration::minutes(index * 30));
            chua::acquisition::import_native(
                &request,
                if index % 2 == 0 { &first } else { &second },
                &format!("granule-{index:02}"),
                &scratch,
                |source| {
                    sources.push(source);
                    Ok(())
                },
            )
            .unwrap();
        }
        assert!(
            normalize_native_imerg(sources[..47].to_vec(), start, end, bbox, chrono_tz::UTC)
                .is_err()
        );
        let mut duplicate = sources.clone();
        duplicate[47].receipt.identity = duplicate[0].receipt.identity.clone();
        assert!(normalize_native_imerg(duplicate, start, end, bbox, chrono_tz::UTC).is_err());
        let normalized = normalize_native_imerg(
            sources.clone(),
            start,
            end,
            bbox,
            chrono_tz::America::Sao_Paulo,
        )
        .unwrap();
        assert_eq!(normalized.series.timeline.bounds.len(), 24);
        assert_eq!(normalized.series.valid[..4], [true, true, false, false]);
        assert_eq!(normalized.series.values[..2], [0., 6.]);
        assert_eq!(normalized.sources.len(), 48);
        assert!(
            normalized
                .sources
                .iter()
                .all(|s| s.byte_length > 0 && s.sha256.len() == 64)
        );
        let canonical = directory.path().join("day.nc");
        crate::store::write_grid_series(&canonical, &normalized.series).unwrap();
        let id = crate::store::register_imerg_day_with_sources(
            directory.path(),
            &canonical,
            normalized.sources.clone(),
        )
        .unwrap();
        let retry = crate::store::register_imerg_day_with_sources(
            directory.path(),
            &canonical,
            normalized.sources.clone(),
        )
        .unwrap();
        assert_eq!(retry, id);
        native_imerg(&first, [0., 12., -9999.9, 16.]);
        let mut revised_sources = sources.clone();
        let mut request = chua::acquisition::Request::new(
            chua::acquisition::Source::Imerg,
            chua::acquisition::DateRange::new(start.date_naive(), start.date_naive()).unwrap(),
        );
        request.bbox = Some(bbox);
        request.cycle = Some(start);
        chua::acquisition::import_native(&request, &first, "granule-00", &scratch, |source| {
            revised_sources[0] = source;
            Ok(())
        })
        .unwrap();
        let revised = normalize_native_imerg(
            revised_sources,
            start,
            end,
            bbox,
            chrono_tz::America::Sao_Paulo,
        )
        .unwrap();
        let revised_canonical = directory.path().join("day-revised.nc");
        crate::store::write_grid_series(&revised_canonical, &revised.series).unwrap();
        let revised_id = crate::store::register_imerg_day_with_sources(
            directory.path(),
            &revised_canonical,
            revised.sources.clone(),
        )
        .unwrap();
        assert_ne!(revised_id, id);
        assert_eq!(
            crate::store::registered_imerg(directory.path(), &revised_id)
                .unwrap()
                .values[..2],
            [0., 10.]
        );
        drop((normalized, revised, sources));
        assert_eq!(std::fs::read_dir(&scratch).unwrap().count(), 0);
        std::fs::remove_file(first).unwrap();
        std::fs::remove_file(second).unwrap();
        std::fs::remove_file(canonical).unwrap();
        std::fs::remove_file(revised_canonical).unwrap();
        let replay = crate::store::registered_imerg(directory.path(), &id).unwrap();
        assert_eq!(replay.valid[..4], [true, true, false, false]);
        assert_eq!(replay.values[..2], [0., 6.]);
        assert_eq!(replay.provenance.source_ids.len(), 48);
    }
}
