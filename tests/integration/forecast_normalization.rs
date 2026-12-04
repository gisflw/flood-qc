use chrono::TimeZone;
use mgb_ops::{
    adapters::{NormalizationRequest, normalize_saved_forecast as normalize_source_forecast},
    store::ForecastProvider,
};
use std::path::Path;
fn normalize_saved_forecast(
    path: &Path,
    request: &NormalizationRequest,
) -> Result<mgb_ops::adapters::NormalizedForecast, mgb_ops::adapters::NormalizationError> {
    std::fs::create_dir_all("runs").unwrap();
    let scratch = tempfile::tempdir_in("runs").unwrap();
    normalize_source_forecast(path, request, scratch.path())
}
fn request(provider: ForecastProvider) -> NormalizationRequest {
    NormalizationRequest {
        provider,
        model: match provider {
            ForecastProvider::Ecmwf => "ifs",
            ForecastProvider::Noaa => "gfs",
        }
        .into(),
        product: "fc".into(),
        cycle_utc: chrono::Utc.with_ymd_and_hms(2026, 7, 20, 0, 0, 0).unwrap(),
        operation_timezone: chrono_tz::UTC,
        crop_bbox: [-0.1, -0.1, 0.35, 0.35],
    }
}
#[test]
fn saved_simple_and_ccsds_grib_normalize_two_native_intervals() {
    for (name, provider, unit_factor, tolerance) in [
        ("noaa", ForecastProvider::Noaa, 1.0, 2_f64.powi(-16)),
        ("ecmwf", ForecastProvider::Ecmwf, 1000.0, 1e-6),
    ] {
        let file = format!("tests/fixtures/forecast/{name}.grib2");
        let result = normalize_saved_forecast(Path::new(&file), &request(provider)).unwrap();
        assert_eq!(result.native.grid.latitudes, [0., 0.25]);
        assert_eq!(result.native.grid.longitudes, [0., 0.25]);
        let start = request(provider).cycle_utc.naive_utc();
        assert_eq!(
            result.native.timeline.bounds,
            [
                mgb_ops::TimeInterval {
                    start,
                    end: start + chrono::Duration::hours(3)
                },
                mgb_ops::TimeInterval {
                    start: start + chrono::Duration::hours(3),
                    end: start + chrono::Duration::hours(6)
                },
            ]
        );
        // Fixture totals at lead 3 and 6 come from the ecCodes generator.
        // ECMWF metres become mm; NOAA kg/m² is already mm.
        // NOAA totals use up to 2^-16 mm packing steps; allow that quantization
        // when differencing the two independently rounded cumulative fields.
        let expected = [0.001, 0.002, 0.003, 0.004, 0.002, 0.002, 0.003, 0.004];
        assert_eq!(result.native.values.len(), expected.len());
        assert!(result.native.valid.iter().all(|v| *v));
        for (actual, expected) in result.native.values.iter().zip(expected) {
            assert!(
                (actual - expected * unit_factor).abs() <= tolerance,
                "{name}: expected {}, got {actual}",
                expected * unit_factor
            );
        }
    }
}

#[test]
fn saved_half_degree_single_cell_publishes_receipts_and_replays_after_raw_deletion() {
    use mgb_ops::store::ForecastCatalog;
    std::fs::create_dir_all("runs").unwrap();
    let directory = tempfile::tempdir_in("runs").unwrap();
    let original = directory.path().join("half-degree.grib2");
    std::fs::copy("tests/fixtures/forecast/noaa-half-degree.grib2", &original).unwrap();
    let scratch = directory.path().join("scratch");
    let mut req = request(ForecastProvider::Noaa);
    req.crop_bbox = [0.3, 0.3, 0.4, 0.4];
    let normalized = normalize_source_forecast(&original, &req, &scratch).unwrap();
    assert_eq!(normalized.native.grid.resolution_degrees, 0.5);
    assert_eq!(normalized.native.grid.latitudes, [0.5]);
    assert_eq!(normalized.native.grid.longitudes, [0.5]);
    assert_eq!(
        normalized.native.grid.effective_bbox,
        [0.25, 0.25, 0.75, 0.75]
    );
    assert!(normalized.native.valid.iter().all(|valid| *valid));
    let mut catalog = ForecastCatalog::open(
        directory.path(),
        Path::new("assets/registry.sqlite"),
        Path::new("assets/objects/forecast"),
    )
    .unwrap();
    let first = catalog
        .register_native_sources(&normalized.source, &normalized.native, false)
        .unwrap();
    assert_eq!(
        catalog.source_files(&first.asset_id).unwrap(),
        normalized.source.files
    );
    assert_eq!(
        normalized.source.files[0].source.byte_length,
        std::fs::metadata(&original).unwrap().len()
    );
    assert_eq!(std::fs::read_dir(&scratch).unwrap().count(), 1);
    drop(normalized);
    assert_eq!(std::fs::read_dir(&scratch).unwrap().count(), 0);
    std::fs::remove_file(&original).unwrap();
    let (_, replay) = catalog.load_native(&first.asset_id).unwrap();
    assert_eq!(replay.grid.resolution_degrees, 0.5);
    assert_eq!(replay.grid.effective_bbox, [0.25, 0.25, 0.75, 0.75]);
    std::fs::copy("tests/fixtures/forecast/noaa-half-degree.grib2", &original).unwrap();
    let retry = normalize_source_forecast(&original, &req, &scratch).unwrap();
    assert_eq!(
        catalog
            .register_native_sources(&retry.source, &retry.native, false)
            .unwrap()
            .asset_id,
        first.asset_id
    );
}
#[test]
fn duplicates_rolling_fields_and_changed_grids_are_handled_explicitly() {
    let req = request(ForecastProvider::Noaa);
    let original =
        normalize_saved_forecast(Path::new("tests/fixtures/forecast/noaa.grib2"), &req).unwrap();
    let extra = normalize_saved_forecast(
        Path::new("tests/fixtures/forecast/noaa-duplicate-rolling.grib2"),
        &req,
    )
    .unwrap();
    assert_eq!(original.native.values, extra.native.values);
    assert_eq!(extra.messages.iter().filter(|m| !m.selected).count(), 1);
    let conflict = normalize_saved_forecast(
        Path::new("tests/fixtures/forecast/noaa-conflicting.grib2"),
        &req,
    );
    let duplicate = matches!(
        conflict,
        Err(mgb_ops::adapters::NormalizationError::ConflictingDuplicate(
            _
        ))
    );
    assert!(duplicate);
    let changed = normalize_saved_forecast(
        Path::new("tests/fixtures/forecast/noaa-changed-grid.grib2"),
        &req,
    );
    let mismatch = matches!(
        changed,
        Err(mgb_ops::adapters::NormalizationError::GridMismatch(_))
    );
    assert!(mismatch);
}

#[test]
fn rejects_unqualified_discipline_pdt_surface_local_table_and_cycle() {
    fn mutate(section: u8, offset: usize, value: u8, input: &[u8]) -> Vec<u8> {
        let mut bytes = input.to_vec();
        let mut message = 0;
        while message < bytes.len() {
            let size =
                u64::from_be_bytes(bytes[message + 8..message + 16].try_into().unwrap()) as usize;
            if section == 0 {
                bytes[message + offset] = value;
            } else {
                let mut pos = message + 16;
                while pos < message + size - 4 {
                    let n = u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
                    if bytes[pos + 4] == section {
                        bytes[pos + offset] = value;
                        break;
                    }
                    pos += n;
                }
            }
            message += size;
        }
        bytes
    }
    let dir = tempfile::tempdir().unwrap();
    let noaa = std::fs::read("tests/fixtures/forecast/noaa.grib2").unwrap();
    let ecmwf = std::fs::read("tests/fixtures/forecast/ecmwf.grib2").unwrap();
    for (index, bytes, provider) in [
        (0, mutate(0, 6, 10, &noaa), ForecastProvider::Noaa),
        (1, mutate(4, 41, 2, &noaa), ForecastProvider::Noaa),
        (2, mutate(4, 28, 1, &noaa), ForecastProvider::Noaa),
        (3, mutate(1, 10, 10, &ecmwf), ForecastProvider::Ecmwf),
        (4, mutate(4, 8, 0, &noaa), ForecastProvider::Noaa),
    ] {
        let path = dir.path().join(format!("bad-{index}.grib2"));
        std::fs::write(&path, bytes).unwrap();
        assert!(
            normalize_saved_forecast(&path, &request(provider)).is_err(),
            "mutation {index}"
        );
    }
    let mut wrong = request(ForecastProvider::Noaa);
    wrong.cycle_utc += chrono::Duration::hours(1);
    assert!(
        normalize_saved_forecast(Path::new("tests/fixtures/forecast/noaa.grib2"), &wrong).is_err()
    );
}
#[test]
fn lead_zero_missing_cells_and_negative_increments_remain_explicit() {
    let result = normalize_saved_forecast(
        Path::new("tests/fixtures/forecast/noaa-missing-clipped.grib2"),
        &request(ForecastProvider::Noaa),
    )
    .unwrap();
    assert_eq!(result.native.timeline.bounds.len(), 2);
    assert_eq!(result.clipped_negative_count, 1);
    assert_eq!(result.clipped_negative_total_mm, 3.);
    assert_eq!(
        result.native.provenance.processing["clipped_negative_count"],
        1
    );
    assert_eq!(
        result.native.provenance.processing["clipped_negative_total_mm"],
        3.
    );
    assert_eq!(&result.native.values[..3], [3., 6., 0.]);
    assert!(!result.native.valid[3]);
    assert!(result.native.values[3].is_nan());
    assert_eq!(&result.native.values[4..7], [6., 0., 0.]);
    assert!(!result.native.valid[7]);
    assert!(result.native.values[7].is_nan());
}
