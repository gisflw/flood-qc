use chrono::Timelike;
use mgb_ops::app::{
    InundationProcessRequest, InundationProcessStatus, OperationControl, process_inundation,
    process_workspace_inundation,
};
use mgb_ops::store::{FLOOD_MASK_FILE, InundationLevel, InundationMask, digest_file};
use rust_hdf5::H5File;
use std::{fs, path::Path};

#[path = "../support/hdf.rs"]
mod hdf;
use terrio::{DataType, Raster, RasterConfig, RasterWriteOptions, raster::RasterData};

const WIDTH: usize = 2055;
const HEIGHT: usize = 5;
const FLOOD_SOURCE_FILE: &str = "flood_source.nc";
const FLOOD_SOURCE_DIAGNOSTIC: &str = "flood_source_unavailable.txt";

fn flood_source(path: &Path) {
    hdf::flood_source(
        path,
        "America/Sao_Paulo",
        "seconds since 2025-03-05 10:00:00",
        1,
        r#"{"source_ids":["inundation-test"],"processing":{"flood_source":{"scenario":"reference","depth_datum":"model_channel_bed"}}}"#,
        &[1],
        (&[3., 4., 4., 3.], &[2.]),
    );
}

fn raster(path: &Path, x_min: f64, epsg: Option<u32>, nodata: f64, data: RasterData) {
    let data_type = match data {
        RasterData::F32(_) => DataType::F32,
        RasterData::I32(_) => DataType::I32,
        _ => panic!("unexpected fixture data type"),
    };
    let raster = Raster::from_data_native(
        RasterConfig {
            cols: WIDTH,
            rows: HEIGHT,
            bands: 1,
            x_min,
            y_min: -30.,
            cell_size: 0.001,
            cell_size_y: Some(0.001),
            data_type,
            nodata,
            crs: epsg
                .map(|code| {
                    terrio::crs::SpatialRef::from_epsg(code)
                        .unwrap()
                        .to_crs_info()
                })
                .unwrap_or_default(),
            ..Default::default()
        },
        data,
    )
    .unwrap();
    terrio::write_raster(
        &raster,
        path.to_str().unwrap(),
        &RasterWriteOptions::default(),
    )
    .unwrap();
}

fn hand(path: &Path, x_min: f64, epsg: Option<u32>) {
    let mut data = vec![0.; WIDTH * HEIGHT];
    data[..6].copy_from_slice(&[10., 5., -9999., 0., 10., -10.]);
    data[WIDTH - 1] = 10.;
    raster(path, x_min, epsg, -9999., RasterData::F32(data));
}

fn catchments(path: &Path, last_id: i32) {
    let mut data = vec![0; WIDTH * HEIGHT];
    data[..6].copy_from_slice(&[1, 1, 1, 1, -9999, 1]);
    data[WIDTH - 1] = last_id;
    raster(path, -51., Some(4618), -9999., RasterData::I32(data));
}

fn fixture(dir: &Path) -> InundationProcessRequest {
    let scenario_dir = dir.join("reference");
    fs::create_dir_all(&scenario_dir).unwrap();
    let mut manifest = serde_json::json!({"state":"completed","recipe":{},"inputs":[],"scenarios":[{"id":"reference","state":"completed"}],"created_at":"2025-03-05T10:00:00-03:00"});
    manifest["recipe"] = serde_json::to_value(
        toml::from_str::<mgb_ops::store::ExecutionRecipe>(include_str!("../fixtures/recipe.toml"))
            .unwrap(),
    )
    .unwrap();
    let manifest: mgb_ops::store::OperationManifest = serde_json::from_value(manifest).unwrap();
    mgb_ops::store::write_run_manifest(dir, &manifest).unwrap();
    flood_source(&scenario_dir.join(FLOOD_SOURCE_FILE));
    let request = InundationProcessRequest {
        run: dir.into(),
        scenario: "reference".into(),
        hand: dir.join("hand.tif"),
        catchments: dir.join("catchments.tif"),
        replace: false,
    };
    hand(&request.hand, -51., Some(4618));
    catchments(&request.catchments, 1);
    request
}

#[test]
fn processes_and_reuses_a_compressed_scenario_mask() {
    fs::create_dir_all("runs").unwrap();
    let dir = tempfile::tempdir_in("runs").unwrap();
    let request = fixture(dir.path());
    let control = OperationControl::default();
    let report = process_inundation(request.clone(), &control).unwrap();
    assert_eq!(report.status, InundationProcessStatus::Created);
    assert_eq!((report.historical_count, report.forecast_count), (1, 3));
    let mask = InundationMask::open(&report.path).unwrap();
    assert!(
        H5File::open(&report.path)
            .unwrap()
            .attr("schema_version")
            .is_err()
    );
    assert_eq!(mask.metadata().epsg, 4618);
    assert_eq!(mask.metadata().timeline.time_zone, "America/Sao_Paulo");
    assert_eq!(mask.metadata().timeline.bounds[0].start.hour(), 10);
    assert_eq!(mask.metadata().provenance.scenario, "reference");
    assert_eq!(mask.metadata().provenance.vertical_datum, "Z0");
    assert_eq!(mask.metadata().provenance.hand_vertical_shift_m, 0);
    assert!(mask.metadata().provenance.hand_in_decimetres);
    assert!(mask.metadata().provenance.include_nonpositive_hand);
    assert_eq!(
        mask.metadata().provenance.hand_sha256,
        digest_file(&request.hand).unwrap().0
    );
    assert_eq!(
        mask.read_window(InundationLevel::Full, 0, 0, 0, 6, 1)
            .unwrap(),
        [0, 1, 255, 1, 255, 1],
    );
    assert_eq!(
        mask.read_window(InundationLevel::Overview4, 0, 0, 0, 2, 1)
            .unwrap(),
        [13, 6],
    );
    for (level, expected) in [
        (InundationLevel::Full, [0, 1, 1, 0]),
        (InundationLevel::Overview4, [0, 8, 8, 0]),
        (InundationLevel::Overview16, [0, 3, 3, 0]),
    ] {
        let x = (WIDTH - 1) / level.factor();
        for (time, value) in expected.into_iter().enumerate() {
            assert_eq!(mask.read_window(level, time, x, 0, 1, 1).unwrap(), [value]);
        }
    }
    assert!(
        mask.read_window(InundationLevel::Full, 0, WIDTH, 0, 1, 1)
            .is_err()
    );
    assert!(
        mask.read_window(InundationLevel::Full, 4, 0, 0, 1, 1)
            .is_err()
    );
    let file = H5File::open(&report.path).unwrap();
    let mask_variable = file.dataset("inundation_mask").unwrap();
    assert_eq!(
        mask_variable.chunk_dims().as_deref(),
        Some(&[1, HEIGHT, 256][..])
    );
    assert_eq!(
        mask.read_window(InundationLevel::Full, 1, 1024, 0, 4, 1)
            .unwrap(),
        [255; 4],
    );
    for x in [254, 1022] {
        let expected: Vec<_> = (x..x + 4)
            .flat_map(|column| {
                mask.read_window(InundationLevel::Full, 1, column, 0, 1, 1)
                    .unwrap()
            })
            .collect();
        assert_eq!(
            mask.read_window(InundationLevel::Full, 1, x, 0, 4, 1)
                .unwrap(),
            expected
        );
    }
    let original = digest_file(&report.path).unwrap();
    assert_eq!(
        process_inundation(request.clone(), &control)
            .unwrap()
            .status,
        InundationProcessStatus::Reused
    );
    assert_eq!(digest_file(&report.path).unwrap(), original);

    drop(mask_variable);
    drop(file);
    drop(mask);
    let corrupted = H5File::open_rw(&report.path).unwrap();
    corrupted
        .dataset_writer("inundation_mask")
        .unwrap()
        .write_slice(&[1, 0, 1], &[1, 1, 1], &[2_u8])
        .unwrap();
    corrupted.close().unwrap();
    let refused = process_inundation(request, &control).unwrap_err();
    assert!(refused.to_string().contains("--replace"));
}

#[test]
fn rejects_invalid_rasters_and_unavailable_source_without_publishing() {
    fs::create_dir_all("runs").unwrap();
    let dir = tempfile::tempdir_in("runs").unwrap();
    let request = fixture(dir.path());
    let control = OperationControl::default();
    let scenario = dir.path().join("reference");
    for (shift, epsg, error) in [
        (0.000001, Some(4618), "same pixel grid"),
        (0., Some(4326), "same pixel grid"),
        (0., None, "north-up geographic grid"),
    ] {
        hand(&request.hand, -51. + shift, epsg);
        let result = process_inundation(request.clone(), &control).unwrap_err();
        assert!(result.to_string().contains(error), "{result}");
        assert!(scenario.join(FLOOD_MASK_FILE).symlink_metadata().is_err());
    }
    fs::remove_file(scenario.join(FLOOD_SOURCE_FILE)).unwrap();
    fs::write(
        scenario.join(FLOOD_SOURCE_DIAGNOSTIC),
        "HANDTUDO.FLB missing",
    )
    .unwrap();
    let result = process_inundation(request, &control).unwrap_err();
    assert!(result.to_string().contains("HANDTUDO.FLB missing"));
    assert!(scenario.join(FLOOD_MASK_FILE).symlink_metadata().is_err());
}

#[test]
fn preserves_existing_mask_on_conflict_failure_and_cancellation() {
    fs::create_dir_all("runs").unwrap();
    let dir = tempfile::tempdir_in("runs").unwrap();
    let mut request = fixture(dir.path());
    let control = OperationControl::default();
    let report = process_inundation(request.clone(), &control).unwrap();
    let original = digest_file(&report.path).unwrap();
    catchments(&request.catchments, 24);
    assert!(
        process_inundation(request.clone(), &control)
            .unwrap_err()
            .to_string()
            .contains("--replace")
    );
    request.replace = true;
    assert!(
        process_inundation(request.clone(), &control)
            .unwrap_err()
            .to_string()
            .contains("unknown catchment MINI ID 24")
    );
    assert_eq!(digest_file(&report.path).unwrap(), original);

    catchments(&request.catchments, 0);
    let cancelled = OperationControl::default();
    cancelled.cancel();
    assert!(
        process_inundation(request.clone(), &cancelled)
            .unwrap_err()
            .to_string()
            .contains("cancelled")
    );
    assert_eq!(digest_file(&report.path).unwrap(), original);
    assert_eq!(
        process_inundation(request, &control).unwrap().status,
        InundationProcessStatus::Replaced
    );
    assert_eq!(
        InundationMask::open(&report.path)
            .unwrap()
            .read_window(InundationLevel::Full, 1, WIDTH - 1, 0, 1, 1)
            .unwrap(),
        [255]
    );
}

#[test]
fn workspace_inundation_derives_and_reuses_aligned_catchments() {
    fs::create_dir_all("runs").unwrap();
    let dir = tempfile::tempdir_in("runs").unwrap();
    let root = dir.path();
    let request = fixture(root);
    hand(&request.hand, -51., Some(4326));
    fs::write(root.join("mini_catchments.geojson"), r#"{
       "type":"FeatureCollection", "name":"mini_catchments",
       "features":[{"type":"Feature","properties":{"mini_id":1},
       "geometry":{"type":"Polygon","coordinates":[[[-52,-31],[-48,-31],[-48,-29],[-52,-29],[-52,-31]]]}}]
    }"#).unwrap();
    fs::write(
        root.join("config.toml"),
        "[spatial]\nmini_layers='mini_catchments.geojson'\nhand_raster='hand.tif'\n",
    )
    .unwrap();
    let process = || {
        process_workspace_inundation(
            root,
            Some(root.into()),
            "reference".into(),
            false,
            &OperationControl::default(),
        )
    };
    let first = process().unwrap();
    assert_eq!(first.status, InundationProcessStatus::Created);
    let mask = InundationMask::open(&first.path).unwrap();
    assert_eq!(
        mask.read_window(InundationLevel::Full, 0, 0, 0, 6, 1)
            .unwrap(),
        [0, 1, 255, 1, 0, 1]
    );
    assert_eq!(process().unwrap().status, InundationProcessStatus::Reused);
    assert_eq!(fs::read_dir(root.join("work/.spatial")).unwrap().count(), 1);
}

#[test]
fn masks_validate_coordinate_and_scientific_units_without_a_version_field() {
    fs::create_dir_all("runs").unwrap();
    let dir = tempfile::tempdir_in("runs").unwrap();
    let report = process_inundation(fixture(dir.path()), &OperationControl::default()).unwrap();
    for variable in ["x", "y", "time", "inundation_mask", "inundation_mask_4x"] {
        let bad = dir.path().join(format!("bad-{variable}.nc"));
        fs::copy(&report.path, &bad).unwrap();
        let file = H5File::open_rw(&bad).unwrap();
        hdf::text(&file.dataset_writer(variable).unwrap(), "units", "invalid");
        file.close().unwrap();
        assert!(InundationMask::open(&bad).is_err(), "accepted {variable}");
    }
}
