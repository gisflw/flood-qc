#[path = "../../src/model/test_inputs.rs"]
pub(super) mod river_inputs;
use chrono::NaiveDateTime;
use mgb_ops::{
    ObservationBatch, ObservationSample, ObservationSeries, ObservationStore, ObservationValue,
    Station, StationOffset,
};
use std::{fs, path::Path, process::Command};
pub(super) fn install_engine(root: &Path) {
    static ENGINE: std::sync::OnceLock<(Vec<u8>, fs::Permissions)> = std::sync::OnceLock::new();
    let (bytes, permissions) = ENGINE.get_or_init(|| {
        fs::create_dir_all("runs").unwrap();
        let dir = tempfile::tempdir_in("runs").unwrap();
        let helper = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/engine_helper.rs");
        assert!(
            Command::new("rustc")
                .args(["--edition=2024"])
                .arg(helper)
                .arg("-o")
                .arg(dir.path().join("engine"))
                .status()
                .unwrap()
                .success()
        );
        let executable = dir.path().join("engine");
        (
            fs::read(&executable).unwrap(),
            fs::metadata(&executable).unwrap().permissions(),
        )
    });
    // Each workspace gets its own bytes and permissions; the compilation directory
    // is removed after initialization, rather than leaked by a static TempDir.
    fs::write(root.join("engine"), bytes).unwrap();
    fs::set_permissions(root.join("engine"), permissions.clone()).unwrap();
}

fn time(value: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S").unwrap()
}
fn fixture(root: &Path) -> ObservationBatch {
    river_inputs::install(&root.join("Input"));
    install_engine(root);
    let mut db = ObservationStore::create(&root.join("observations"), "UTC").unwrap();
    let station = Station {
        station_id: "s".into(),
        provider_code: "ana".into(),
        station_code: "1".into(),
        name: "station".into(),
        latitude: Some(0.0),
        longitude: Some(0.0),
    };
    let series = ObservationSeries {
        series_id: "r".into(),
        station_id: "s".into(),
        variable: "rain".into(),
        state: "raw".into(),
        unit: "mm".into(),
        interval_seconds: Some(3600),
        created_at: time("2026-01-01T00:00:00"),
    };
    let samples = ["2026-01-01T01:00:00", "2026-01-01T02:00:00"]
        .into_iter()
        .map(|at| ObservationSample {
            series_id: "r".into(),
            observed_at: time(at),
            value: Some(ObservationValue::RainMm(1.0)),
        })
        .collect();
    let batch = ObservationBatch {
        stations: vec![station],
        series: vec![series],
        samples,
        replacements: vec![],
        offsets: vec![StationOffset {
            station_id: "s".into(),
            mini_id: 1,
            offset_m: 0.609,
        }],
    };
    db.write_batch(&batch).unwrap();
    fs::write(
        root.join("request.toml"),
        r#"time_zone = "UTC"
reference_time = "2026-01-01T02:00:00"
step_seconds = 3600
historical_first_end = "2026-01-01T01:00:00"
historical_last_end = "2026-01-01T02:00:00"
forecast_first_end = "2026-01-01T03:00:00"
forecast_last_end = "2026-01-01T03:00:00"
[observed]
path = "observations"
provider_codes = ["ana"]
station_ids = []
series_ids = []
replacement_ids = []
[geometry]
mini_gtp = "Input/mini.gtp"
[grid]
bbox = [-1.0,-1.0,1.0,1.0]
resolution_degrees = 1.0
[interpolation]
nearest_stations = 1
power = 2.0
[qc]
high_threshold_mm = 50.0
sequence_lower_mm = 0.0
sequence_upper_mm = 1.0
sequence_min_length = 5
[levels]
station_ids = ["s"]
[engine]
executable = "engine"
input_dir = "Input"
omp_threads = 1
[forecasts]
catalog = "unused.sqlite"
[[scenarios]]
id = "zero"
[[scenarios]]
id = "other"
"#,
    )
    .unwrap();
    batch
}
fn add_scenarios(root: &Path, ids: &[&str]) {
    let path = root.join("request.toml");
    let mut request = fs::read_to_string(&path).unwrap();
    for id in ids {
        request.push_str(&format!("\n[[scenarios]]\nid = \"{id}\"\n"));
    }
    fs::write(path, request).unwrap();
}

fn configure_workspace(root: &Path, batch: &ObservationBatch) {
    fs::write(
        root.join("config.toml"),
        r#"
[run]
time_zone = "UTC"
reference_time = "2026-01-01T02:00:00"
lookback_days = 0
forecast_days = 1
[spatial]
bounds = [-1.0,-1.0,1.0,1.0]
resolution_degrees = 1.0
[model]
executable = "engine"
input_dir = "Input"
omp_threads = 1
[precipitation_interpolation]
nearest_stations = 1
"#,
    )
    .unwrap();

    mgb_ops::app::initialize_workspace(root).unwrap();
    ObservationStore::open_writable(&root.join("assets/registry.sqlite"))
        .unwrap()
        .write_batch(batch)
        .unwrap();
}

#[test]
fn prepared_snapshot_is_reusable_and_scenarios_are_isolated() {
    fs::create_dir_all("runs").unwrap();
    let dir = tempfile::tempdir_in("runs").unwrap();
    let path = dir.path().canonicalize().unwrap();
    fixture(&path);
    let request = mgb_ops::app::PreparationRequest {
        workspace: path.clone(),
        invocation_dir: path.clone(),
        request_file: "request.toml".into(),
        output: "prepared".into(),
    };
    let prepared = mgb_ops::app::prepare(request).unwrap();
    assert_eq!(prepared.scenario_ids, ["zero", "other"]);
    fs::remove_dir_all(path.join("Input")).unwrap();
    fs::remove_file(path.join("engine")).unwrap();
    fs::remove_file(path.join("observations")).unwrap();
    let execute = || {
        execute_replacing_inputs(mgb_ops::app::ExecutionRequest {
            workspace: path.clone(),
            invocation_dir: path.clone(),
            prepared: "prepared".into(),
        })
        .unwrap()
    };
    let one = execute();
    let two = execute();
    assert!(matches!(one.status, mgb_ops::app::BatchStatus::Completed));
    assert!(matches!(two.status, mgb_ops::app::BatchStatus::Completed));
    assert_ne!(one.run_id, two.run_id);
    assert_eq!(one.run_root, two.run_root);
    assert_eq!(two.run_root, path.join("cache"));
    assert_eq!(
        mgb_ops::discover_trials(&path).unwrap(),
        std::slice::from_ref(&two.run_root)
    );
    assert_eq!(
        mgb_ops::read_trial(&two.run_root).unwrap().scenarios.len(),
        2
    );
    let rainfall = mgb_ops::app::rainfall_cache_info(&path).unwrap().unwrap();
    assert_eq!(rainfall.generation, two.run_id);
    assert_eq!(fs::read_dir(path.join("runs")).unwrap().count(), 2);
    let series = mgb_ops::query_series(&mgb_ops::SeriesQuery {
        location: mgb_ops::app::Location::Station("s".into()),
        time_zone: "UTC".into(),
        window: mgb_ops::analysis::HourlyWindow::Explicit {
            start: time("2026-01-01T00:00:00"),
            end: time("2026-01-01T03:00:00"),
        },
        selections: vec![mgb_ops::app::SeriesSelection::Model {
            root: two.run_root.clone(),
            scenario_id: "zero".into(),
            variable: mgb_ops::app::Variable::Level,
        }],
    })
    .unwrap();
    assert!(series.findings.is_empty(), "{:?}", series.findings);
    assert!(
        series.series[0]
            .points
            .iter()
            .all(|s| (s.value.unwrap() - (f64::from(1.0041_f32) - 0.609) * 100.).abs() < 1e-10)
    );
    assert!(!two.run_root.join("zero/Output").exists());
}

#[cfg(unix)]
#[test]
fn cli_streams_live_engine_output_without_holding_up_publication() {
    use std::{
        io::{BufRead, BufReader, Read},
        process::Stdio,
        time::{Duration, Instant},
    };
    fs::create_dir_all("runs").unwrap();
    let directory = tempfile::tempdir_in("runs").unwrap();
    let root = directory.path().canonicalize().unwrap();
    let mut batch = fixture(&root);
    batch.samples.push(ObservationSample {
        series_id: "r".into(),
        observed_at: time("2026-01-01T00:00:00"),
        value: Some(ObservationValue::RainMm(1.0)),
    });
    configure_workspace(&root, &batch);
    fs::write(
        root.join("Input/hru.def"),
        "log:zero\nwait:zero\nlarge:zero\n",
    )
    .unwrap();

    let prepare = |destination: &Path| {
        Command::new(env!("CARGO_BIN_EXE_mgb-ops"))
            .args(["operation", "prepare", "--workspace"])
            .arg(&root)
            .arg("--output")
            .arg(destination)
            .arg("--json")
            .output()
            .unwrap()
    };
    let prepared = root.join("prepared");
    let preparation = prepare(&prepared);
    assert!(preparation.status.success());
    let report: serde_json::Value = serde_json::from_slice(&preparation.stdout).unwrap();
    assert_eq!(report["prepared"].as_str(), prepared.to_str());
    let progress = String::from_utf8(preparation.stderr).unwrap();
    assert!(progress.contains("Preparing operation\n"));
    assert!(progress.contains("Reference time: 2026-01-01T02:00:00 (UTC)\n"));
    assert!(progress.contains("Scenarios: zero\n"));
    assert!(progress.contains("Prepared: "));

    let execute = |path: &Path| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_mgb-ops"));
        command
            .args(["operation", "execute", "--workspace"])
            .arg(&root)
            .arg("--prepared")
            .arg(path);
        if let Some(id) = mgb_ops::store::active_experiment_id(&root).unwrap() {
            command.arg("--discard-active").arg(id);
        }
        command
    };
    let mut child = execute(&prepared).stdout(Stdio::piped()).spawn().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let cache = root.join("work");
    let published = || mgb_ops::app::rainfall_cache_info(&root).unwrap().is_some();
    let release = |scenario: &str| {
        let worker = fs::read_dir(&cache)
            .unwrap()
            .map(|entry| entry.unwrap().path().join(".engine").join(scenario))
            .find(|path| path.is_dir())
            .unwrap();
        assert!(!published());
        fs::write(worker.join("continue"), b"").unwrap();
    };
    assert!(
        output
            .by_ref()
            .lines()
            .any(|line| { line.unwrap() == "[MGB scenario zero stderr] diagnostic for zero" })
    );
    release("zero");

    // Hold the pipe full until the operation commits, then drain the console.
    let deadline = Instant::now() + Duration::from_secs(90);
    while !published() {
        assert!(
            Instant::now() < deadline,
            "console output blocked publication"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut rest = String::new();
    output.read_to_string(&mut rest).unwrap();
    assert!(child.wait().unwrap().success());
    assert!(rest.contains("bytes of console output"));
    assert!(rest.contains("Scenario zero: completed"));
    assert!(rest.contains("Finalizing run"));
    assert!(rest.contains("Run artifact: "));
    assert!(rest.lines().all(|line| line.len() < 17 * 1024));

    let published = mgb_ops::discover_trials(&root).unwrap().pop().unwrap();
    let mut expected = b"output for zero\r\n".to_vec();
    expected.extend(std::iter::repeat_n(b'x', 2_000_000));
    assert_eq!(
        fs::read(published.join("zero/stdout.log")).unwrap(),
        expected
    );
    let mut expected = b"diagnostic for zero\n".to_vec();
    expected.extend(std::iter::repeat_n(b'y', 2_000_000));
    assert_eq!(
        fs::read(published.join("zero/stderr.log")).unwrap(),
        expected
    );

    fs::write(root.join("Input/hru.def"), "log:zero\nlog:zero\n").unwrap();
    let second_preparation = root.join("prepared-fast");
    assert!(prepare(&second_preparation).status.success());
    let fast = execute(&second_preparation).arg("--json").output().unwrap();
    assert!(fast.status.success());
    let fast_report: serde_json::Value = serde_json::from_slice(&fast.stdout).unwrap();
    assert_eq!(fast_report["status"], "completed");
    let diagnostics = String::from_utf8(fast.stderr).unwrap();
    assert!(diagnostics.contains("[MGB scenario zero stdout] output for zero\n"));
    assert!(diagnostics.contains("[MGB scenario zero stderr] diagnostic for zero\n"));

    // Close the progress pipe while the CLI continues writing its JSON report.
    let mut child = execute(&second_preparation)
        .arg("--json")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stderr.take());
    let closed = child.wait_with_output().unwrap();
    assert!(closed.status.success());
    let closed_report: serde_json::Value = serde_json::from_slice(&closed.stdout).unwrap();
    let published = mgb_ops::discover_trials(&root).unwrap();
    assert_eq!(published.len(), 1);
    assert_eq!(
        Path::new(closed_report["run_root"].as_str().unwrap()),
        published[0]
    );
    assert_ne!(closed_report["run_id"], fast_report["run_id"]);
}

#[test]
fn optional_flood_source_retains_exact_depth_and_reports_invalid_scenarios() {
    fs::create_dir_all("runs").unwrap();
    let dir = tempfile::tempdir_in("runs").unwrap();
    let path = dir.path().canonicalize().unwrap();
    fixture(&path);
    add_scenarios(&path, &["third", "fourth"]);

    let cell = [
        (8, "CatID", "1"),
        (8, "Mini", "1"),
        (15, "Xcen", "0.00"),
        (15, "Ycen", "0.00"),
        (8, "Sub", "1"),
        (15, "Area_(km2)", "1.00"),
        (15, "AreaM_(km2)", "1.00"),
        (15, "Ltr_(km)", "1.00"),
        (15, "Str_(m/km)", "1.00"),
        (15, "Lrl_(km)", "1.00"),
        (15, "Srl_(m/km)", "1.00"),
        (8, "MiniJus", "-1"),
        (8, "Ordem", "1"),
        (5, "Hdr", "1"),
        (10, "Width", "2.00"),
        (10, "Depth", "8.00"),
        (10, "NMAN", "0.04"),
        (10, "BLC_01", "100.00"),
    ];
    let header: String = cell
        .iter()
        .map(|(width, name, _)| format!("{name:>width$}"))
        .collect();
    let row: String = cell
        .iter()
        .map(|(width, _, value)| format!("{value:>width$}"))
        .collect();
    fs::write(path.join("Input/mini.gtp"), format!("{header}\n{row}\n")).unwrap();
    fs::write(path.join("Input/flood_stage.bin"), 10_i32.to_le_bytes()).unwrap();
    fs::write(
        path.join("Input/hru.def"),
        "hand\nhand-bad:other\nhand-missing:third\nhand-length:fourth\n",
    )
    .unwrap();
    let prepared = mgb_ops::prepare(mgb_ops::PreparationRequest {
        workspace: path.clone(),
        invocation_dir: path.clone(),
        request_file: "request.toml".into(),
        output: "prepared".into(),
    })
    .unwrap();
    let trial = execute_replacing_inputs(mgb_ops::ExecutionRequest {
        workspace: path.clone(),
        invocation_dir: path.clone(),
        prepared: prepared.prepared.clone(),
    })
    .unwrap();

    let source = trial.run_root.join("zero/flood_source.nc");
    use rust_hdf5::H5Type;
    let dataset = rust_hdf5::H5File::open(&source).unwrap();
    let depth = dataset.dataset("hand_relative_level").unwrap();
    assert_eq!(depth.datatype().unwrap(), f32::hdf5_type());
    assert_eq!(depth.read_raw::<f32>().unwrap(), [-6.5, -5.5, -4.5]);
    let channel = dataset.dataset("channel_depth").unwrap();
    assert_eq!(channel.read_raw::<f32>().unwrap(), [8.0]);
    assert_eq!(
        dataset
            .attr("historical_count")
            .unwrap()
            .read_numeric::<i64>()
            .unwrap(),
        2
    );
    let canonical =
        mgb_ops::store::read_result_series(&trial.run_root.join("zero/simulation.nc")).unwrap();
    assert_eq!(canonical.raw_level_m, [3.5, 4.5, 5.5]);
    assert!(trial.scenarios[0].results.contains(&source));
    assert!(
        mgb_ops::read_trial(&trial.run_root).unwrap().scenarios[0]
            .results
            .contains(&source)
    );
    assert!(
        !trial
            .run_root
            .join(".engine/zero/output/flooded_level.bin")
            .exists()
    );
    assert!(!trial.run_root.join(".engine/zero/output").exists());
    for (id, issue) in [
        ("other", "HAND-relative flooded_level.bin disagrees"),
        ("third", "flooded_level.bin"),
        ("fourth", "incorrect stream length"),
    ] {
        let results = trial.run_root.join(id);
        assert!(results.join("simulation.nc").is_file());
        assert!(!results.join("flood_source.nc").exists());
        assert!(
            fs::read_to_string(results.join("flood_source_unavailable.txt"))
                .unwrap()
                .contains(issue)
        );
    }
    let bundle = path.join("bundle");
    mgb_ops::export_run(&trial.run_root, None, &bundle).unwrap();
    assert_eq!(
        fs::read(bundle.join("zero/flood_source.nc")).unwrap(),
        fs::read(source).unwrap()
    );
}

#[test]
fn run_bundle_round_trips_and_regenerates_without_original_sources() {
    fs::create_dir_all("runs").unwrap();
    let dir = tempfile::tempdir_in("runs").unwrap();
    let source = dir.path().canonicalize().unwrap();
    fixture(&source);
    use mgb_ops::store::{
        CanonicalForecastMetadata, ForecastCatalog, GridSeries, IntervalAxis, Provenance,
        RegularGridSpec, TimeInterval, write_grid_series,
    };
    let grid = RegularGridSpec::new([-1., -1., 1., 1.], 1.).unwrap();
    let cells = grid.latitudes.len() * grid.longitudes.len();
    let native = GridSeries {
        timeline: IntervalAxis {
            time_zone: "UTC".into(),
            bounds: vec![TimeInterval {
                start: time("2026-01-01T02:00:00"),
                end: time("2026-01-01T03:00:00"),
            }],
        },
        grid,
        values: vec![2.; cells],
        valid: vec![true; cells],
        provenance: Provenance {
            source_ids: vec!["fixture".into()],
            processing: serde_json::json!({}),
        },
    };
    let input = source.join("forecast.nc");
    write_grid_series(&input, &native).unwrap();
    let catalog_path = Path::new("assets/registry.sqlite");
    let mut catalog =
        ForecastCatalog::open(&source, catalog_path, Path::new("assets/objects/forecast")).unwrap();
    let asset = catalog
        .register_canonical(
            &input,
            &CanonicalForecastMetadata {
                provider: "fixture".into(),
                model: "native".into(),
                product: "rain".into(),
                cycle_utc: time("2026-01-01T02:00:00").and_utc(),
            },
        )
        .unwrap();
    let request_path = source.join("request.toml");
    let request = fs::read_to_string(&request_path).unwrap().replace(
        "catalog = \"unused.sqlite\"",
        "catalog = \"assets/registry.sqlite\"",
    ) + &format!(
        "\n[[scenarios]]\nid = \"forecast\"\nasset_id = \"{}\"\n",
        asset.asset_id
    );
    let mut document: mgb_ops::PreparationDocument = toml::from_str(&request).unwrap();
    document
        .scenarios
        .retain(|scenario| scenario.id == "forecast");
    fs::write(&request_path, toml::to_string(&document).unwrap()).unwrap();
    let prepared = mgb_ops::prepare(mgb_ops::PreparationRequest {
        workspace: source.clone(),
        invocation_dir: source.clone(),
        request_file: "request.toml".into(),
        output: "prepared".into(),
    })
    .unwrap();
    let trial = execute_replacing_inputs(mgb_ops::ExecutionRequest {
        workspace: source.clone(),
        invocation_dir: source.clone(),
        prepared: prepared.prepared.clone(),
    })
    .unwrap();
    assert!(mgb_ops::export_run(&trial.run_root, None, &source.join("cache/bundle")).is_err());
    let bundle = source.join("bundle");
    let inputs = mgb_ops::store::current_input_root(&source)
        .unwrap()
        .unwrap();
    let exported = mgb_ops::export_run(&trial.run_root, Some(&inputs), &bundle).unwrap();
    assert!(exported.has_inputs);
    let portable = source.join("portable-inputs");
    mgb_ops::store::save_input_set(&inputs, &portable).unwrap();
    let portable_bundle = source.join("bundle-from-portable-inputs");
    assert!(
        mgb_ops::export_run(&trial.run_root, Some(&portable), &portable_bundle)
            .unwrap()
            .has_inputs
    );
    let portable_record = portable.join("runs").join(format!("{}.toml", trial.run_id));
    let mut changed: toml::Value =
        toml::from_str(&fs::read_to_string(&portable_record).unwrap()).unwrap();
    changed["recipe"]["document"]["grid"]["resolution_degrees"] = toml::Value::Float(0.25);
    fs::write(&portable_record, toml::to_string(&changed).unwrap()).unwrap();
    assert!(
        mgb_ops::export_run(
            &trial.run_root,
            Some(&portable),
            &source.join("mismatched-portable-bundle")
        )
        .is_err()
    );
    assert!(mgb_ops::export_run(&trial.run_root, None, &bundle).is_err());
    for path in ["Input", "prepared", "cache", "work", "assets"] {
        fs::remove_dir_all(source.join(path)).unwrap();
    }
    fs::remove_file(source.join("observations")).unwrap();
    fs::remove_file(source.join("forecast.nc")).unwrap();
    let target = source.join("receiver");
    fs::create_dir(&target).unwrap();
    let mut occupied_grid = native.clone();
    occupied_grid.values.fill(9.);
    let occupied_source = target.join("other-forecast.nc");
    write_grid_series(&occupied_source, &occupied_grid).unwrap();
    let mut receiver_catalog =
        ForecastCatalog::open(&target, catalog_path, Path::new("assets/objects/forecast")).unwrap();
    let occupied_forecast = receiver_catalog
        .register_canonical(
            &occupied_source,
            &CanonicalForecastMetadata {
                provider: "fixture".into(),
                model: "native".into(),
                product: "rain".into(),
                cycle_utc: time("2026-01-01T02:00:00").and_utc(),
            },
        )
        .unwrap();
    let destination = target.join("saved-run");
    let imported = mgb_ops::import_run_to(&target, &bundle, &destination).unwrap();
    assert_eq!(imported.root, destination);
    assert!(imported.has_inputs);
    assert!(mgb_ops::import_run_to(&target, &bundle, &destination).is_err());
    let cache = target.join("cache");
    fs::create_dir_all(&cache).unwrap();
    assert!(mgb_ops::import_run_to(&target, &bundle, &cache.join("imported")).is_err());
    assert!(mgb_ops::discover_trials(&target).unwrap().is_empty());
    fs::write(source.join("wrong-engine"), b"different").unwrap();
    assert!(
        mgb_ops::regenerate_run(
            &target,
            &imported.root,
            &source.join("wrong-engine"),
            &Default::default()
        )
        .is_err()
    );
    let repeated = Command::new(env!("CARGO_BIN_EXE_mgb-ops"))
        .args(["run", "regenerate", "--workspace"])
        .arg(&target)
        .arg("--bundle")
        .arg(&imported.root)
        .arg("--engine")
        .arg(source.join("engine"))
        .output()
        .unwrap();
    let progress = String::from_utf8(repeated.stderr).unwrap();
    assert!(repeated.status.success(), "{progress}");
    assert!(progress.contains("Running MGB scenarios"));
    let report: serde_json::Value = serde_json::from_slice(&repeated.stdout).unwrap();
    let repeated_root = Path::new(report["run_root"].as_str().unwrap());
    assert_ne!(repeated_root, imported.root);
    let canonical = "forecast/simulation.nc";
    let original = mgb_ops::store::read_result_series(&imported.root.join(canonical)).unwrap();
    let replay = mgb_ops::store::read_result_series(&repeated_root.join(canonical)).unwrap();
    assert_eq!(original.timeline, replay.timeline);
    assert_eq!(original.flow, replay.flow);
    assert_eq!(original.raw_level_m, replay.raw_level_m);
    let restored = receiver_catalog.load_native(&asset.asset_id).unwrap().0;
    assert_ne!(restored.native_artifact, asset.native_artifact);
    assert_eq!(
        receiver_catalog
            .load_native(&occupied_forecast.asset_id)
            .unwrap()
            .1
            .values,
        occupied_grid.values
    );
    let registered = mgb_ops::store::current_input_root(&target)
        .unwrap()
        .unwrap();
    let saved_again = source.join("receiver-reexport");
    mgb_ops::store::save_input_set(&registered, &saved_again).unwrap();
    mgb_ops::store::read_input_set(&saved_again).unwrap();
    fs::write(bundle.join(canonical), b"corrupt").unwrap();
    let other = source.join("other-receiver");
    fs::create_dir(&other).unwrap();
    assert!(mgb_ops::import_run_to(&other, &bundle, &other.join("rejected")).is_err());
    assert!(mgb_ops::discover_trials(&other).unwrap().is_empty());
}

#[test]
fn failed_scenario_archives_sibling_outcome_and_cli_reports_failure() {
    fs::create_dir_all("runs").unwrap();
    let dir = tempfile::tempdir_in("runs").unwrap();
    let path = dir.path().canonicalize().unwrap();
    fixture(&path);
    fs::write(path.join("Input/hru.def"), "log:other\nfail:other\n").unwrap();
    mgb_ops::app::prepare(mgb_ops::app::PreparationRequest {
        workspace: path.clone(),
        invocation_dir: path.clone(),
        request_file: "request.toml".into(),
        output: "prepared".into(),
    })
    .unwrap();
    let run = || {
        execute_replacing_inputs(mgb_ops::app::ExecutionRequest {
            workspace: path.clone(),
            invocation_dir: path.clone(),
            prepared: "prepared".into(),
        })
    };
    let Err(mgb_ops::OperationError::BatchFailed { report }) = run() else {
        panic!("expected failure")
    };
    let cli_run = Command::new(env!("CARGO_BIN_EXE_mgb-ops"))
        .current_dir("/")
        .args(["operation", "execute", "--workspace"])
        .arg(&path)
        .arg("--prepared")
        .arg(path.join("prepared"))
        .arg("--json")
        .output()
        .unwrap();
    assert_eq!(cli_run.status.code(), Some(1));
    let cli_result: serde_json::Value = serde_json::from_slice(&cli_run.stdout).unwrap();
    assert_eq!(cli_result["report"]["status"], "failed");
    let progress = String::from_utf8(cli_run.stderr).unwrap();
    assert!(progress.contains("[MGB scenario other stdout] output for other"));
    assert!(progress.contains("Scenario other: failed"));
    assert!(progress.contains(cli_result["report"]["run_artifact"].as_str().unwrap()));
    let missing = Command::new(env!("CARGO_BIN_EXE_mgb-ops"))
        .current_dir("/")
        .args(["operation", "execute", "--workspace"])
        .arg(&path)
        .arg("--prepared")
        .arg(path.join("missing"))
        .arg("--json")
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(1));
    let failure: serde_json::Value = serde_json::from_slice(&missing.stdout).unwrap();
    assert_eq!(failure["kind"], "invalid_prepared");
    let usage = Command::new(env!("CARGO_BIN_EXE_mgb-ops"))
        .args(["operation", "execute", "--unknown"])
        .output()
        .unwrap();
    assert_eq!(usage.status.code(), Some(2));
    assert!(matches!(report.status, mgb_ops::app::BatchStatus::Failed));
    assert_eq!(fs::read_dir(path.join("work")).unwrap().count(), 0);
    assert!(mgb_ops::discover_trials(&path).unwrap().is_empty());
    assert!(
        report
            .scenarios
            .iter()
            .all(|scenario| scenario.results.is_empty())
    );
    assert_eq!(report.scenarios[1].exit_code, Some(3));
    let manifest: serde_json::Value = mgb_ops::store::read_draft(&report.run_artifact).unwrap();
    assert_eq!(manifest["state"], "failed");
    assert_eq!(manifest["scenarios"][0]["state"], "completed");
}

#[test]
fn malformed_output_archives_completed_siblings_and_bounded_log_tails() {
    fs::create_dir_all("runs").unwrap();
    let dir = tempfile::tempdir_in("runs").unwrap();
    let path = dir.path().canonicalize().unwrap();
    fixture(&path);
    add_scenarios(&path, &["third"]);
    fs::write(path.join("Input/hru.def"), "malformed:other\nlarge:third\n").unwrap();
    mgb_ops::app::prepare(mgb_ops::app::PreparationRequest {
        workspace: path.clone(),
        invocation_dir: path.clone(),
        request_file: "request.toml".into(),
        output: "prepared".into(),
    })
    .unwrap();
    let result = execute_replacing_inputs(mgb_ops::app::ExecutionRequest {
        workspace: path.clone(),
        invocation_dir: path.clone(),
        prepared: "prepared".into(),
    })
    .unwrap_err();
    let mgb_ops::OperationError::BatchFailed { report } = result else {
        panic!("expected failure")
    };
    assert!(matches!(report.status, mgb_ops::app::BatchStatus::Failed));
    assert!(
        report.scenarios[1]
            .error
            .as_ref()
            .unwrap()
            .message
            .contains("incorrect stream length")
    );
    let manifest: serde_json::Value = mgb_ops::store::read_draft(&report.run_artifact).unwrap();
    assert_eq!(manifest["scenarios"][2]["state"], "completed");
    let diagnostic = manifest["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["path"] == "third/stdout.log")
        .unwrap();
    assert_eq!(diagnostic["tail"].as_str().unwrap(), "x".repeat(4096));
    assert!(mgb_ops::discover_trials(&path).unwrap().is_empty());
}

#[test]
fn final_manifest_failure_reaps_children_and_archives_attempt() {
    fs::create_dir_all("runs").unwrap();
    let dir = tempfile::tempdir_in("runs").unwrap();
    let path = dir.path().canonicalize().unwrap();
    fixture(&path);
    fs::write(path.join("Input/hru.def"), "manifest:other\n").unwrap();
    mgb_ops::app::prepare(mgb_ops::app::PreparationRequest {
        workspace: path.clone(),
        invocation_dir: path.clone(),
        request_file: "request.toml".into(),
        output: "prepared".into(),
    })
    .unwrap();
    let error = execute_replacing_inputs(mgb_ops::app::ExecutionRequest {
        workspace: path.clone(),
        invocation_dir: path.clone(),
        prepared: "prepared".into(),
    })
    .unwrap_err();
    let mgb_ops::app::OperationError::Store { run_root, .. } = error else {
        panic!("expected store failure")
    };
    assert!(!run_root.exists());
    let manifest = fs::read_dir(path.join("runs"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let manifest: serde_json::Value = mgb_ops::store::read_draft(&manifest).unwrap();
    assert_eq!(manifest["state"], "failed");
    assert_eq!(manifest["scenarios"][0]["state"], "completed");
    assert!(mgb_ops::discover_trials(&path).unwrap().is_empty());
}

#[test]
fn lock_is_contended_by_another_process() {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    fs::create_dir_all("runs").unwrap();
    let dir = tempfile::tempdir_in("runs").unwrap();
    let path = dir.path().canonicalize().unwrap();
    fixture(&path);
    mgb_ops::app::prepare(mgb_ops::app::PreparationRequest {
        workspace: path.clone(),
        invocation_dir: path.clone(),
        request_file: "request.toml".into(),
        output: "prepared".into(),
    })
    .unwrap();
    let mut child = Command::new(path.join("engine"))
        .arg("lock")
        .arg(path.join(".operation.lock"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line, "locked\n");
    let result = execute_replacing_inputs(mgb_ops::app::ExecutionRequest {
        workspace: path.clone(),
        invocation_dir: path.clone(),
        prepared: "prepared".into(),
    });
    assert!(matches!(
        result,
        Err(mgb_ops::app::OperationError::Busy { .. })
    ));
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
}

#[test]
fn prepared_input_rejects_corruption_and_escaping_paths() {
    // This corruption case requires symlink creation, unavailable on some data mounts.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    fixture(&path);
    mgb_ops::app::prepare(mgb_ops::app::PreparationRequest {
        workspace: path.clone(),
        invocation_dir: path.clone(),
        request_file: "request.toml".into(),
        output: "prepared".into(),
    })
    .unwrap();
    let root = path.join("prepared");
    let manifest_path = root.join("manifest.toml");
    let original = fs::read(&manifest_path).unwrap();
    let run = || {
        execute_replacing_inputs(mgb_ops::app::ExecutionRequest {
            workspace: path.clone(),
            invocation_dir: path.clone(),
            prepared: "prepared".into(),
        })
    };
    for bytes in [b"{".as_slice(), b"[]".as_slice()] {
        fs::write(&manifest_path, bytes).unwrap();
        assert!(matches!(
            run(),
            Err(mgb_ops::app::OperationError::InvalidPrepared { .. })
        ));
    }
    for field in ["path", "sha256"] {
        fs::write(&manifest_path, &original).unwrap();
        let mut manifest: serde_json::Value = mgb_ops::store::read_draft(&manifest_path).unwrap();
        manifest["inputs"][0][field] = if field == "path" {
            "../escape".into()
        } else {
            "0".repeat(64).into()
        };
        mgb_ops::store::write_draft(&manifest_path, &manifest).unwrap();
        assert!(matches!(
            run(),
            Err(mgb_ops::app::OperationError::InvalidPrepared { .. })
        ));
    }
    for mutation in ["kind", "duplicate"] {
        fs::write(&manifest_path, &original).unwrap();
        let mut manifest: serde_json::Value = mgb_ops::store::read_draft(&manifest_path).unwrap();
        if mutation == "kind" {
            manifest["inputs"][0]["kind"] = "wrong".into();
        } else {
            let duplicate = manifest["inputs"][0].clone();
            manifest["inputs"].as_array_mut().unwrap().push(duplicate);
        }
        mgb_ops::store::write_draft(&manifest_path, &manifest).unwrap();
        assert!(matches!(
            run(),
            Err(mgb_ops::app::OperationError::InvalidPrepared { .. })
        ));
    }
    fs::write(&manifest_path, &original).unwrap();
    fs::write(root.join("unexpected"), b"extra").unwrap();
    assert!(matches!(
        run(),
        Err(mgb_ops::app::OperationError::InvalidPrepared { .. })
    ));
    fs::remove_file(root.join("unexpected")).unwrap();
    fs::write(&manifest_path, &original).unwrap();
    let mut manifest: serde_json::Value = mgb_ops::store::read_draft(&manifest_path).unwrap();
    manifest["recipe"]["document"]["time_zone"] = "Invalid/Zone".into();
    mgb_ops::store::write_draft(&manifest_path, &manifest).unwrap();
    assert!(matches!(
        run(),
        Err(mgb_ops::app::OperationError::InvalidPrepared { .. })
    ));
    fs::write(&manifest_path, original).unwrap();
    let input = root.join("baseline/Input/mini.gtp");
    let backup = fs::read(&input).unwrap();
    fs::write(&input, b"changed").unwrap();
    assert!(matches!(
        run(),
        Err(mgb_ops::app::OperationError::InvalidPrepared { .. })
    ));
    fs::write(&input, backup).unwrap();
    #[cfg(unix)]
    {
        fs::remove_file(&input).unwrap();
        std::os::unix::fs::symlink(path.join("request.toml"), &input).unwrap();
        assert!(matches!(
            run(),
            Err(mgb_ops::app::OperationError::InvalidPrepared { .. })
        ));
    }
}

#[cfg(unix)]
#[test]
fn spawn_failure_is_retained_as_failed_history() {
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir_all("runs").unwrap();
    let dir = tempfile::tempdir_in("runs").unwrap();
    let path = dir.path().canonicalize().unwrap();
    fixture(&path);
    fs::set_permissions(path.join("engine"), fs::Permissions::from_mode(0o644)).unwrap();
    mgb_ops::app::prepare(mgb_ops::app::PreparationRequest {
        workspace: path.clone(),
        invocation_dir: path.clone(),
        request_file: "request.toml".into(),
        output: "prepared".into(),
    })
    .unwrap();
    let result = execute_replacing_inputs(mgb_ops::app::ExecutionRequest {
        workspace: path.clone(),
        invocation_dir: path.clone(),
        prepared: "prepared".into(),
    })
    .unwrap_err();
    let mgb_ops::OperationError::BatchFailed { report } = result else {
        panic!("expected failure")
    };
    assert!(matches!(report.status, mgb_ops::app::BatchStatus::Failed));
    assert!(report.scenarios.iter().all(|scenario| {
        scenario
            .error
            .as_ref()
            .unwrap()
            .message
            .contains("spawn failed")
    }));
}

#[cfg(unix)]
#[test]
fn readonly_baseline_is_copied_to_writable_private_inputs() {
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir_all("runs").unwrap();
    let dir = tempfile::tempdir_in("runs").unwrap();
    let path = dir.path().canonicalize().unwrap();
    fixture(&path);
    fs::create_dir(path.join("Input/states")).unwrap();
    fs::write(path.join("Input/states/state.hot"), b"original state").unwrap();
    for name in ["config.nml", "states/state.hot"] {
        fs::set_permissions(
            path.join("Input").join(name),
            fs::Permissions::from_mode(0o444),
        )
        .unwrap();
    }
    let original = fs::read(path.join("Input/config.nml")).unwrap();
    mgb_ops::app::prepare(mgb_ops::app::PreparationRequest {
        workspace: path.clone(),
        invocation_dir: path.clone(),
        request_file: "request.toml".into(),
        output: "prepared".into(),
    })
    .unwrap();
    let report = execute_replacing_inputs(mgb_ops::app::ExecutionRequest {
        workspace: path.clone(),
        invocation_dir: path.clone(),
        prepared: "prepared".into(),
    })
    .unwrap();
    assert!(matches!(
        report.status,
        mgb_ops::app::BatchStatus::Completed
    ));
    for name in ["config.nml"] {
        for baseline in [path.join("Input"), path.join("prepared/baseline/Input")] {
            assert_eq!(
                fs::metadata(baseline.join(name))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o444
            );
        }
        for scenario in ["zero", "other"] {
            assert!(
                fs::metadata(report.run_root.join(scenario).join(name))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o200
                    != 0
            );
        }
    }
    assert_eq!(fs::read(path.join("Input/config.nml")).unwrap(), original);
}

#[test]
fn preparation_applies_selected_observation_and_forecast_edits() {
    use chrono::{TimeZone, Utc};
    use mgb_ops::store::{
        ForecastCatalog, ForecastProvider, ForecastSource, GridSeries, IntervalAxis, Provenance,
        RegularGridSpec, TimeInterval,
    };
    use mgb_ops::{ObservationReplacement, ReplacementKind};
    use sha2::{Digest, Sha256};
    fs::create_dir_all("runs").unwrap();
    let dir = tempfile::tempdir_in("runs").unwrap();
    let path = dir.path().canonicalize().unwrap();
    fixture(&path);
    let replacements = vec![
        ObservationReplacement {
            replacement_id: "period".into(),
            station_id: "s".into(),
            variable: "rain".into(),
            kind: ReplacementKind::Period,
            start_at: time("2026-01-01T01:00:00"),
            end_at: Some(time("2026-01-01T03:00:00")),
            value: Some(2.0),
            reason: "period".into(),
        },
        ObservationReplacement {
            replacement_id: "point".into(),
            station_id: "s".into(),
            variable: "rain".into(),
            kind: ReplacementKind::Point,
            start_at: time("2026-01-01T02:00:00"),
            end_at: None,
            value: Some(4.0),
            reason: "point".into(),
        },
    ];
    let mut store = ObservationStore::open_writable(&path.join("observations")).unwrap();
    store.register_replacements(replacements.clone()).unwrap();
    drop(store);
    let source_bytes = b"forecast fixture";
    fs::write(path.join("forecast.grib2"), source_bytes).unwrap();
    let hash = format!("{:x}", Sha256::digest(source_bytes));
    let settings = serde_json::json!({"provider":"noaa","model":"gfs","product":"fc","cycle_utc":"2026-01-01T02:00:00Z","operation_timezone":"UTC","crop_bbox":[-1.,-1.,1.,1.]});
    let source_id = "a".repeat(64);
    let source = ForecastSource {
        source_id: source_id.clone(),
        provider: ForecastProvider::Noaa,
        model: "gfs".into(),
        product: "fc".into(),
        cycle_utc: Utc.with_ymd_and_hms(2026, 1, 1, 2, 0, 0).unwrap(),
        files: vec![mgb_ops::store::ForecastSourceFile {
            source: mgb_ops::store::DatasetSource {
                provider: "noaa".into(),
                source_id: "fixture.grib2".into(),
                sha256: hash,
                byte_length: source_bytes.len() as u64,
                request_start: None,
                request_end: None,
            },
            kind: mgb_ops::store::ForecastFileKind::Data,
            request_bbox: None,
            lead_hours: None,
            intervals: vec![],
        }],
        normalization_json: settings.clone(),
    };
    let native = GridSeries {
        timeline: IntervalAxis {
            time_zone: "UTC".into(),
            bounds: vec![TimeInterval {
                start: time("2026-01-01T02:00:00"),
                end: time("2026-01-01T03:00:00"),
            }],
        },
        grid: RegularGridSpec::new([-1., -1., 1., 1.], 1.).unwrap(),
        values: vec![2.; 16],
        valid: vec![true; 16],
        provenance: Provenance {
            source_ids: vec![source_id],
            processing: serde_json::json!({"normalization":settings}),
        },
    };
    let mut catalog = ForecastCatalog::open(
        &path,
        Path::new("assets/registry.sqlite"),
        Path::new("assets/objects/forecast"),
    )
    .unwrap();
    let asset = catalog
        .register_native(&path.join("forecast.grib2"), &source, &native)
        .unwrap();
    let edits: Vec<_> = [2., 3.]
        .into_iter()
        .map(|multiplication_factor| mgb_ops::store::ScenarioGridEdit {
            start: time("2026-01-01T02:00:00"),
            end: time("2026-01-01T03:00:00"),
            bbox: None,
            multiplication_factor,
            rotation_deg: 0.,
            shift_lon_pixels: 0.,
            shift_lat_pixels: 0.,
        })
        .collect();
    drop(catalog);
    let mut document: mgb_ops::PreparationDocument =
        toml::from_str(&fs::read_to_string(path.join("request.toml")).unwrap()).unwrap();
    document.observed.replacement_ids = replacements
        .iter()
        .map(|r| r.replacement_id.clone())
        .collect();
    document.forecasts.catalog = "assets/registry.sqlite".into();
    document.scenarios.truncate(1);
    document.scenarios[0].id = "corrected".into();
    document.scenarios[0].asset_id = Some(asset.asset_id.clone());
    document.scenarios[0].edits = edits;
    let prepared = mgb_ops::prepare_typed(mgb_ops::TypedPreparationRequest {
        workspace: path.clone(),
        invocation_dir: path.clone(),
        output: "registered".into(),
        document,
        replacements: Some(replacements),
    })
    .unwrap();
    let forcing =
        mgb_ops::store::read_basin_forcing(&prepared.prepared.join("forcing/corrected.nc"))
            .unwrap();
    assert_eq!(forcing.values.len(), 3);
    for (actual, expected) in forcing.values.iter().zip([2.0, 4.0, 12.0]) {
        assert!((actual - expected).abs() < 1e-10);
    }
}

#[test]
fn cancellation_reaps_engines_archives_outcomes_and_releases_lock() {
    use std::time::{Duration, Instant};
    fs::create_dir_all("runs").unwrap();
    let dir = tempfile::tempdir_in("runs").unwrap();
    let root = dir.path().canonicalize().unwrap();
    fixture(&root);
    mgb_ops::prepare(mgb_ops::PreparationRequest {
        workspace: root.clone(),
        invocation_dir: root.clone(),
        request_file: "request.toml".into(),
        output: "prepared".into(),
    })
    .unwrap();
    let previous = execute_replacing_inputs(mgb_ops::ExecutionRequest {
        workspace: root.clone(),
        invocation_dir: root.clone(),
        prepared: "prepared".into(),
    })
    .unwrap();
    let previous_values = fs::read(previous.run_root.join("zero/simulation.nc")).unwrap();
    add_scenarios(&root, &["third"]);
    fs::write(root.join("Input/hru.def"), "sleep:other\nsleep:third\n").unwrap();
    mgb_ops::prepare(mgb_ops::PreparationRequest {
        workspace: root.clone(),
        invocation_dir: root.clone(),
        request_file: "request.toml".into(),
        output: "cancellable".into(),
    })
    .unwrap();
    let control = reviewed_replacement_control(&root);
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            mgb_ops::execute_prepared_controlled(
                mgb_ops::ExecutionRequest {
                    workspace: root.clone(),
                    invocation_dir: root.clone(),
                    prepared: "cancellable".into(),
                },
                &control,
            )
        });
        let deadline = Instant::now() + Duration::from_secs(90);
        let (attempt, pids) = loop {
            let progress = control.progress();
            if let Some(progress) = progress
                && let Some(attempt) = progress.attempt
            {
                let one = attempt.join(".engine/other/pid");
                let two = attempt.join(".engine/third/pid");
                if one.is_file() && two.is_file() && attempt.join("zero/simulation.nc").is_file() {
                    break (
                        attempt,
                        vec![
                            fs::read_to_string(one).unwrap(),
                            fs::read_to_string(two).unwrap(),
                        ],
                    );
                }
            }
            assert!(Instant::now() < deadline, "engines did not start");
            std::thread::sleep(Duration::from_millis(20));
        };
        let second = execute_replacing_inputs(mgb_ops::ExecutionRequest {
            workspace: root.clone(),
            invocation_dir: root.clone(),
            prepared: "cancellable".into(),
        });
        assert!(matches!(second, Err(mgb_ops::OperationError::Busy { .. })));
        control.cancel();
        let result = worker.join().unwrap();
        let Err(mgb_ops::OperationError::BatchFailed { report }) = result else {
            panic!("expected cancellation")
        };
        assert!(!attempt.exists());
        #[cfg(target_os = "linux")]
        for pid in pids {
            assert!(!Path::new("/proc").join(pid.trim()).exists());
        }
        let manifest: serde_json::Value = mgb_ops::store::read_draft(&report.run_artifact).unwrap();
        assert_eq!(manifest["state"], "cancelled");
        assert_eq!(manifest["scenarios"][0]["state"], "completed");
        assert_eq!(
            mgb_ops::store::active_experiment_id(&root)
                .unwrap()
                .as_deref(),
            Some(previous.run_id.as_str())
        );
        assert_eq!(
            fs::read(previous.run_root.join("zero/simulation.nc")).unwrap(),
            previous_values
        );
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(root.join(".operation.lock"))
            .unwrap();
        lock.try_lock().unwrap();
    });
}

#[cfg(unix)]
#[test]
fn cli_sigint_cancels_history_and_reaps_child() {
    use std::time::{Duration, Instant};
    fs::create_dir_all("runs").unwrap();
    let dir = tempfile::tempdir_in("runs").unwrap();
    let root = dir.path().canonicalize().unwrap();
    fixture(&root);
    fs::write(root.join("Input/hru.def"), "log:zero\nsleep:zero\n").unwrap();
    mgb_ops::prepare(mgb_ops::PreparationRequest {
        workspace: root.clone(),
        invocation_dir: root.clone(),
        request_file: "request.toml".into(),
        output: "prepared".into(),
    })
    .unwrap();
    let mut cli = Command::new(env!("CARGO_BIN_EXE_mgb-ops"))
        .args(["operation", "execute", "--workspace"])
        .arg(&root)
        .arg("--prepared")
        .arg(root.join("prepared"))
        .arg("--json")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(90);
    let (attempt, pid) = 'waiting: loop {
        if let Ok(entries) = fs::read_dir(root.join("work")) {
            for entry in entries.flatten() {
                let attempt = entry.path();
                if let Ok(pid) = fs::read_to_string(attempt.join(".engine/zero/pid")) {
                    break 'waiting (attempt, pid);
                }
            }
        }
        if let Some(status) = cli.try_wait().unwrap() {
            panic!("CLI exited before history started: {status}");
        }
        if Instant::now() >= deadline {
            let _ = cli.kill();
            let _ = cli.wait();
            panic!("history did not start");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(
        Command::new("kill")
            .args(["-INT", &cli.id().to_string()])
            .status()
            .unwrap()
            .success()
    );
    let output = cli.wait_with_output().unwrap();
    assert!(!output.status.success());
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["kind"], "batch_failed");
    let progress = String::from_utf8(output.stderr).unwrap();
    assert!(progress.contains("[MGB scenario zero stdout] output for zero"));
    assert!(progress.contains("Run failed: operation cancelled"));
    assert!(!attempt.exists());
    let archive = Path::new(result["report"]["run_artifact"].as_str().unwrap());
    let manifest: serde_json::Value = mgb_ops::store::read_draft(archive).unwrap();
    assert_eq!(manifest["state"], "cancelled");
    assert_eq!(manifest["scenarios"][0]["error"]["stage"], "execution");

    #[cfg(target_os = "linux")]
    assert!(!Path::new("/proc").join(pid.trim()).exists());
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(root.join(".operation.lock"))
        .unwrap();
    lock.try_lock().unwrap();
}

#[test]
fn failed_worker_tree_is_removed_after_workers_stop_and_lock_releases() {
    use std::time::{Duration, Instant};
    fs::create_dir_all("runs").unwrap();
    let dir = tempfile::tempdir_in("runs").unwrap();
    let root = dir.path().canonicalize().unwrap();
    fixture(&root);
    fs::write(root.join("Input/hru.def"), "sleep:other\n").unwrap();
    mgb_ops::prepare(mgb_ops::PreparationRequest {
        workspace: root.clone(),
        invocation_dir: root.clone(),
        request_file: "request.toml".into(),
        output: "prepared".into(),
    })
    .unwrap();
    let control = mgb_ops::OperationControl::default();
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            mgb_ops::execute_prepared_controlled(
                mgb_ops::ExecutionRequest {
                    workspace: root.clone(),
                    invocation_dir: root.clone(),
                    prepared: "prepared".into(),
                },
                &control,
            )
        });
        let deadline = Instant::now() + Duration::from_secs(90);
        let attempt = loop {
            if let Some(attempt) = control.progress().and_then(|p| p.attempt)
                && attempt.join(".engine/other/pid").is_file()
            {
                break attempt;
            }
            assert!(Instant::now() < deadline, "scenario did not start");
            std::thread::sleep(Duration::from_millis(10));
        };
        fs::remove_dir_all(attempt.join(".engine/zero")).unwrap();
        fs::write(attempt.join(".engine/zero"), b"blocked").unwrap();
        control.cancel();
        let result = worker.join().unwrap();
        let Err(mgb_ops::OperationError::BatchFailed { report }) = result else {
            panic!("expected cancelled batch")
        };
        assert!(report.run_artifact.is_file());
        assert!(!attempt.exists());
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(root.join(".operation.lock"))
            .unwrap();
        lock.try_lock().unwrap();
    });
}

#[test]
fn workspace_parameters_resolve_cycles_and_freeze_forecast_corrections_once() {
    use chrono::Duration;
    use mgb_ops::app::{ForecastAdjustment, OperationalRun, RunScenario, ScenarioBase};
    use mgb_ops::store::{
        CanonicalForecastMetadata, ForecastCatalog, GridSeries, IntervalAxis, Provenance,
        RegularGridSpec, TimeInterval,
    };

    fs::create_dir_all("runs").unwrap();
    let fixture_dir = tempfile::tempdir_in("runs").unwrap();
    let root = fixture_dir.path().canonicalize().unwrap();
    let mut batch = fixture(&root);
    batch.samples.push(ObservationSample {
        series_id: "r".into(),
        observed_at: time("2026-01-01T00:00:00"),
        value: Some(ObservationValue::RainMm(1.0)),
    });
    configure_workspace(&root, &batch);

    let reference = time("2026-01-01T02:00:00");
    let grid = RegularGridSpec::new([-1.0, -1.0, 1.0, 1.0], 1.0).unwrap();
    let cells = grid.latitudes.len() * grid.longitudes.len();
    let forecasts = mgb_ops::app::forecast_assets(&root);
    let mut catalog =
        ForecastCatalog::open(&root, &forecasts, Path::new("assets/objects/forecast")).unwrap();
    for (product, cycle_hour, hours) in [
        ("hourly", 0, 25),
        ("hourly", 2, 25),
        ("hourly", 3, 25),
        ("short", 2, 24),
        ("alternate", 2, 25),
    ] {
        let source = root.join(format!("source-{product}-{cycle_hour}.nc"));
        mgb_ops::store::write_grid_series(
            &source,
            &GridSeries {
                timeline: IntervalAxis {
                    time_zone: "UTC".into(),
                    bounds: vec![TimeInterval {
                        start: reference,
                        end: reference + Duration::hours(hours),
                    }],
                },
                values: vec![2.0 * hours as f64; cells],
                valid: vec![true; cells],
                grid: grid.clone(),
                provenance: Provenance {
                    source_ids: vec!["forecast-fixture".into()],
                    processing: serde_json::json!({}),
                },
            },
        )
        .unwrap();
        catalog
            .register_canonical(
                &source,
                &CanonicalForecastMetadata {
                    provider: "fixture".into(),
                    model: "native".into(),
                    product: product.into(),
                    cycle_utc: time(&format!("2026-01-01T{cycle_hour:02}:00:00")).and_utc(),
                },
            )
            .unwrap();
        fs::remove_file(source).unwrap();
    }
    let mut operation = OperationalRun::open_workspace(root.clone(), reference.and_utc()).unwrap();
    let defaults = operation.default_scenarios().unwrap();
    assert_eq!(defaults, [RunScenario::parse("zero").unwrap()]);
    assert_eq!(operation.available_forecasts().unwrap().len(), 3);
    let newest = catalog
        .asset_choices()
        .unwrap()
        .into_iter()
        .find(|asset| asset.product == "hourly" && asset.cycle_utc == "2026-01-01T02:00:00Z")
        .unwrap();
    let forecast = newest.asset_id.clone();
    let (newest, _) = catalog.load_native(&newest.asset_id).unwrap();
    let native = root.join(&newest.native_artifact);
    let mut corrupted = fs::read(&native).unwrap();
    let original_bytes = corrupted.clone();
    corrupted[0] ^= 1;
    fs::write(&native, corrupted).unwrap();
    assert!(!operation.available_forecasts().unwrap().contains(&forecast));
    assert!(
        operation
            .set_scenarios(&["fixture/native/hourly@2026-01-01T00:00:00Z".into()])
            .is_err()
    );
    fs::write(&native, original_bytes).unwrap();
    let scenario = RunScenario {
        inputs: None,
        id: "variant".into(),
        base: ScenarioBase::Forecast {
            forecast: forecast.clone(),
        },
        edits: [2.0, 3.0]
            .into_iter()
            .map(|multiplication_factor| ForecastAdjustment {
                start: reference,
                end: reference + Duration::hours(25),
                bbox: None,
                multiplication_factor,
                rotation_deg: 0.,
                shift_lon_pixels: 0.,
                shift_lat_pixels: 0.,
            })
            .collect(),
    };
    let preview = operation.preview_forecast(&scenario).unwrap();
    assert_eq!(preview.raw[0].values[0], 2.0);
    assert_eq!(preview.corrected[0].values[0], 12.0);
    let cli = Command::new(env!("CARGO_BIN_EXE_mgb-ops"))
        .current_dir(&root)
        .args([
            "operation",
            "prepare",
            "--workspace",
            ".",
            "--output",
            "prepared",
            "--scenario",
            "zero",
            "--scenario",
            &forecast,
            "--scenario",
        ])
        .arg(serde_json::to_string(&scenario).unwrap())
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&cli.stdout),
        String::from_utf8_lossy(&cli.stderr)
    );
    let prepared = root.join("prepared");
    let manifest = mgb_ops::store::read_operation_manifest(&prepared).unwrap();
    assert_eq!(manifest.scenarios.len(), 3);
    let corrected = &manifest.scenarios[2].id;
    let edits = &manifest.recipe.workspace_scenarios.as_ref().unwrap()[2].edits;
    assert_eq!(edits[0].multiplication_factor, 2.0);
    assert_eq!(edits[1].multiplication_factor, 3.0);
    assert!(!prepared.join("request.toml").exists());
    assert!(prepared.join("sources/forecasts").exists());
    let working = mgb_ops::store::read_grid_series(
        &prepared
            .join("checkpoints/forecast")
            .join(corrected)
            .join("working.nc"),
    )
    .unwrap();
    assert_eq!(working.values[0], preview.corrected[0].values[0]);
    assert!(
        !working
            .provenance
            .processing
            .to_string()
            .contains("multiplication_factor")
    );

    operation
        .set_scenarios(&[
            "zero".into(),
            forecast.clone(),
            serde_json::to_string(&scenario).unwrap(),
        ])
        .unwrap();
    let run = operation.run_all_report(&reviewed_replacement_control(&root));
    assert!(run.error.is_none(), "{:?}", run.error);
    let first = run.execution.unwrap();
    let cleanup =
        mgb_ops::app::prune_workspace_history(&root, "2099-01-01T00:00:00Z", true).unwrap();
    assert!(cleanup.protected_runs.contains(&first.run_id));
    assert!(root.join("assets/registry.forecast.lock").is_file());
    assert!(
        mgb_ops::store::read_input_set(&root.join("runs").join(format!("{}.toml", first.run_id)))
            .is_ok()
    );
    let active = mgb_ops::store::read_retained_manifest(&first.run_root).unwrap();
    assert_eq!(
        active.recipe.workspace_scenarios.as_ref().unwrap()[2].edits,
        *edits
    );

    operation
        .set_scenarios(&["missing-provider".into()])
        .unwrap();
    let failed = operation.run_all_report(&reviewed_replacement_control(&root));
    assert!(failed.error.is_some());
    assert_eq!(
        mgb_ops::discover_trials(&root).unwrap(),
        std::slice::from_ref(&first.run_root)
    );
    let second = execute_replacing_inputs(mgb_ops::ExecutionRequest {
        workspace: root.clone(),
        invocation_dir: root.clone(),
        prepared,
    })
    .unwrap();
    assert_ne!(first.run_id, second.run_id);
    let id = &first.run_id;
    let saved: serde_json::Value =
        mgb_ops::store::read_draft(&root.join("runs").join(format!("{id}.toml"))).unwrap();
    assert_eq!(
        saved["recipe"]["workspace_scenarios"][2]["edits"],
        serde_json::to_value(edits).unwrap()
    );
    assert!(first.run_root.exists());
    assert_eq!(first.run_root, root.join("cache"));
}

fn reviewed_replacement_control(workspace: &Path) -> mgb_ops::OperationControl {
    let mut control = mgb_ops::OperationControl::default();
    if let Some(id) = mgb_ops::store::active_experiment_id(workspace).unwrap() {
        let record: toml::Value = toml::from_str(
            &fs::read_to_string(workspace.join("runs").join(format!("{id}.toml"))).unwrap(),
        )
        .unwrap();
        let decision = if record["retained"].as_bool() == Some(true) {
            mgb_ops::store::RetentionDecision::Retain
        } else {
            mgb_ops::store::RetentionDecision::Discard
        };
        control = control.with_replacement(mgb_ops::store::CacheReplacement {
            expected_active: Some(id),
            decision,
        });
    }
    control
}

fn execute_replacing_inputs(
    request: mgb_ops::ExecutionRequest,
) -> Result<mgb_ops::ExecutionReport, mgb_ops::OperationError> {
    let mut control = mgb_ops::OperationControl::default();
    if let Some(id) = mgb_ops::store::active_experiment_id(&request.workspace).unwrap() {
        control = control.with_replacement(mgb_ops::store::CacheReplacement {
            expected_active: Some(id),
            decision: mgb_ops::store::RetentionDecision::Discard,
        });
    }
    mgb_ops::execute_prepared_controlled(request, &control)
}

#[test]
fn independent_historical_scenarios_replay_in_a_new_workspace_without_original_sources() {
    fs::create_dir_all("runs").unwrap();
    let dir = tempfile::tempdir_in("runs").unwrap();
    let base = dir.path().canonicalize().unwrap();
    let original = base.join("original");
    fs::create_dir(&original).unwrap();
    let mut second = fixture(&original);
    for sample in &mut second.samples {
        sample.value = Some(ObservationValue::RainMm(2.));
    }
    second.offsets[0].offset_m = 0.209;
    ObservationStore::create(&original.join("observations-second"), "UTC")
        .unwrap()
        .write_batch(&second)
        .unwrap();
    let mut document: mgb_ops::PreparationDocument =
        toml::from_str(&fs::read_to_string(original.join("request.toml")).unwrap()).unwrap();
    document.forecast_first_end = None;
    document.forecast_last_end = None;
    let mut scenarios = Vec::new();
    for (id, source) in [("first", "observations"), ("second", "observations-second")] {
        let mut observed = document.observed.clone();
        observed.path = source.into();
        scenarios.push(mgb_ops::store::ScenarioDocument {
            id: id.into(),
            asset_id: None,
            base: None,
            edits: Vec::new(),
            inputs: Some(mgb_ops::store::ScenarioInputs {
                observed: Some(observed),
                geometry: Some(document.geometry.clone()),
                engine: Some(document.engine.clone()),
                ..Default::default()
            }),
        });
    }
    document.scenarios = scenarios;
    document.observed.path = "unused-default-registry".into();
    document.geometry.mini_gtp = "unused-default-geometry".into();
    document.engine.input_dir = "unused-default-inputs".into();
    let prepared = mgb_ops::app::prepare_typed(mgb_ops::app::TypedPreparationRequest {
        workspace: original.clone(),
        invocation_dir: original.clone(),
        output: "prepared".into(),
        document,
        replacements: None,
    })
    .unwrap();
    let report = mgb_ops::execute_prepared(mgb_ops::ExecutionRequest {
        workspace: original.clone(),
        invocation_dir: original.clone(),
        prepared: prepared.prepared,
    })
    .unwrap();
    assert!(matches!(report.status, mgb_ops::BatchStatus::Completed));
    let read = |root: &Path, id: &str| {
        mgb_ops::store::read_result_series(&root.join(id).join("simulation.nc")).unwrap()
    };
    assert_eq!(read(&report.run_root, "first").precipitation, [1., 1.]);
    assert_eq!(read(&report.run_root, "second").precipitation, [2., 2.]);
    let manifest = mgb_ops::store::read_retained_manifest(&report.run_root).unwrap();
    assert_eq!(manifest.recipe.scenario_inputs.len(), 2);
    assert_eq!(
        manifest.recipe.for_scenario("first").offsets[0].offset_m,
        0.609
    );
    assert_eq!(
        manifest.recipe.for_scenario("second").offsets[0].offset_m,
        0.209
    );
    assert!(
        manifest
            .recipe
            .scenario_inputs
            .values()
            .all(|r| r.forecast_count == 0)
    );
    let exported = base.join("bundle");
    mgb_ops::app::export_run(&report.run_root, None, &exported).unwrap();
    let receiver = base.join("receiver");
    fs::create_dir(&receiver).unwrap();
    fs::copy(
        original.join("prepared/baseline/engine"),
        receiver.join("engine"),
    )
    .or_else(|_| fs::copy(original.join("engine"), receiver.join("engine")))
    .unwrap();
    fs::remove_dir_all(&original).unwrap();
    let replay = mgb_ops::app::regenerate_run(
        &receiver,
        &exported,
        &receiver.join("engine"),
        &Default::default(),
    )
    .unwrap();
    assert!(matches!(replay.status, mgb_ops::BatchStatus::Completed));
    assert_eq!(read(&replay.run_root, "first").precipitation, [1., 1.]);
    assert_eq!(read(&replay.run_root, "second").precipitation, [2., 2.]);
    mgb_ops::app::keep_workspace_results(&receiver, &replay.run_id, true).unwrap();
    mgb_ops::app::prune_workspace_history(&receiver, "2100-01-01T00:00:00Z", true).unwrap();
    let saved = base.join("saved-after-prune");
    mgb_ops::app::save_workspace_inputs(&receiver, &saved).unwrap();
    assert_eq!(
        mgb_ops::store::read_input_set(&saved)
            .unwrap()
            .recipe
            .scenario_inputs
            .len(),
        2
    );
}

#[test]
fn registered_inputs_are_reused_and_retained_without_a_decision() {
    fs::create_dir_all("runs").unwrap();
    let dir = tempfile::tempdir_in("runs").unwrap();
    let root = dir.path().canonicalize().unwrap();
    let mut batch = fixture(&root);
    batch.samples.push(ObservationSample {
        series_id: "r".into(),
        observed_at: time("2026-01-01T00:00:00"),
        value: Some(ObservationValue::RainMm(1.0)),
    });
    configure_workspace(&root, &batch);
    let session = mgb_ops::app::Session::new(mgb_ops::InspectionRequest {
        workspace: root.clone(),
        invocation_dir: root.clone(),
        config: None,
        gpkg_path: None,
        engine_executable: None,
        engine_input_dir: None,
    });
    let first = mgb_ops::app::capture_workspace_inputs(&session, &Default::default()).unwrap();
    let first_root = root.join("runs").join(format!("{}.toml", first.id));
    let second = mgb_ops::app::capture_workspace_inputs(&session, &Default::default()).unwrap();
    assert_ne!(first.id, second.id);
    let retained = mgb_ops::store::read_input_set(&first_root).unwrap();
    assert_eq!(retained.id, first.id);
    for entry in &first.objects {
        assert!(
            second
                .objects
                .iter()
                .any(|candidate| candidate.path == entry.path && candidate.object == entry.object)
        );
    }
    let saved = root.join("saved-inputs");
    mgb_ops::app::save_registered_inputs(&root, &second.id, &saved).unwrap();
    let report = session
        .run_setup()
        .unwrap()
        .operation
        .run_all_report(&reviewed_replacement_control(&root));
    assert!(report.error.is_none(), "{:?}", report.error);
    let report = report.execution.unwrap();
    let manifest = mgb_ops::store::read_retained_manifest(&report.run_root).unwrap();
    let frozen = mgb_ops::app::current_workspace_inputs(&root)
        .unwrap()
        .unwrap();
    assert_eq!(report.run_id, frozen.id);
    assert_eq!(manifest.inputs, frozen.files);
    assert!(mgb_ops::store::read_input_set(&first_root).is_ok());
    let source = saved.join("runs").join(format!("{}.toml", second.id));
    let mut changed: serde_json::Value = mgb_ops::store::read_draft(&source).unwrap();
    changed["inputs"]["files"] = serde_json::json!([]);
    mgb_ops::store::write_draft(&source, &changed).unwrap();
    assert!(mgb_ops::store::read_input_set(&saved).is_err());
    assert!(report.run_artifact.is_file());
}

#[test]
fn history_pruning_preserves_kept_replay_and_reclaims_only_unreferenced_versions() {
    fs::create_dir_all("runs").unwrap();
    let dir = tempfile::tempdir_in("runs").unwrap();
    let root = dir.path().canonicalize().unwrap();
    let mut batch = fixture(&root);
    batch.samples.push(ObservationSample {
        series_id: "r".into(),
        observed_at: time("2026-01-01T00:00:00"),
        value: Some(ObservationValue::RainMm(1.0)),
    });
    configure_workspace(&root, &batch);
    let run = || {
        let operation =
            mgb_ops::app::OperationalRun::open_workspace(root.clone(), chrono::Utc::now()).unwrap();
        let report = operation.run_all_report(&reviewed_replacement_control(&root));
        assert!(report.error.is_none(), "{:?}", report.error);
        report.execution.unwrap()
    };
    let vegetation = fs::read_to_string(root.join("Input/vegetation.par")).unwrap();
    fs::write(
        root.join("Input/vegetation.par"),
        vegetation.replace("0.12", "0.13"),
    )
    .unwrap();
    let first = run();
    mgb_ops::app::keep_workspace_results(&root, &first.run_id, true).unwrap();
    let first_manifest = mgb_ops::store::read_retained_manifest(&first.run_root).unwrap();
    let selected = root.join("runs").join(format!("{}.toml", first.run_id));
    let before =
        mgb_ops::store::read_result_series(&first.run_root.join("zero/simulation.nc")).unwrap();
    fs::write(
        root.join("Input/vegetation.par"),
        vegetation.replace("0.12", "0.14"),
    )
    .unwrap();
    let second = run();
    let second_inputs = mgb_ops::store::current_input_set(&root).unwrap().unwrap();
    let second_set = mgb_ops::store::read_input_set(
        &root.join("runs").join(format!("{}.toml", second_inputs.id)),
    )
    .unwrap();
    let orphan = second_set
        .objects
        .iter()
        .find(|o| o.path == Path::new("baseline/Input/vegetation.par"))
        .unwrap()
        .member
        .clone()
        .unwrap();
    let mut registry =
        ObservationStore::open_writable(&root.join("assets/registry.sqlite")).unwrap();
    let mut station = batch.stations[0].clone();
    station.name = "Updated inventory after acquisition".into();
    registry.update_station_inventory(&[station]).unwrap();
    let new_revision = registry.revision().unwrap();
    assert!(new_revision > first_manifest.recipe.document.observed.revision.unwrap());
    drop(registry);
    fs::write(
        root.join("Input/vegetation.par"),
        vegetation.replace("0.12", "0.15"),
    )
    .unwrap();
    let latest = run();
    let revision_before_prune =
        ObservationStore::open_read_only(&root.join("assets/registry.sqlite"))
            .unwrap()
            .revision()
            .unwrap();
    let cutoff = "2099-01-01T00:00:00Z";
    // A plausible but wrong extant selection must not let GC erase the real
    // inputs of either an active or explicitly kept run.
    for report in [&first, &latest] {
        let original = fs::read(&report.run_artifact).unwrap();
        let mut wrong: toml::Value =
            toml::from_str(std::str::from_utf8(&original).unwrap()).unwrap();
        wrong["recipe"]["registered_inputs"].as_array_mut().unwrap()[0]["member"] =
            "missing.nc".into();
        mgb_ops::store::write_draft(&report.run_artifact, &wrong).unwrap();
        assert!(mgb_ops::app::prune_workspace_history(&root, cutoff, true).is_err());
        assert!(second.run_artifact.is_file());
        assert!(root.join("assets/objects/model").join(&orphan).is_file());
        fs::write(&report.run_artifact, original).unwrap();
    }
    let preview = mgb_ops::app::prune_workspace_history(&root, cutoff, false).unwrap();
    assert!(preview.runs.contains(&second.run_id));
    assert!(!preview.runs.contains(&first.run_id));
    assert!(!preview.runs.contains(&latest.run_id));
    assert!(!preview.applied);
    assert!(
        root.join("runs")
            .join(format!("{}.toml", second.run_id))
            .is_file()
    );
    assert!(root.join("assets/objects/model").join(&orphan).is_file());
    let applied = mgb_ops::app::prune_workspace_history(&root, cutoff, true).unwrap();
    assert!(applied.applied);
    assert!(applied.reclaimable_bytes > 0);
    assert!(
        !root
            .join("runs")
            .join(format!("{}.toml", second.run_id))
            .exists()
    );
    assert!(!root.join("assets/objects/model").join(&orphan).exists());
    assert_eq!(
        ObservationStore::open_read_only(&root.join("assets/registry.sqlite"))
            .unwrap()
            .revision()
            .unwrap(),
        revision_before_prune
    );
    let replay = mgb_ops::app::execute_input_set(
        &root,
        &selected,
        &root.join("engine"),
        &reviewed_replacement_control(&root),
    )
    .unwrap();
    let after =
        mgb_ops::store::read_result_series(&replay.run_root.join("zero/simulation.nc")).unwrap();
    assert_eq!(before.timeline, after.timeline);
    assert_eq!(before.precipitation, after.precipitation);
    assert_eq!(before.flow, after.flow);
    assert_eq!(before.raw_level_m, after.raw_level_m);
    let reference: toml::Value =
        toml::from_str(&fs::read_to_string(first.run_root.join("active.toml")).unwrap()).unwrap();
    assert_eq!(reference.as_table().unwrap().len(), 1);
    assert_eq!(reference["run_id"].as_str(), Some(replay.run_id.as_str()));
    let record: toml::Value = toml::from_str(
        &fs::read_to_string(root.join("runs").join(format!("{}.toml", first.run_id))).unwrap(),
    )
    .unwrap();
    assert!(record.get("record").is_none());
    assert!(record.get("operation").is_none());
    assert!(record.get("inputs").is_some());
    assert!(record.get("scenarios").is_some());
    mgb_ops::app::keep_workspace_results(&root, &first.run_id, false).unwrap();
    assert!(first.run_root.exists());
    assert_eq!(first.run_root, root.join("cache"));
}

#[test]
fn derived_scenario_failure_retains_captured_inputs_before_engine_execution() {
    fs::create_dir_all("runs").unwrap();
    let dir = tempfile::tempdir_in("runs").unwrap();
    let root = dir.path().canonicalize().unwrap();
    let mut batch = fixture(&root);
    batch.samples.push(ObservationSample {
        series_id: "r".into(),
        observed_at: time("2026-01-01T00:00:00"),
        value: Some(ObservationValue::RainMm(1.0)),
    });
    configure_workspace(&root, &batch);
    let session = mgb_ops::app::Session::new(mgb_ops::InspectionRequest {
        workspace: root.clone(),
        invocation_dir: root.clone(),
        config: None,
        gpkg_path: None,
        engine_executable: None,
        engine_input_dir: None,
    });
    let setup = session.run_setup().unwrap();
    let mut parameters = setup.operation.parameters().clone();
    parameters.scenarios = Some(vec![mgb_ops::app::RunScenario {
        inputs: None,
        id: "outside-grid".into(),
        base: mgb_ops::app::ScenarioBase::Zero,
        edits: vec![mgb_ops::store::ScenarioGridEdit {
            start: time("2026-01-01T02:00:00"),
            end: time("2026-01-01T03:00:00"),
            bbox: None,
            multiplication_factor: 1.0,
            rotation_deg: 0.0,
            shift_lon_pixels: 1000.0,
            shift_lat_pixels: 0.0,
        }],
    }]);
    session
        .update_run_setup(&setup.revision, parameters)
        .unwrap();
    let run = session
        .run_setup()
        .unwrap()
        .operation
        .run_all_report(&mgb_ops::OperationControl::default());
    assert!(run.error.is_some());
    assert!(
        mgb_ops::app::current_workspace_inputs(&root)
            .unwrap()
            .is_none()
    );
    let records: Vec<_> = fs::read_dir(root.join("runs"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(records.len(), 1);
    let retained = mgb_ops::store::read_input_set(&records[0]).unwrap();
    assert!(!retained.files.is_empty());
    assert!(mgb_ops::discover_trials(&root).unwrap().is_empty());
}

#[test]
fn registered_imerg_runs_are_pinned_and_exported_for_replay() {
    use chrono::Duration;
    use mgb_ops::app::OperationalRun;
    use mgb_ops::store::HistoricalRainfall;
    use mgb_ops::store::{GridSeries, IntervalAxis, Provenance, RegularGridSpec, TimeInterval};

    fs::create_dir_all("runs").unwrap();
    let fixture_dir = tempfile::tempdir_in("runs").unwrap();
    let source = fixture_dir.path().join("source");
    fs::create_dir(&source).unwrap();
    let source = source.canonicalize().unwrap();
    let mut batch = fixture(&source);
    // A station is available for levels, but no station rainfall may fill gaps.
    batch.samples.clear();
    configure_workspace(&source, &batch);
    let grid = RegularGridSpec::new([-1.0, -1.0, 1.0, 1.0], 1.0).unwrap();
    let cells = grid.latitudes.len() * grid.longitudes.len();
    let day = |start: NaiveDateTime, value: f64, hours: usize| GridSeries {
        timeline: IntervalAxis {
            time_zone: "UTC".into(),
            bounds: (0..hours)
                .map(|hour| TimeInterval {
                    start: start + Duration::hours(hour as i64),
                    end: start + Duration::hours(hour as i64 + 1),
                })
                .collect(),
        },
        grid: grid.clone(),
        values: vec![value; cells * hours],
        valid: vec![true; cells * hours],
        provenance: Provenance {
            source_ids: vec!["imerg-fixture".into()],
            processing: serde_json::json!({"product": "GPM_3IMERGHH_EARLY_V07"}),
        },
    };
    let previous = source.join("previous-day.nc");
    let current = source.join("current-day.nc");
    let revised = source.join("revised-day.nc");
    let incomplete = source.join("incomplete-day.nc");
    mgb_ops::store::write_grid_series(&previous, &day(time("2025-12-31T00:00:00"), 7.0, 24))
        .unwrap();
    mgb_ops::store::write_grid_series(&current, &day(time("2026-01-01T00:00:00"), 7.0, 24))
        .unwrap();
    mgb_ops::store::write_grid_series(&revised, &day(time("2026-01-01T00:00:00"), 9.0, 24))
        .unwrap();
    mgb_ops::store::write_grid_series(&incomplete, &day(time("2026-01-02T00:00:00"), 7.0, 23))
        .unwrap();
    let previous_id = mgb_ops::app::register_workspace_imerg(&source, &previous).unwrap();
    let current_id = mgb_ops::app::register_workspace_imerg(&source, &current).unwrap();
    assert_eq!(
        mgb_ops::app::register_workspace_imerg(&source, &current).unwrap(),
        current_id
    );
    let revised_id = mgb_ops::app::register_workspace_imerg(&source, &revised).unwrap();
    assert_ne!(current_id, revised_id);
    assert!(mgb_ops::app::register_workspace_imerg(&source, &incomplete).is_err());

    let mut operation = OperationalRun::open_workspace(source.clone(), chrono::Utc::now()).unwrap();
    let mut parameters = operation.parameters().clone();
    parameters.historical_rainfall = Some(HistoricalRainfall::Imerg {
        object_ids: vec![previous_id.clone(), current_id.clone()],
    });
    operation.set_parameters(parameters.clone());
    let prepared = operation
        .prepare_saved(
            source.clone(),
            source.join("imerg-prepared"),
            &Default::default(),
        )
        .unwrap();
    let observed =
        mgb_ops::store::read_basin_forcing(&prepared.prepared.join("forcing/observed.nc")).unwrap();
    assert!(!observed.values.is_empty());
    assert!(observed.valid.iter().all(|valid| *valid));
    assert!(
        observed
            .values
            .iter()
            .all(|value| (*value - 7.0).abs() < 1e-9)
    );
    let report = operation.run_all_report(&reviewed_replacement_control(&source));
    assert!(report.error.is_none(), "{:?}", report.error);
    let run = report.execution.unwrap();
    let selected = mgb_ops::app::current_workspace_inputs(&source)
        .unwrap()
        .unwrap();
    for id in [&previous_id, &current_id] {
        let registered = mgb_ops::store::registered_imerg_path(&source, id).unwrap();
        assert!(
            selected
                .objects
                .iter()
                .any(|object| object.object == "observed"
                    && object.member.as_deref().and_then(Path::file_name)
                        == registered.file_name())
        );
    }
    assert!(mgb_ops::store::registered_imerg(&source, &current_id).is_ok());
    assert!(mgb_ops::store::registered_imerg(&source, &revised_id).is_ok());

    parameters.historical_rainfall = Some(HistoricalRainfall::Imerg {
        object_ids: vec![current_id],
    });
    operation.set_parameters(parameters);
    let failure = operation.run_all_report(&reviewed_replacement_control(&source));
    assert!(
        failure
            .error
            .as_ref()
            .is_some_and(|error| error.to_string().contains("IMERG does not cover")),
        "missing historical coverage must not fall back to stations: {:?}",
        failure.error
    );
    assert_eq!(
        mgb_ops::discover_trials(&source).unwrap(),
        vec![run.run_root.clone()]
    );

    let bundle = fixture_dir.path().join("imerg-bundle");
    assert!(
        mgb_ops::app::export_run(&run.run_root, None, &bundle)
            .unwrap()
            .has_inputs
    );
    fs::remove_dir_all(source.join("assets")).unwrap();
    for path in [&previous, &current, &revised] {
        fs::remove_file(path).unwrap();
    }
    let receiver = fixture_dir.path().join("receiver");
    fs::create_dir(&receiver).unwrap();
    let repeated = mgb_ops::app::regenerate_run(
        &receiver,
        &bundle,
        &source.join("engine"),
        &Default::default(),
    )
    .unwrap();
    assert_eq!(repeated.run_id, "20260101-02");
    let original =
        mgb_ops::store::read_result_series(&run.run_root.join("zero/simulation.nc")).unwrap();
    let replay =
        mgb_ops::store::read_result_series(&repeated.run_root.join("zero/simulation.nc")).unwrap();
    assert_eq!(original.timeline, replay.timeline);
    assert_eq!(original.precipitation, replay.precipitation);
    assert_eq!(original.precipitation_valid, replay.precipitation_valid);
    assert_eq!(original.flow, replay.flow);
    assert_eq!(original.flow_valid, replay.flow_valid);
    assert_eq!(original.raw_level_m, replay.raw_level_m);
    assert_eq!(original.raw_level_valid, replay.raw_level_valid);
}

#[test]
fn river_sites_capture_initial_and_closing_instants_and_replay_without_sources() {
    use mgb_ops::store::{
        ForcingDocument, ForcingSelections, PreparedAdditionalForcing, RiverQuantity, RiverRole,
        RiverSampling, RiverSite, RiverSource,
    };
    fs::create_dir_all("runs").unwrap();
    let temp = tempfile::tempdir_in("runs").unwrap();
    let root = temp.path().canonicalize().unwrap();
    fixture(&root);
    let mut db = ObservationStore::open_writable(&root.join("observations")).unwrap();
    db.write_batch(&ObservationBatch {
        series: vec![ObservationSeries {
            series_id: "q".into(),
            station_id: "s".into(),
            variable: "flow".into(),
            state: "raw".into(),
            unit: "m3/s".into(),
            interval_seconds: None,
            created_at: time("2026-01-01T00:00:00"),
        }],
        samples: [(0, Some(0.0)), (1, None), (2, Some(5.0)), (3, Some(9.0))]
            .into_iter()
            .map(|(h, v)| ObservationSample {
                series_id: "q".into(),
                observed_at: time("2026-01-01T00:00:00") + chrono::Duration::hours(h),
                value: v.map(ObservationValue::FlowM3s),
            })
            .collect(),
        ..ObservationBatch::default()
    })
    .unwrap();
    drop(db);
    let mut document: mgb_ops::PreparationDocument =
        mgb_ops::store::read_draft(&root.join("request.toml")).unwrap();
    document.forcing = Some(ForcingDocument {
        mappings: ForcingSelections {
            sites: vec![RiverSite {
                id: "gauge".into(),
                mini_id: 1,
                role: RiverRole::Local,
                quantity: RiverQuantity::Flow,
                sampling: RiverSampling::Interpolated,
                response_seconds: 3600.0,
                kp: 0.0,
                source: RiverSource::Observed {
                    series_id: "q".into(),
                    stage_offset_m: None,
                },
                fallback: None,
            }],
            wind: vec![],
        },
        ..Default::default()
    });
    mgb_ops::store::write_draft(&root.join("request.toml"), &document).unwrap();
    mgb_ops::prepare(mgb_ops::PreparationRequest {
        workspace: root.clone(),
        invocation_dir: root.clone(),
        request_file: "request.toml".into(),
        output: "prepared".into(),
    })
    .unwrap();
    let selected: PreparedAdditionalForcing =
        mgb_ops::store::read_draft(&root.join("prepared/forcing/additional.toml")).unwrap();
    assert_eq!(
        selected.sites[0]
            .samples
            .iter()
            .map(|s| s.value)
            .collect::<Vec<_>>(),
        [Some(0.0), None, Some(5.0), Some(9.0)]
    );
    execute_replacing_inputs(mgb_ops::ExecutionRequest {
        workspace: root.clone(),
        invocation_dir: root.clone(),
        prepared: "prepared".into(),
    })
    .unwrap();
    let bundle = root.join("bundle");
    let retained = mgb_ops::store::current_input_root(&root).unwrap().unwrap();
    mgb_ops::store::save_input_set(&retained, &bundle).unwrap();
    fs::remove_dir_all(root.join("Input")).unwrap();
    fs::remove_file(root.join("observations")).unwrap();
    fs::remove_dir_all(root.join("prepared")).unwrap();
    fs::remove_dir_all(root.join("assets")).unwrap();
    fs::remove_dir_all(root.join("cache")).unwrap();
    let receiver = root.join("receiver");
    fs::create_dir(&receiver).unwrap();
    let replay = mgb_ops::app::execute_input_set(
        &receiver,
        &bundle,
        &root.join("engine"),
        &Default::default(),
    )
    .unwrap();
    assert!(
        fs::read_to_string(replay.run_root.join("zero/boundaries.txt"))
            .unwrap()
            .contains("gauge 1 prescription discharge interpolated ops_site_1 3600 0")
    );
    let store = ObservationStore::open_read_only(&receiver.join("assets/registry.sqlite")).unwrap();
    let axis = mgb_ops::IntervalAxis {
        time_zone: "UTC".into(),
        bounds: (0..3)
            .map(|h| mgb_ops::TimeInterval {
                start: time("2026-01-01T00:00:00") + chrono::Duration::hours(h),
                end: time("2026-01-01T00:00:00") + chrono::Duration::hours(h + 1),
            })
            .collect(),
    };
    let (values, _) = store
        .read_selection(
            &mgb_ops::store::ObservationSelection {
                provider_codes: vec![],
                station_ids: vec!["s".into()],
            },
            &axis,
            &[],
        )
        .unwrap();
    let flows: Vec<_> = values
        .samples
        .iter()
        .filter(|s| s.series_id == "q")
        .collect();
    assert_eq!(
        flows.first().unwrap().observed_at,
        time("2026-01-01T00:00:00")
    );
    assert_eq!(
        flows.last().unwrap().observed_at,
        time("2026-01-01T03:00:00")
    );
}

#[test]
fn independent_sources_keep_their_selected_edits_and_inherited_sources_use_workspace_edits() {
    use mgb_ops::store::{
        ObservationReplacement, ReplacementKind, ScenarioDocument, ScenarioInputs,
    };
    fs::create_dir_all("runs").unwrap();
    let temp = tempfile::tempdir_in("runs").unwrap();
    let root = temp.path().canonicalize().unwrap();
    let mut batch = fixture(&root);
    let instruction = |id: &str, value| ObservationReplacement {
        replacement_id: id.into(),
        station_id: "s".into(),
        variable: "rain".into(),
        kind: ReplacementKind::Period,
        start_at: time("2026-01-01T01:00:00"),
        end_at: None,
        value: Some(value),
        reason: id.into(),
    };
    batch.replacements = vec![instruction("other-source", 2.)];
    let other = root.join("other-observations");
    ObservationStore::create(&other, "UTC")
        .unwrap()
        .write_batch(&batch)
        .unwrap();
    let mut document: mgb_ops::PreparationDocument =
        toml::from_str(&fs::read_to_string(root.join("request.toml")).unwrap()).unwrap();
    document.forecast_first_end = None;
    document.forecast_last_end = None;
    let mut observed = document.observed.clone();
    observed.path = other;
    observed.replacement_ids = vec!["other-source".into()];
    document.scenarios = [
        (
            "inherited",
            ScenarioInputs {
                qc: Some(document.qc.clone()),
                ..Default::default()
            },
        ),
        (
            "selected",
            ScenarioInputs {
                observed: Some(observed.clone()),
                ..Default::default()
            },
        ),
        (
            "empty",
            ScenarioInputs {
                observed: Some(observed.clone()),
                replacements: Some(vec![]),
                ..Default::default()
            },
        ),
        (
            "inline",
            ScenarioInputs {
                observed: Some(observed),
                replacements: Some(vec![instruction("inline", 3.)]),
                ..Default::default()
            },
        ),
    ]
    .into_iter()
    .map(|(id, inputs)| ScenarioDocument {
        id: id.into(),
        asset_id: None,
        base: None,
        edits: vec![],
        inputs: Some(inputs),
    })
    .collect();
    document.scenarios.insert(
        0,
        ScenarioDocument {
            id: "plain".into(),
            asset_id: None,
            base: None,
            edits: vec![],
            inputs: None,
        },
    );
    let report = mgb_ops::app::prepare_typed(mgb_ops::TypedPreparationRequest {
        workspace: root.clone(),
        invocation_dir: root.clone(),
        output: root.join("prepared"),
        document,
        replacements: Some(vec![instruction("workspace", 0.25)]),
    })
    .unwrap();
    for (id, value) in [
        ("plain", 0.25),
        ("inherited", 0.25),
        ("selected", 2.),
        ("empty", 1.),
        ("inline", 3.),
    ] {
        let forcing = mgb_ops::store::read_basin_forcing(
            &report
                .prepared
                .join("scenario-inputs")
                .join(id)
                .join("forcing")
                .join(format!("{id}.nc")),
        )
        .unwrap();
        assert_eq!(forcing.values.len(), 2);
        assert!(
            forcing
                .values
                .iter()
                .all(|actual| (actual - value).abs() < 1e-12),
            "scenario {id}: {:?}",
            forcing.values
        );
    }
}
