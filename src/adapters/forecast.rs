use std::path::Path;

use crate::store::{ForecastProvider, ForecastSource, GridSeries};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug)]
pub enum NormalizationError {
    Io(std::io::Error),
    Format(String),
    UnsupportedProduct(String),
    Metadata(String),
    CycleMismatch(String),
    GridMismatch(String),
    ConflictingDuplicate(String),
    Coverage(String),
    InvalidRequest(String),
}
impl std::fmt::Display for NormalizationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for NormalizationError {}
impl From<std::io::Error> for NormalizationError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NormalizationRequest {
    pub provider: ForecastProvider,
    pub model: String,
    pub product: String,
    pub cycle_utc: DateTime<Utc>,
    pub operation_timezone: chrono_tz::Tz,
    pub crop_bbox: [f64; 4],
}
#[derive(Clone, Debug)]
pub struct ForecastMessageEvidence {
    pub band: usize,
    pub start_lead_seconds: i64,
    pub end_lead_seconds: i64,
    pub product_template: u16,
    pub units: String,
    pub selected: bool,
    pub metadata: Vec<(String, String)>,
}
#[derive(Clone, Debug)]
pub struct NormalizedForecast {
    pub source: ForecastSource,
    pub native: GridSeries,
    pub messages: Vec<ForecastMessageEvidence>,
    pub clipped_negative_count: usize,
    pub clipped_negative_total_mm: f64,
    _source_artifacts: Vec<chua::acquisition::SourceArtifact>,
}

#[derive(Serialize)]
struct ForecastProcessing<'a> {
    normalization: &'a NormalizationRequest,
    clipped_negative_count: usize,
    clipped_negative_total_mm: f64,
    selected_message_count: usize,
    ignored_message_count: usize,
    duplicate_message_count: usize,
}

pub fn normalize_saved_forecast(
    path: &Path,
    request: &NormalizationRequest,
    scratch: &Path,
) -> Result<NormalizedForecast, NormalizationError> {
    let source = match request.provider {
        ForecastProvider::Ecmwf => chua::acquisition::Source::Ecmwf,
        ForecastProvider::Noaa => chua::acquisition::Source::Noaa,
    };
    let range = chua::acquisition::DateRange::new(
        request.cycle_utc.date_naive(),
        request.cycle_utc.date_naive(),
    )
    .map_err(|e| NormalizationError::InvalidRequest(e.to_string()))?;
    let mut native = chua::acquisition::Request::new(source, range);
    native.bbox = Some(request.crop_bbox);
    let mut sources = vec![];
    chua::acquisition::import_native(
        &native,
        path,
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("user-grib2"),
        scratch,
        |source| {
            sources.push(source);
            Ok(())
        },
    )
    .map_err(|e| {
        if e.message.contains("grid") {
            NormalizationError::GridMismatch(e.message)
        } else {
            NormalizationError::Format(e.message)
        }
    })?;
    normalize_native_forecast(sources, request)
}

pub(crate) fn normalize_native_forecast(
    sources: Vec<chua::acquisition::NativeSource>,
    request: &NormalizationRequest,
) -> Result<NormalizedForecast, NormalizationError> {
    use crate::store::{
        DatasetSource, ForecastSourceFile, ForecastSourceInterval, IntervalAxis, Provenance,
        RegularGridSpec, TimeInterval,
    };
    use chua::analysis::{TemporalMethod, TemporalNormalizer, TemporalOptions};
    use std::collections::BTreeMap;
    let invalid = |s: &str| NormalizationError::Metadata(s.into());
    if request.product != "fc"
        || !matches!(
            (request.provider, request.model.as_str()),
            (ForecastProvider::Ecmwf, "ifs") | (ForecastProvider::Noaa, "gfs")
        )
    {
        return Err(NormalizationError::UnsupportedProduct(
            "provider/model/product mismatch".into(),
        ));
    }
    let [west, south, east, north] = request.crop_bbox;
    if !request.crop_bbox.iter().all(|v| v.is_finite())
        || west >= east
        || south >= north
        || west < -180.
        || east > 180.
        || south < -90.
        || north > 90.
    {
        return Err(NormalizationError::InvalidRequest(
            "invalid crop bbox".into(),
        ));
    }
    let provider = match request.provider {
        ForecastProvider::Ecmwf => "ecmwf",
        ForecastProvider::Noaa => "noaa",
    };
    let expected_units = match request.provider {
        ForecastProvider::Ecmwf => "m",
        ForecastProvider::Noaa => "kg m^-2",
    };
    let source_artifacts = sources
        .iter()
        .flat_map(|source| source.source_artifacts.iter().cloned())
        .collect();
    let mut files = vec![];
    let mut cumulative = BTreeMap::new();
    let mut messages = vec![];
    let mut grid = None;
    let mut duplicate_count = 0usize;
    for source in sources {
        for receipt in source
            .supporting_receipts
            .into_iter()
            .chain(std::iter::once(source.receipt))
        {
            let expected_source = match request.provider {
                ForecastProvider::Ecmwf => chua::acquisition::Source::Ecmwf,
                ForecastProvider::Noaa => chua::acquisition::Source::Noaa,
            };
            if receipt.source != expected_source
                || receipt
                    .cycle
                    .is_some_and(|cycle| cycle != request.cycle_utc)
            {
                return Err(invalid("inconsistent native forecast source receipt"));
            }
            files.push(ForecastSourceFile {
                source: DatasetSource {
                    provider: provider.into(),
                    source_id: receipt.identity,
                    sha256: receipt.sha256,
                    byte_length: receipt.byte_length,
                    request_start: Some(receipt.request_range.start.to_string()),
                    request_end: Some(receipt.request_range.end.to_string()),
                },
                kind: match receipt.kind {
                    chua::acquisition::SourceKind::Data => crate::store::ForecastFileKind::Data,
                    chua::acquisition::SourceKind::Catalog => {
                        crate::store::ForecastFileKind::Metadata
                    }
                },
                request_bbox: receipt.request_bbox,
                lead_hours: receipt.lead_hours,
                intervals: receipt
                    .intervals
                    .into_iter()
                    .map(|i| ForecastSourceInterval {
                        start: i.start,
                        end: i.end,
                    })
                    .collect(),
            });
        }
        for mut batch in source.batches {
            let dataset = &batch.dataset;
            if dataset.provider != provider
                || dataset.product != request.model
                || dataset.variable != "rain"
                || dataset.units != expected_units
                || dataset.statistic != "accumulation"
                || dataset.station.is_some()
                || dataset.time_basis != chua::store::TimeBasis::OffsetTimestamps
            {
                return Err(invalid("inconsistent native forecast measurement metadata"));
            }
            let cycle = dataset
                .attributes
                .get("cycle")
                .ok_or_else(|| invalid("missing native cycle"))?
                .parse::<DateTime<Utc>>()
                .map_err(|e| NormalizationError::Metadata(e.to_string()))?;
            if cycle != request.cycle_utc {
                return Err(NormalizationError::CycleMismatch(
                    "native forecast cycle differs".into(),
                ));
            }
            let origin = dataset
                .attributes
                .get("interval_start")
                .ok_or_else(|| invalid("missing native accumulation origin"))?
                .parse::<DateTime<Utc>>()
                .map_err(|e| NormalizationError::Metadata(e.to_string()))?;
            if origin < cycle || batch.block.times.len() != 1 {
                return Err(invalid("invalid native accumulation interval"));
            }
            let end = batch.block.times[0]
                .parse::<DateTime<Utc>>()
                .map_err(|e| NormalizationError::Metadata(e.to_string()))?;
            if end < origin {
                return Err(invalid("reversed native accumulation interval"));
            }
            let start_seconds = (origin - cycle).num_seconds();
            let end_seconds = (end - cycle).num_seconds();
            let selected = origin == cycle;
            messages.push(ForecastMessageEvidence {
                band: messages.len() + 1,
                start_lead_seconds: start_seconds,
                end_lead_seconds: end_seconds,
                product_template: 8,
                units: dataset.units.clone(),
                selected,
                metadata: dataset
                    .attributes
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
            });
            let (spec, values) = canonical_grid(&batch.dataset, &batch.block, request.crop_bbox)?;
            if grid.as_ref().is_some_and(|old| old != &spec) {
                return Err(NormalizationError::GridMismatch(
                    "native forecast grids disagree".into(),
                ));
            }
            grid.get_or_insert(spec);
            if !selected {
                continue;
            }
            batch.block.axes = vec![
                chua::store::Axis {
                    name: "latitude".into(),
                    units: "degrees_north".into(),
                    values: grid.as_ref().unwrap().latitudes.clone(),
                },
                chua::store::Axis {
                    name: "longitude".into(),
                    units: "degrees_east".into(),
                    values: grid.as_ref().unwrap().longitudes.clone(),
                },
            ];
            batch.block.values = values;
            if let Some(prior) = cumulative.get(&end_seconds) {
                let prior: &chua::acquisition::Batch = prior;
                duplicate_count += 1;
                // Meaning, native interval and physical grid were checked above.
                // Provider dataset IDs are descriptive hints, not measurement identity.
                if prior.block.values != batch.block.values {
                    return Err(NormalizationError::ConflictingDuplicate(format!(
                        "lead {end_seconds} seconds"
                    )));
                }
            } else {
                cumulative.insert(end_seconds, batch);
            }
        }
    }
    let grid: RegularGridSpec =
        grid.ok_or_else(|| NormalizationError::Coverage("no forecast fields".into()))?;
    if cumulative.is_empty() {
        return Err(NormalizationError::Coverage(
            "no start-zero cumulative fields".into(),
        ));
    }
    let settings = serde_json::to_value(request).map_err(|e| invalid(&e.to_string()))?;
    let mut random = [0u8; 32];
    getrandom::fill(&mut random)
        .map_err(|e| NormalizationError::Io(std::io::Error::other(e.to_string())))?;
    let source_id = random
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let source = ForecastSource {
        source_id: source_id.clone(),
        provider: request.provider,
        model: request.model.clone(),
        product: request.product.clone(),
        cycle_utc: request.cycle_utc,
        files,
        normalization_json: settings.clone(),
    };
    let mut previous = None;
    let mut previous_end = 0;
    let mut values = vec![];
    let mut valid = vec![];
    let mut bounds = vec![];
    let mut clipped_negative_count = 0usize;
    let mut clipped_negative_total_mm = 0.;
    for (end, current) in cumulative {
        if end == 0 {
            previous = Some(current);
            continue;
        }
        if end <= previous_end {
            return Err(invalid("non-increasing native forecast lead"));
        }
        let start = request.cycle_utc + chrono::Duration::seconds(previous_end);
        let end_at = request.cycle_utc + chrono::Duration::seconds(end);
        let mut options = TemporalOptions::new(
            chua::analysis::TimeInterval {
                start: start.fixed_offset(),
                end: end_at.fixed_offset(),
            },
            TemporalMethod::Deaccumulate,
        );
        options.step = end_at - start;
        options.output_units = Some("mm".into());
        options.target_timezone = request
            .operation_timezone
            .name()
            .parse()
            .map_err(|e| invalid(&format!("{e}")))?;
        let mut engine = TemporalNormalizer::new(&current.dataset, &current.block.axes, &options)
            .map_err(|e| invalid(&e.to_string()))?;
        let mut increments = vec![];
        if let Some(prior) = &previous {
            let prior: &chua::acquisition::Batch = prior;
            engine
                .push(&prior.dataset, &prior.block, |b| {
                    increments.extend(b.values);
                    Ok(())
                })
                .map_err(|e| invalid(&e.to_string()))?;
        }
        engine
            .push(&current.dataset, &current.block, |b| {
                increments.extend(b.values);
                Ok(())
            })
            .map_err(|e| invalid(&e.to_string()))?;
        engine
            .finish(|b| {
                increments.extend(b.values);
                Ok(())
            })
            .map_err(|e| invalid(&e.to_string()))?;
        for increment in increments {
            valid.push(increment.is_some());
            if let Some(v) = increment {
                if v < 0. {
                    clipped_negative_count += 1;
                    clipped_negative_total_mm -= v;
                }
                values.push(v.max(0.));
            } else {
                values.push(f64::NAN);
            }
        }
        bounds.push(TimeInterval {
            start: start
                .with_timezone(&request.operation_timezone)
                .naive_local(),
            end: end_at
                .with_timezone(&request.operation_timezone)
                .naive_local(),
        });
        previous = Some(current);
        previous_end = end;
    }
    if !clipped_negative_total_mm.is_finite() {
        return Err(invalid("clipped magnitude overflow"));
    }
    if bounds.is_empty() {
        return Err(NormalizationError::Coverage(
            "no positive native forecast intervals".into(),
        ));
    }
    let native = GridSeries {
        timeline: IntervalAxis {
            time_zone: request.operation_timezone.name().into(),
            bounds,
        },
        grid,
        values,
        valid,
        provenance: Provenance {
            source_ids: vec![source_id],
            processing: serde_json::to_value(ForecastProcessing {
                normalization: request,
                clipped_negative_count,
                clipped_negative_total_mm,
                selected_message_count: messages.iter().filter(|m| m.selected).count(),
                ignored_message_count: messages.iter().filter(|m| !m.selected).count(),
                duplicate_message_count: duplicate_count,
            })
            .map_err(|error| invalid(&error.to_string()))?,
        },
    };
    native.validate().map_err(|e| invalid(&e.to_string()))?;
    Ok(NormalizedForecast {
        source,
        native,
        messages,
        clipped_negative_count,
        clipped_negative_total_mm,
        _source_artifacts: source_artifacts,
    })
}

pub(super) fn canonical_grid(
    dataset: &chua::store::Dataset,
    block: &chua::store::Block,
    bbox: [f64; 4],
) -> Result<(crate::store::RegularGridSpec, Vec<Option<f64>>), NormalizationError> {
    let fail = || {
        NormalizationError::GridMismatch(
            "expected native regular square latitude/longitude grid with declared spacing".into(),
        )
    };
    let spacing = dataset
        .geographic_spacing()
        .map_err(|_| fail())?
        .ok_or_else(fail)?;
    let resolution = spacing.longitude_degrees;
    if (resolution - spacing.latitude_degrees).abs() > 1e-9 {
        return Err(fail());
    }
    let [lat, lon] = block.axes.as_slice() else {
        return Err(fail());
    };
    if lat.name != "latitude"
        || lat.units != "degrees_north"
        || lon.name != "longitude"
        || lon.units != "degrees_east"
        || lat.values.is_empty()
        || lon.values.is_empty()
        || block.values.len() != lat.values.len() * lon.values.len()
    {
        return Err(fail());
    }
    let signed_longitudes = lon
        .values
        .iter()
        .map(|x| if *x > 180.0 { *x - 360.0 } else { *x })
        .collect::<Vec<_>>();
    let mut ys: Vec<usize> = (0..lat.values.len()).collect();
    let mut xs: Vec<usize> = (0..lon.values.len()).collect();
    ys.sort_by(|a, b| lat.values[*a].total_cmp(&lat.values[*b]));
    xs.sort_by(|a, b| signed_longitudes[*a].total_cmp(&signed_longitudes[*b]));
    let latitudes: Vec<_> = ys.iter().map(|i| lat.values[*i]).collect();
    let longitudes: Vec<_> = xs.iter().map(|i| signed_longitudes[*i]).collect();
    if latitudes
        .windows(2)
        .chain(longitudes.windows(2))
        .any(|w| (w[1] - w[0] - resolution).abs() > 1e-9)
    {
        return Err(fail());
    }
    let grid = crate::store::RegularGridSpec {
        requested_bbox: bbox,
        resolution_degrees: resolution,
        effective_bbox: [
            longitudes[0] - resolution / 2.0,
            latitudes[0] - resolution / 2.0,
            longitudes[longitudes.len() - 1] + resolution / 2.0,
            latitudes[latitudes.len() - 1] + resolution / 2.0,
        ],
        latitudes,
        longitudes,
    };
    grid.validate().map_err(|_| fail())?;
    let values = ys
        .iter()
        .flat_map(|y| {
            xs.iter()
                .map(move |x| block.values[y * lon.values.len() + x])
        })
        .collect();
    Ok((grid, values))
}

#[cfg(test)]
mod native_tests {
    use super::*;
    use chrono::TimeZone;
    #[test]
    fn captured_gfs_leads_publish_separate_receipts_and_signed_coordinates() {
        std::fs::create_dir_all("runs").unwrap();
        let directory = tempfile::tempdir_in("runs").unwrap();
        let cycle = Utc.with_ymd_and_hms(2026, 12, 4, 0, 0, 0).unwrap();
        let bbox = [-55., -30., -54.5, -29.5];
        let mut intake = chua::acquisition::Request::new(
            chua::acquisition::Source::Noaa,
            chua::acquisition::DateRange::new(cycle.date_naive(), cycle.date_naive()).unwrap(),
        );
        intake.bbox = Some(bbox);
        let mut sources = vec![];
        for lead in ["006", "009"] {
            let name = format!("noaa-20261204-00-f{lead}.grib2");
            let path = Path::new("tests/fixtures/forecast").join(&name);
            chua::acquisition::import_native(&intake, &path, &name, directory.path(), |source| {
                assert_eq!(
                    source.batches[0].block.axes[1].values,
                    [-55., -54.75, -54.5]
                );
                sources.push(source);
                Ok(())
            })
            .unwrap();
        }
        sources[0].batches[1].dataset.id = "another-descriptive-hint".into();
        // Also qualify Ops canonical permutation independently of the decoder's
        // current signed-coordinate default.
        let batch = &sources[0].batches[0];
        let signed = canonical_grid(&batch.dataset, &batch.block, bbox).unwrap();
        let mut wrapped = batch.block.clone();
        for x in &mut wrapped.axes[1].values {
            *x += 360.;
        }
        assert_eq!(
            canonical_grid(&batch.dataset, &wrapped, bbox).unwrap(),
            signed
        );
        let request = NormalizationRequest {
            provider: ForecastProvider::Noaa,
            model: "gfs".into(),
            product: "fc".into(),
            cycle_utc: cycle,
            operation_timezone: chrono_tz::UTC,
            crop_bbox: bbox,
        };
        let normalized = normalize_native_forecast(sources, &request).unwrap();
        assert_eq!(normalized.native.grid.longitudes, [-55., -54.75, -54.5]);
        assert_eq!(normalized.native.grid.latitudes, [-30., -29.75, -29.5]);
        assert_eq!(normalized.native.timeline.bounds.len(), 2);
        assert_eq!(
            normalized.native.timeline.bounds[0].end,
            (cycle + chrono::Duration::hours(6)).naive_utc()
        );
        assert_eq!(
            normalized.native.timeline.bounds[1].end,
            (cycle + chrono::Duration::hours(9)).naive_utc()
        );
        assert!(normalized.native.valid.iter().all(|v| *v));
        assert!(normalized.native.values.iter().all(|v| *v == 0.));
        assert_eq!(
            normalized.native.provenance.processing["duplicate_message_count"],
            1
        );
        assert_eq!(
            normalized.native.provenance.processing["ignored_message_count"],
            1
        );
        let mut catalog = crate::store::ForecastCatalog::open(
            directory.path(),
            Path::new("assets/registry.sqlite"),
            Path::new("assets/objects/forecast"),
        )
        .unwrap();
        let asset = catalog
            .register_native_sources(&normalized.source, &normalized.native, false)
            .unwrap();
        let files = catalog.source_files(&asset.asset_id).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(
            files[0].source.sha256,
            "d2ba65760820169de7def94972ac18c653784dd978fda7c9414c6a303d9bfd53"
        );
        assert_eq!(
            files[1].source.sha256,
            "c7449c6a80b8ab63ffce16643fdd4a987f6dd2b0dc429dd868bf93b1bfe567be"
        );
        assert!(files.iter().all(|file| file.source.byte_length == 406));
        assert_eq!(files[0].intervals.len(), 1);
        assert_eq!(files[0].intervals[0].start, cycle);
        assert_eq!(
            files[0].intervals[0].end,
            cycle + chrono::Duration::hours(6)
        );
        assert_eq!(files[1].intervals.len(), 2);
        assert!(
            files[1]
                .intervals
                .iter()
                .all(|interval| interval.end == cycle + chrono::Duration::hours(9))
        );
        drop(normalized);
        assert!(
            catalog
                .load_native(&asset.asset_id)
                .unwrap()
                .1
                .valid
                .iter()
                .all(|v| *v)
        );
    }
}
