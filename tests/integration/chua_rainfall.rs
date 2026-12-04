use chrono::{Duration, NaiveDateTime};
use chua::{
    acquisition::{Batch, DateRange},
    store::{Collection, TimeBasis, Timezone},
};
use mgb_ops::{
    app::{OperationControl, OperationalRun},
    store::{IntervalAxis, TimeInterval},
};
use std::{fs, path::Path, process::Command};

fn source() -> Batch {
    let batches = chua::acquisition::providers::inmet::automatic::parse_csv(
        &include_bytes!("../fixtures/chua/inmet-2025-a001.csv")[..],
        "station.csv",
        None,
        DateRange::new("2025-01-01".parse().unwrap(), "2025-01-01".parse().unwrap()).unwrap(),
    )
    .unwrap();
    batches
        .into_iter()
        .find(|b| b.dataset.variable == "rain")
        .unwrap()
}
fn timeline() -> IntervalAxis {
    let first: NaiveDateTime = "2025-01-01T00:00:00".parse().unwrap();
    IntervalAxis {
        time_zone: "UTC".into(),
        bounds: (0..2)
            .map(|i| TimeInterval {
                start: first + Duration::hours(i - 1),
                end: first + Duration::hours(i),
            })
            .collect(),
    }
}
fn replacement(root: &Path) -> OperationControl {
    OperationControl::default().with_replacement(mgb_ops::store::CacheReplacement {
        expected_active: mgb_ops::store::active_experiment_id(root).unwrap(),
        decision: mgb_ops::store::RetentionDecision::Retain,
    })
}
#[test]
fn native_station_shapes_align_offset_and_local_labels_and_keep_missing_zero() {
    fs::create_dir_all("runs").unwrap();
    let temp = tempfile::tempdir_in("runs").unwrap();
    let mut batch = source();
    assert_eq!(batch.dataset.attributes["interval"], "hourly");
    assert_eq!(batch.dataset.attributes["cadence_seconds"], "3600");
    assert!(!batch.dataset.attributes.contains_key("timestamp_position"));
    batch.block.values = vec![Some(0.), None];
    for (name, basis, times) in [
        (
            "offset",
            TimeBasis::OffsetTimestamps,
            vec!["2025-01-01T00:00:00Z", "2025-01-01T01:00:00Z"],
        ),
        (
            "local-offset",
            TimeBasis::LocalDateTime {
                timezone: Timezone::FixedOffset(-10800),
            },
            vec!["2024-12-31T21:00:00", "2024-12-31T22:00:00"],
        ),
        (
            "local-iana",
            TimeBasis::LocalDateTime {
                timezone: Timezone::Iana("America/Sao_Paulo".parse().unwrap()),
            },
            vec!["2024-12-31T21:00:00", "2024-12-31T22:00:00"],
        ),
    ] {
        let root = temp.path().join(name);
        batch.dataset.time_basis = basis;
        batch.block.times = times.into_iter().map(str::to_owned).collect();
        let mut collection = Collection::create(&root).unwrap();
        collection.append(&batch.dataset, &batch.block).unwrap();
        let outside = if matches!(batch.dataset.time_basis, TimeBasis::OffsetTimestamps) {
            "2025-01-01T02:00:00Z"
        } else {
            "2024-12-31T23:00:00"
        };
        collection
            .append(
                &batch.dataset,
                &chua::store::Block {
                    times: vec![outside.into()],
                    axes: vec![],
                    values: vec![Some(-999.)],
                },
            )
            .unwrap();
        let inputs = mgb_ops::store::read_chua_station_rainfall(
            &root,
            &[batch.dataset.id.clone()],
            &timeline(),
        )
        .unwrap();
        assert_eq!(inputs.samples.len(), 2);
        assert_eq!(
            inputs.samples[0].value,
            Some(mgb_ops::ObservationValue::RainMm(0.))
        );
        assert_eq!(inputs.samples[1].value, None);
        assert_eq!(inputs.samples[1].observed_at, timeline().bounds[1].end);
        let mut wrong = batch.dataset.clone();
        wrong.id = "start-labeled".into();
        wrong
            .attributes
            .insert("timestamp_position".into(), "interval_start".into());
        collection.append(&wrong, &batch.block).unwrap();
        assert!(
            mgb_ops::store::read_chua_station_rainfall(&root, &[wrong.id], &timeline())
                .unwrap_err()
                .to_string()
                .contains("interval-end")
        );
        let mut explicit = batch.dataset.clone();
        explicit.id = "explicit-end".into();
        explicit
            .attributes
            .insert("timestamp_position".into(), "interval_end".into());
        explicit
            .attributes
            .insert("interval_seconds".into(), "3600".into());
        collection.append(&explicit, &batch.block).unwrap();
        assert!(
            mgb_ops::store::read_chua_station_rainfall(&root, &[explicit.id], &timeline()).is_ok()
        );
    }
}
#[test]
fn normal_cli_prepare_run_and_recipe_replay_use_current_collection_without_rain_registration() {
    fs::create_dir_all("runs").unwrap();
    let temp = tempfile::tempdir_in("runs").unwrap();
    let root = temp.path().canonicalize().unwrap();
    super::operation::river_inputs::install(&root.join("Input"));
    super::operation::install_engine(&root);
    let mut batch = source();
    batch.block.values = vec![Some(0.), Some(60.)];
    let collection_root = root.join("rainfall");
    let mut collection = Collection::create(&collection_root).unwrap();
    collection.append(&batch.dataset, &batch.block).unwrap();
    fs::write(
        root.join("config.toml"),
        format!(
            r#"
[run]
time_zone = "UTC"
reference_time = "2025-01-01T01:00:00"
lookback_days = 0
forecast_days = 0
historical_rainfall = {{ kind = "chua_stations", collection = "rainfall", datasets = ["{}"] }}
[spatial]
mini_layers = "unused.gpkg"
bounds = [-49.0,-17.0,-47.0,-15.0]
resolution_degrees = 1.0
[model]
executable = "engine"
input_dir = "Input"
omp_threads = 1
[precipitation_interpolation]
nearest_stations = 1
"#,
            batch.dataset.id
        ),
    )
    .unwrap();
    let edit_csv = root.join("edits.csv");
    fs::write(&edit_csv, "station_id,variable,kind,start_at,end_at,value,reason\ninmet:A001,rain,point,2025-01-01T01:00:00,,1,first\ninmet:A001,rain,point,2025-01-01T01:00:00,,2,last\n").unwrap();
    assert_eq!(
        mgb_ops::app::import_workspace_edits(&root, &edit_csv).unwrap(),
        2
    );
    assert!(!root.join("assets/registry.sqlite").exists());
    let prepared = Command::new(env!("CARGO_BIN_EXE_mgb-ops"))
        .current_dir(&root)
        .args([
            "operation",
            "prepare",
            "--workspace",
            ".",
            "--output",
            "prepared",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        prepared.status.success(),
        "{} {}",
        String::from_utf8_lossy(&prepared.stdout),
        String::from_utf8_lossy(&prepared.stderr)
    );
    let effective: toml::Value = toml::from_str(
        &fs::read_to_string(root.join("prepared/checkpoints/effective.toml")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        effective["samples"][1]["effective_value"].as_float(),
        Some(2.)
    );
    let qc = fs::read_to_string(root.join("prepared/checkpoints/qc.toml")).unwrap();
    assert!(qc.contains("threshold"));
    let report = Command::new(env!("CARGO_BIN_EXE_mgb-ops"))
        .current_dir(&root)
        .args(["operation", "run-all", "--workspace", ".", "--json"])
        .output()
        .unwrap();
    assert!(
        report.status.success(),
        "{} {}",
        String::from_utf8_lossy(&report.stdout),
        String::from_utf8_lossy(&report.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&report.stdout).unwrap();
    let run_id = report["execution"]["run_id"].as_str().unwrap();
    let record = root.join("runs").join(format!("{run_id}.toml"));
    let run = mgb_ops::store::read_input_set(&record).unwrap();
    assert!(run.recipe.observation_registry_id.is_none());
    assert!(run.recipe.document.observed.revision.is_none());
    assert!(run.observation_snapshot.is_none());
    assert!(
        run.files
            .iter()
            .all(|f| !f.path.to_string_lossy().contains("observations")
                && !f.path.to_string_lossy().contains("rainfall"))
    );
    let read = || {
        mgb_ops::store::read_result_series(&root.join("cache/zero/simulation.nc"))
            .unwrap()
            .precipitation
    };
    assert_eq!(read(), [0., 2.]);
    assert_eq!(
        collection
            .read(&batch.dataset.id, &chua::store::Selection::default())
            .unwrap()
            .values,
        [Some(0.), Some(60.)]
    );
    let exported = mgb_ops::app::export_run(
        Path::new(report["execution"]["run_root"].as_str().unwrap()),
        None,
        &root.join("bundle"),
    );
    assert!(exported.unwrap_err().contains("portable export"));
    assert!(!root.join("bundle").exists());
    let edits = mgb_ops::app::workspace_observation_edits(&root).unwrap();
    mgb_ops::app::save_workspace_observation_edits(&root, vec![]).unwrap();
    let unfilled =
        OperationalRun::open_workspace(root.clone(), "2025-01-01T01:00:00Z".parse().unwrap())
            .unwrap()
            .run_all_report(&replacement(&root));
    assert!(unfilled.error.is_some());
    assert_eq!(read(), [0., 2.]);
    mgb_ops::app::save_workspace_observation_edits(&root, edits).unwrap();
    let observations =
        mgb_ops::ObservationStore::open_read_only(&root.join("assets/registry.sqlite")).unwrap();
    assert!(observations.station_locations().unwrap().is_empty());
    assert!(observations.series_choices().unwrap().is_empty());
    assert!(!root.join("assets/objects/observed").exists());
    assert!(
        mgb_ops::app::save_registered_inputs(&root, run_id, &root.join("portable"))
            .unwrap_err()
            .contains("portable export")
    );
    assert!(!root.join("portable").exists());
    // Revised values replace current collection values. Replay retains the same
    // selectors and ordered edits, and reprocesses the replacement source data.
    batch.block.values = vec![Some(4.), None];
    collection.append(&batch.dataset, &batch.block).unwrap();
    let replay =
        mgb_ops::app::execute_input_set(&root, &record, &root.join("engine"), &replacement(&root))
            .unwrap();
    assert!(matches!(replay.status, mgb_ops::BatchStatus::Completed));
    assert_eq!(read(), [4., 2.]);
    assert!(
        mgb_ops::store::read_input_set(&record)
            .unwrap()
            .recipe
            .document
            .observed
            .revision
            .is_none()
    );
    fs::rename(&collection_root, root.join("rainfall-unavailable")).unwrap();
    let failed =
        mgb_ops::app::execute_input_set(&root, &record, &root.join("engine"), &replacement(&root))
            .unwrap_err();
    assert!(failed.to_string().contains("rainfall"));
    assert_eq!(read(), [4., 2.]);
    fs::rename(root.join("rainfall-unavailable"), &collection_root).unwrap();
    let mut defaults = mgb_ops::read_workspace_config(&root.join("config.toml")).unwrap();
    defaults.run.as_mut().unwrap().historical_rainfall =
        mgb_ops::store::HistoricalRainfall::Stations;
    mgb_ops::write_workspace_config(&root.join("config.toml"), &defaults).unwrap();
    assert_eq!(
        mgb_ops::app::workspace_observation_edits(&root)
            .unwrap()
            .len(),
        2
    );
    let mut operation =
        OperationalRun::open_workspace(root.clone(), "2025-01-01T01:00:00Z".parse().unwrap())
            .unwrap();
    assert!(operation.available_forecasts().unwrap().is_empty());
    operation.set_parameters(mgb_ops::app::RunParameters {
        historical_rainfall: Some(mgb_ops::store::HistoricalRainfall::ChuaStations {
            collection: collection_root,
            datasets: vec![batch.dataset.id],
        }),
        scenarios: Some(vec![
            mgb_ops::app::RunScenario::parse("zero").unwrap(),
            mgb_ops::app::RunScenario {
                id: "other".into(),
                base: mgb_ops::app::ScenarioBase::Zero,
                edits: vec![],
                inputs: Some(mgb_ops::store::ScenarioInputs {
                    qc: Some(mgb_ops::PrecipitationQcPolicy::default()),
                    ..Default::default()
                }),
            },
        ]),
        ..Default::default()
    });
    let result = operation.run_all_report(&replacement(&root));
    assert!(result.error.is_none(), "{:?}", result.error);
    assert_eq!(read(), [4., 2.]);
    assert_eq!(
        mgb_ops::store::read_result_series(&root.join("cache/other/simulation.nc"))
            .unwrap()
            .precipitation,
        [4., 2.]
    );
}
