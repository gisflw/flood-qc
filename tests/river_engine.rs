//! Explicit end-to-end qualification against an independently built committed engine.
//! The regional fixture supplies reviewed modern geometry/parameters/extensions;
//! rainfall and station data here are synthetic, and the run starts cold.
//!
//! From the repository root, select the reviewed executable and extracted fixture:
//! ```text
//! MGB_RIVER_ENGINE=/absolute/path/to/mgb_model \
//! MGB_RIVER_FIXTURE=/absolute/path/to/rs_inertial \
//! cargo test --locked --test river_engine -- --ignored --nocapture --test-threads=1
//! ```
//! Only disposable copies are changed; the source fixture and engine tree remain intact.
use chrono::{Duration, NaiveDateTime};
use mgb_ops::{
    ObservationBatch, ObservationSample, ObservationSeries, ObservationStore, ObservationValue,
    Station, StationOffset,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
fn set_namelist(text: &str, key: &str, value: &str) -> String {
    text.lines()
        .map(|line| {
            if line.trim_start().starts_with(key) {
                format!(" {key} = {value}\n")
            } else {
                format!("{line}\n")
            }
        })
        .collect()
}
fn floats(path: &Path, count: usize) -> Vec<f64> {
    let bytes = fs::read(path).unwrap();
    assert_eq!(bytes.len(), count * 4);
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| {
            let n = f32::from_le_bytes(*b);
            assert!(n.is_finite());
            f64::from(n)
        })
        .collect()
}
fn run_direct(executable: &Path, directory: &Path, log_name: &str) {
    let log = fs::File::create(directory.join(log_name)).unwrap();
    assert!(
        Command::new(executable)
            .current_dir(directory)
            .env_clear()
            .env("MGB_NONINTERACTIVE", "1")
            .env("OMP_NUM_THREADS", "1")
            .stdin(Stdio::null())
            .stdout(log)
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    );
}
#[test]
#[ignore = "set MGB_RIVER_ENGINE and MGB_RIVER_FIXTURE for the exact committed modern engine and extracted RS fixture"]
fn committed_river_engine_runs_once_and_decodes_the_complete_physical_axis() {
    let executable = PathBuf::from(std::env::var_os("MGB_RIVER_ENGINE").unwrap())
        .canonicalize()
        .unwrap();
    let fixture = PathBuf::from(std::env::var_os("MGB_RIVER_FIXTURE").unwrap())
        .canonicalize()
        .unwrap();
    fs::create_dir_all("runs").unwrap();
    let dir = tempfile::Builder::new()
        .prefix("river-ops-qualification-")
        .tempdir_in("runs")
        .unwrap();
    let root = dir.keep().canonicalize().unwrap();
    eprintln!("Ops river qualification: {}", root.display());
    let input = root.join("model/input");
    fs::create_dir_all(input.parent().unwrap()).unwrap();
    mgb_ops::store::copy_tree(&fixture.join("input"), &input).unwrap();
    let configuration = input.join("config.nml");
    let text = fs::read_to_string(&configuration).unwrap();
    let text = set_namelist(&text, "hotstart_read_mode", "0");
    fs::write(
        &configuration,
        set_namelist(&text, "hotstart_write_mode", "0"),
    )
    .unwrap();
    let boundaries = input.join("boundaries.txt");
    let mut table = String::from(
        "# boundary_id catchment role condition mode series_id timescale_seconds kp\n",
    );
    for line in fs::read_to_string(&boundaries).unwrap().lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        table.push_str(line);
        if line.split_whitespace().nth(2) == Some("prescription") {
            table.push_str(" 3600 0");
        }
        table.push('\n');
    }
    fs::write(boundaries, table).unwrap();
    let start: NaiveDateTime = "2026-02-20T00:00:00".parse().unwrap();
    let station = Station {
        station_id: "rain".into(),
        provider_code: "fixture".into(),
        station_code: "rain".into(),
        name: "Synthetic rainfall".into(),
        latitude: Some(-29.0),
        longitude: Some(-53.0),
    };
    let mut db = ObservationStore::create(&root.join("observations"), "UTC").unwrap();
    db.write_batch(&ObservationBatch {
        stations: vec![station],
        series: vec![ObservationSeries {
            series_id: "rain".into(),
            station_id: "rain".into(),
            variable: "rain".into(),
            state: "raw".into(),
            unit: "mm".into(),
            interval_seconds: Some(3600),
            created_at: start,
        }],
        samples: [0.125, 3.5, 0.0, 8.0, 0.0, 1.25]
            .into_iter()
            .enumerate()
            .map(|(i, value)| ObservationSample {
                series_id: "rain".into(),
                observed_at: start + Duration::hours(i as i64 + 1),
                value: Some(ObservationValue::RainMm(value)),
            })
            .collect(),
        offsets: vec![StationOffset {
            station_id: "rain".into(),
            mini_id: 8649,
            offset_m: 12.34,
        }],
        replacements: vec![],
    })
    .unwrap();
    drop(db);
    let mut document: mgb_ops::PreparationDocument = toml::from_str(&format!(
        r#"
time_zone="UTC"
reference_time="2026-02-20T06:00:00"
step_seconds=3600
historical_first_end="2026-02-20T01:00:00"
historical_last_end="2026-02-20T06:00:00"
[observed]
path="observations"
provider_codes=["fixture"]
station_ids=[]
replacement_ids=[]
[geometry]
mini_gtp="model/input/mini.gtp"
[grid]
bbox=[-59.0,-35.0,-48.0,-26.0]
resolution_degrees=1.0
[interpolation]
nearest_stations=1
power=2.0
[qc]
high_threshold_mm=50.0
sequence_lower_mm=0.0
sequence_upper_mm=1.0
sequence_min_length=5
[levels]
station_ids=["rain"]
[engine]
definition="mgb-core-river"
executable={:?}
input_dir="model/input"
omp_threads=1
[forecasts]
catalog="unused.sqlite"
[hot_start]
save_at="2026-02-20T03:00:00"
[[scenarios]]
id="zero"
"#,
        executable.to_string_lossy()
    ))
    .unwrap();
    // The fixture controls the reviewed routing. Ops supplies the run and outputs.
    document.routing = Some(mgb_ops::store::RoutingMode::Inertial);
    mgb_ops::store::write_draft(&root.join("request.toml"), &document).unwrap();
    let prepared = mgb_ops::prepare(mgb_ops::PreparationRequest {
        workspace: root.clone(),
        invocation_dir: root.clone(),
        request_file: "request.toml".into(),
        output: "prepared".into(),
    })
    .unwrap();
    let forcing =
        mgb_ops::store::read_basin_forcing(&prepared.prepared.join("forcing/zero.nc")).unwrap();
    let report = mgb_ops::execute_prepared(mgb_ops::ExecutionRequest {
        workspace: root.clone(),
        invocation_dir: root.clone(),
        prepared: prepared.prepared.clone(),
    })
    .unwrap();
    let results =
        mgb_ops::store::read_result_series(&report.run_root.join("zero/simulation.nc")).unwrap();
    assert_eq!(results.timeline.bounds.first().unwrap().start, start);
    assert_eq!(
        results.timeline.bounds.last().unwrap().end,
        start + Duration::hours(6)
    );
    assert_eq!(results.time_segment, [0; 6]);
    assert_eq!(results.precipitation, forcing.values);
    assert_eq!(
        fs::read_to_string(report.run_root.join("zero/stdout.log"))
            .unwrap()
            .matches("SIMULATION MODE")
            .count(),
        1
    );
    assert!(
        report
            .run_root
            .join("zero/connection_state_2026022003.txt")
            .is_file()
    );
    assert!(
        report
            .run_root
            .join("zero/assimilation_state_2026022003.txt")
            .is_file()
    );
    let selected = mgb_ops::store::current_input_root(&root).unwrap().unwrap();
    let portable = root.join("portable-inputs");
    mgb_ops::store::save_input_set(&selected, &portable).unwrap();
    let direct = root.join("independent");
    fs::create_dir(&direct).unwrap();
    mgb_ops::store::copy_tree(&portable.join("baseline/Input"), &direct.join("input")).unwrap();
    fs::create_dir(direct.join("output")).unwrap();
    fs::create_dir(direct.join("hotstart")).unwrap();
    let config = direct.join("input/config.nml");
    let text = fs::read_to_string(&config).unwrap();
    fs::write(&config, set_namelist(&text, "write_flooded_level", "1")).unwrap();
    fs::write(
        direct.join("input/precipitation.bin"),
        forcing
            .values
            .iter()
            .flat_map(|v| (*v as f32).to_le_bytes())
            .collect::<Vec<_>>(),
    )
    .unwrap();
    run_direct(&executable, &direct, "stdout.log");
    let count = 8649 * 6;
    assert_eq!(
        results.flow,
        floats(&direct.join("output/discharge.bin"), count)
    );
    assert_eq!(
        results.raw_level_m,
        floats(&direct.join("output/level.bin"), count)
    );
    let flood = rust_hdf5::H5File::open(report.run_root.join("zero/flood_source.nc")).unwrap();
    let stage = flood
        .dataset("hand_relative_level")
        .unwrap()
        .read_raw::<f32>()
        .unwrap();
    assert_eq!(
        stage.iter().map(|v| f64::from(*v)).collect::<Vec<_>>(),
        floats(&direct.join("output/flooded_level.bin"), count)
    );
    assert!(stage.iter().any(|v| *v < 0.0));
    let query = mgb_ops::SeriesQuery {
        location: mgb_ops::Location::Station("rain".into()),
        time_zone: "UTC".into(),
        window: mgb_ops::HourlyWindow::Explicit {
            start,
            end: start + Duration::hours(6),
        },
        selections: vec![mgb_ops::SeriesSelection::Model {
            root: report.run_root.clone(),
            scenario_id: "zero".into(),
            variable: mgb_ops::Variable::Level,
        }],
    };
    let chart = mgb_ops::query_series(&query).unwrap();
    for (i, point) in chart.series[0].points.iter().enumerate() {
        assert!(
            (point.value.unwrap() - (results.raw_level_m[i * 8649 + 8648] - 12.34) * 100.0).abs()
                < 1e-9
        );
    }
    // An independent shorter run closes at the actual physical capture time.
    // Compare all retained payloads, not merely the filename or one state array.
    let text = fs::read_to_string(&config).unwrap();
    let text = set_namelist(&text, "simulation_end", "\"2026-02-20 02:00\"");
    fs::write(&config, set_namelist(&text, "hotstart_write_mode", "1")).unwrap();
    run_direct(&executable, &direct, "checkpoint-control.log");
    for name in [
        "runoff_state_2026022003.bin",
        "inertial_state_2026022003.bin",
        "connection_state_2026022003.txt",
        "assimilation_state_2026022003.txt",
    ] {
        assert_eq!(
            fs::read(report.run_root.join("zero").join(name)).unwrap(),
            fs::read(direct.join("hotstart").join(name)).unwrap(),
            "physical checkpoint payload: {name}"
        );
    }
    // Source folders may disappear; portable replay must resolve every nested extension reference.
    fs::remove_dir_all(root.join("model")).unwrap();
    fs::remove_file(root.join("observations")).unwrap();
    let receiver = root.join("receiver");
    fs::create_dir(&receiver).unwrap();
    let replay =
        mgb_ops::app::execute_input_set(&receiver, &portable, &executable, &Default::default())
            .unwrap();
    let repeated =
        mgb_ops::store::read_result_series(&replay.run_root.join("zero/simulation.nc")).unwrap();
    assert_eq!(repeated.flow, results.flow);
    assert_eq!(repeated.raw_level_m, results.raw_level_m);
    let identity = mgb_ops::store::digest_file(&executable).unwrap();
    eprintln!(
        "engine SHA256={}, catchments=8649, steps=6, direct flow/level/HAND and all physical03 checkpoint payloads exact; portable replay exact; restart remains gated",
        identity.0
    );
}
