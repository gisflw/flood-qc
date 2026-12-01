use chrono::NaiveDate;
use mgb_ops::store::{
    BasinForcing, BasinGeometry, GridFrame, GridSeries, IntervalAxis, Provenance, RegularGridSpec,
    TimeInterval, read_basin_forcing, read_grid_frame, read_grid_series, write_basin_forcing,
    write_grid_frame, write_grid_series,
};
use rust_hdf5::{H5File, H5Type};

fn provenance() -> Provenance {
    Provenance {
        source_ids: vec!["source-a".into()],
        processing: serde_json::Value::Null,
    }
}
fn axis() -> IntervalAxis {
    let start = NaiveDate::from_ymd_opt(2026, 7, 19)
        .unwrap()
        .and_hms_opt(21, 0, 0)
        .unwrap();
    IntervalAxis {
        time_zone: "America/Sao_Paulo".into(),
        bounds: vec![TimeInterval {
            start,
            end: start + chrono::Duration::hours(3),
        }],
    }
}
fn grid() -> RegularGridSpec {
    RegularGridSpec {
        requested_bbox: [-55.0, -30.0, -54.75, -29.75],
        resolution_degrees: 0.25,
        latitudes: vec![-30.0, -29.75],
        longitudes: vec![-55.0, -54.75],
        effective_bbox: [-55.125, -30.125, -54.625, -29.625],
    }
}
fn check(values: &[f64], valid: &[bool]) {
    assert_eq!(valid, [true, true, false, true]);
    assert_eq!(values[0], 0.0);
    assert_eq!(values[1], 1.234567890123);
    assert!(values[2].is_nan());
    assert_eq!(values[3], 2.0);
}
#[test]
fn grid_basin_and_frame_preserve_canonical_values_and_reject_bad_mask() {
    let dir = tempfile::tempdir().unwrap();
    let g = GridSeries {
        timeline: axis(),
        grid: grid(),
        values: vec![0.0, 1.234567890123, f64::NAN, 2.0],
        valid: vec![true, true, false, true],
        provenance: provenance(),
    };
    let file = dir.path().join("grid.nc");
    write_grid_series(&file, &g).unwrap();
    let dataset = H5File::open(&file).unwrap();
    assert!(dataset.attr("schema_version").is_err());
    let precipitation = dataset.dataset("precipitation").unwrap();
    assert_eq!(precipitation.shape(), [1, 2, 2]);
    assert_eq!(precipitation.datatype().unwrap(), f64::hdf5_type());
    assert!(
        precipitation
            .attr("_FillValue")
            .unwrap()
            .read_numeric::<f64>()
            .unwrap()
            .is_nan()
    );
    assert_eq!(
        dataset.dataset("valid").unwrap().read_raw::<u8>().unwrap(),
        [1, 1, 0, 1]
    );
    drop(precipitation);
    drop(dataset);
    let before = std::fs::read(&file).unwrap();
    assert!(write_grid_series(&file, &g).is_err());
    assert_eq!(std::fs::read(&file).unwrap(), before);
    let got = read_grid_series(&file).unwrap();
    assert_eq!(got.grid, g.grid);
    assert_eq!(got.timeline, g.timeline);
    check(&got.values, &got.valid);
    let frame = GridFrame {
        interval: g.timeline.bounds[0].clone(),
        time_zone: g.timeline.time_zone.clone(),
        grid: g.grid.clone(),
        values: g.values.clone(),
        valid: g.valid.clone(),
        provenance: g.provenance.clone(),
    };
    let file = dir.path().join("frame.nc");
    write_grid_frame(&file, &frame).unwrap();
    let got = read_grid_frame(&file).unwrap();
    assert_eq!(got.grid, frame.grid);
    check(&got.values, &got.valid);
    let basins = BasinGeometry {
        mini_ids: vec![9_007_199_254_740_993, 42, 43, 44],
        latitudes: vec![-30.0, -29.9, -29.8, -29.7],
        longitudes: vec![-55.0, -54.9, -54.8, -54.7],
        source: provenance(),
    };
    let basin = BasinForcing {
        timeline: axis(),
        basins,
        values: g.values.clone(),
        valid: g.valid.clone(),
        provenance: provenance(),
    };
    let file = dir.path().join("basin.nc");
    write_basin_forcing(&file, &basin).unwrap();
    let got = read_basin_forcing(&file).unwrap();
    assert_eq!(got.basins, basin.basins);
    check(&got.values, &got.valid);
    let bad = dir.path().join("bad.nc");
    std::fs::copy(&file, &bad).unwrap();
    let changed = H5File::open_rw(&bad).unwrap();
    changed
        .dataset_writer("valid")
        .unwrap()
        .write_raw(&[1_u8; 4])
        .unwrap();
    changed.close().unwrap();
    assert!(read_basin_forcing(&bad).is_err());
}

#[test]
fn readers_validate_required_variables_types_units_and_relationships_directly() {
    let dir = tempfile::tempdir().unwrap();
    let original = dir.path().join("original.nc");
    write_grid_series(
        &original,
        &GridSeries {
            timeline: axis(),
            grid: grid(),
            values: vec![0.; 4],
            valid: vec![true; 4],
            provenance: provenance(),
        },
    )
    .unwrap();
    for change in [
        "missing",
        "type",
        "units",
        "time_bounds",
        "coordinate",
        "fill",
        "dimensions",
        "scale",
    ] {
        let bad = dir.path().join(format!("{change}.nc"));
        std::fs::copy(&original, &bad).unwrap();
        let ds = H5File::open_rw(&bad).unwrap();
        match change {
            "missing" => ds.delete_dataset("precipitation").unwrap(),
            "type" => {
                ds.delete_dataset("precipitation").unwrap();
                let variable = ds
                    .new_dataset::<f32>()
                    .shape([1, 2, 2])
                    .create("precipitation")
                    .unwrap();
                variable.write_raw(&[0_f32; 4]).unwrap();
            }
            "time_bounds" => {
                ds.dataset_writer("time_bounds")
                    .unwrap()
                    .write_raw(&[0_i64, 1])
                    .unwrap();
            }
            "dimensions" => {
                ds.dataset_writer("precipitation")
                    .unwrap()
                    .new_attr::<i32>()
                    .shape([3])
                    .create("_Netcdf4Coordinates")
                    .unwrap()
                    .write_array(&[0_i32, 3, 2])
                    .unwrap();
            }
            "scale" => {
                let variable = ds.dataset_writer("precipitation").unwrap();
                let wrong_scale = ds.dataset_writer("longitude").unwrap();
                variable.attach_scale(1, &wrong_scale).unwrap();
            }
            "fill" => {
                ds.dataset_writer("precipitation")
                    .unwrap()
                    .new_attr::<u8>()
                    .create("_FillValue")
                    .unwrap()
                    .write_string("NaN")
                    .unwrap();
            }
            _ => {
                let variable = if change == "coordinate" {
                    "latitude"
                } else {
                    "precipitation"
                };
                ds.dataset_writer(variable)
                    .unwrap()
                    .new_attr::<u8>()
                    .create("units")
                    .unwrap()
                    .write_string("invalid")
                    .unwrap();
            }
        }
        ds.close().unwrap();
        assert!(read_grid_series(&bad).is_err(), "accepted {change}");
    }
}
