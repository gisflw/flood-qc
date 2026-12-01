use chrono::{Duration, NaiveDate};
use mgb_ops::store::{
    BasinGeometry, IntervalAxis, Provenance, ResultSeries, TimeInterval, read_result_series,
    write_result_series,
};
use rust_hdf5::{H5File, H5Type};
fn axis() -> IntervalAxis {
    let reference = NaiveDate::from_ymd_opt(2026, 7, 20)
        .unwrap()
        .and_hms_opt(0, 0, 0)
        .unwrap();
    IntervalAxis {
        time_zone: "America/Sao_Paulo".into(),
        bounds: vec![
            TimeInterval {
                start: reference - Duration::hours(1),
                end: reference,
            },
            TimeInterval {
                start: reference,
                end: reference + Duration::hours(1),
            },
        ],
    }
}
fn provenance() -> Provenance {
    Provenance {
        source_ids: vec!["retained-inputs".into()],
        processing: serde_json::json!({"reference_time":"2026-07-20T00:00:00","engine_sha256":"a".repeat(64),"snapshot_sha256":"b".repeat(64)}),
    }
}
fn basin() -> ResultSeries {
    ResultSeries {
        timeline: axis(),
        basins: BasinGeometry {
            mini_ids: vec![2, 1],
            longitudes: vec![-50., -51.],
            latitudes: vec![-29., -30.],
            source: Provenance {
                source_ids: vec!["geometry".into()],
                processing: serde_json::Value::Null,
            },
        },
        time_segment: vec![0, 1],
        precipitation: vec![0., 1.234567890123, 0., 2.],
        precipitation_valid: vec![true, true, false, true],
        flow: vec![5., -1., 0., 0.],
        flow_valid: vec![true, true, false, true],
        raw_level_m: vec![-21474836.48, 21474836.47, 0., -0.01],
        raw_level_valid: vec![true, true, false, true],
        provenance: provenance(),
    }
}
#[test]
fn basin_unrounded_levels_and_float_masks_roundtrip_without_packing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("basin.nc");
    let expected = basin();
    write_result_series(&path, &expected).unwrap();
    let actual = read_result_series(&path).unwrap();
    assert_eq!(actual.timeline, expected.timeline);
    assert_eq!(actual.basins, expected.basins);
    assert_eq!(actual.time_segment, [0, 1]);
    assert_eq!(actual.raw_level_m[..2], expected.raw_level_m[..2]);
    assert!(actual.raw_level_m[2].is_nan());
    assert_eq!(actual.raw_level_m[3], -0.01);
    assert_eq!(actual.raw_level_valid, expected.raw_level_valid);
    assert_eq!(actual.precipitation[1], 1.234567890123);
    assert!(actual.precipitation[2].is_nan());
    assert_eq!(actual.precipitation_valid, expected.precipitation_valid);
    assert_eq!(actual.flow[1], -1.);
    assert!(actual.flow[2].is_nan());
    assert_eq!(actual.flow[3], 0.);
    assert_eq!(actual.flow_valid, expected.flow_valid);
    let ds = H5File::open(&path).unwrap();
    assert_eq!(
        ds.dataset("raw_level").unwrap().datatype().unwrap(),
        f64::hdf5_type()
    );
    assert_eq!(ds.attr_string("engine_sha256").unwrap(), "a".repeat(64));
    assert_eq!(ds.attr_string("snapshot_sha256").unwrap(), "b".repeat(64));
    drop(ds);
    let mut bad = expected.clone();
    bad.raw_level_m[2] = f64::NAN;
    bad.raw_level_valid[2] = true;
    assert!(write_result_series(&dir.path().join("bad.nc"), &bad).is_err());
    let corrupt = dir.path().join("corrupt.nc");
    std::fs::copy(&path, &corrupt).unwrap();
    let file = H5File::open_rw(&corrupt).unwrap();
    file.dataset_writer("raw_level")
        .unwrap()
        .write_raw(&[f64::NAN, 21474836.47, f64::NAN, -0.01])
        .unwrap();
    file.close().unwrap();
    assert!(read_result_series(&corrupt).is_err());
}
