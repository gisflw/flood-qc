use mgb_ops::store::{
    ObservationBatch, ObservationSample, ObservationSeries, ObservationStore, ObservationValue,
    Station,
};

#[test]
fn failed_export_never_exposes_a_partial_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source/registry.sqlite");
    let mut store = ObservationStore::create(&path, "UTC").unwrap();
    let at = "2026-01-01T01:00:00".parse().unwrap();
    store
        .write_batch(&ObservationBatch {
            stations: vec![Station {
                station_id: "s".into(),
                provider_code: "ana".into(),
                station_code: "1".into(),
                name: "Station".into(),
                latitude: None,
                longitude: None,
            }],
            series: ["r1", "r2"]
                .into_iter()
                .map(|id| ObservationSeries {
                    series_id: id.into(),
                    station_id: "s".into(),
                    variable: "rain".into(),
                    state: "raw".into(),
                    unit: "mm".into(),
                    interval_seconds: Some(3600),
                    created_at: at,
                })
                .collect(),
            samples: ["r1", "r2"]
                .into_iter()
                .map(|id| ObservationSample {
                    series_id: id.into(),
                    observed_at: at,
                    value: Some(ObservationValue::RainMm(1.0)),
                })
                .collect(),
            ..Default::default()
        })
        .unwrap();
    let revision = store.revision().unwrap();
    let missing = std::fs::read_dir(dir.path().join("source/objects/observed"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.file_name().unwrap().to_string_lossy().starts_with("r2-"))
        .unwrap();
    std::fs::remove_file(missing).unwrap();
    let snapshot = dir.path().join("snapshot/registry.sqlite");
    let pinned = ObservationStore::open_revision(&path, revision).unwrap();
    assert!(pinned.export_revision(&snapshot).is_err());
    assert!(!snapshot.exists());
    assert!(!snapshot.parent().unwrap().join("objects").exists());
}

#[test]
fn rejected_catalog_publication_removes_installed_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("registry.sqlite");
    let mut store = ObservationStore::create(&path, "UTC").unwrap();
    let at = "2026-01-01T01:00:00".parse().unwrap();
    store
        .write_batch(&ObservationBatch {
            stations: vec![Station {
                station_id: "s".into(),
                provider_code: "ana".into(),
                station_code: "1".into(),
                name: "Station".into(),
                latitude: None,
                longitude: None,
            }],
            series: vec![ObservationSeries {
                series_id: "rain".into(),
                station_id: "s".into(),
                variable: "rain".into(),
                state: "raw".into(),
                unit: "mm".into(),
                interval_seconds: Some(3600),
                created_at: at,
            }],
            ..Default::default()
        })
        .unwrap();
    let before = store.revision().unwrap();
    pollster::block_on(async {
        let db = turso::Builder::new_local(path.to_str().unwrap())
            .build()
            .await
            .unwrap();
        db.connect().unwrap().execute_batch("CREATE TRIGGER reject_dataset BEFORE INSERT ON observation_dataset BEGIN SELECT RAISE(ABORT, 'injected publication failure'); END;").await.unwrap();
    });
    assert!(
        store
            .write_batch(&ObservationBatch {
                samples: vec![ObservationSample {
                    series_id: "rain".into(),
                    observed_at: at,
                    value: Some(ObservationValue::RainMm(1.0))
                }],
                ..Default::default()
            })
            .is_err()
    );
    assert_eq!(store.revision().unwrap(), before);
    assert_eq!(
        std::fs::read_dir(dir.path().join("objects/observed"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn station_files_bound_encoding_and_keep_archival_data_after_metadata_updates() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("registry.sqlite");
    let mut store = ObservationStore::create(&path, "UTC").unwrap();
    let start: chrono::NaiveDateTime = "2026-01-01T00:00:00".parse().unwrap();
    let count = 65_537;
    store
        .write_batch(&ObservationBatch {
            stations: vec![Station {
                station_id: "s".into(),
                provider_code: "ana".into(),
                station_code: "1".into(),
                name: "Station".into(),
                latitude: None,
                longitude: None,
            }],
            series: vec![ObservationSeries {
                series_id: "rain".into(),
                station_id: "s".into(),
                variable: "rain".into(),
                state: "raw".into(),
                unit: "mm".into(),
                interval_seconds: Some(3600),
                created_at: start,
            }],
            samples: (0..count)
                .map(|i| ObservationSample {
                    series_id: "rain".into(),
                    observed_at: start + chrono::Duration::hours(i + 1),
                    value: (i != 1).then_some(ObservationValue::RainMm(i as f64)),
                })
                .collect(),
            ..Default::default()
        })
        .unwrap();
    let files: Vec<_> = std::fs::read_dir(dir.path().join("objects/observed"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(files.len(), 2);
    let mut sizes: Vec<_> = files
        .iter()
        .map(|file| {
            let ds = terrio::multidim::open(file.to_str().unwrap()).unwrap();
            ds.root
                .dimensions
                .iter()
                .find(|d| d.name == "sample")
                .unwrap()
                .size
        })
        .collect();
    sizes.sort();
    assert_eq!(sizes, [1, 65_536]);
    let before: Vec<_> = files
        .iter()
        .map(|f| mgb_ops::store::digest_file(f).unwrap())
        .collect();
    let mut station = store.station_locations().unwrap()[0].station.clone();
    station.name = "Renamed".into();
    store.update_station_inventory(&[station]).unwrap();
    for (file, identity) in files.iter().zip(before) {
        assert_eq!(mgb_ops::store::digest_file(file).unwrap(), identity);
    }
    assert_eq!(
        std::fs::read_dir(dir.path().join("objects/observed"))
            .unwrap()
            .count(),
        2
    );
}

#[test]
fn sqlite_has_typed_constraints_and_metadata_updates_only_append_changed_entities() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("registry.sqlite");
    let mut store = ObservationStore::create(&path, "UTC").unwrap();
    let mut station = Station {
        station_id: "s".into(),
        provider_code: "ana".into(),
        station_code: "1".into(),
        name: "Station".into(),
        latitude: Some(-0.0),
        longitude: Some(0.0),
    };
    store
        .write_batch(&ObservationBatch {
            stations: vec![station.clone()],
            series: vec![ObservationSeries {
                series_id: "rain".into(),
                station_id: "s".into(),
                variable: "rain".into(),
                state: "raw".into(),
                unit: "mm".into(),
                interval_seconds: Some(3600),
                created_at: "2026-01-01T00:00:00".parse().unwrap(),
            }],
            samples: vec![
                ObservationSample {
                    series_id: "rain".into(),
                    observed_at: "2026-01-01T01:00:00".parse().unwrap(),
                    value: Some(ObservationValue::RainMm(0.0)),
                },
                ObservationSample {
                    series_id: "rain".into(),
                    observed_at: "2026-01-01T02:00:00".parse().unwrap(),
                    value: None,
                },
            ],
            ..Default::default()
        })
        .unwrap();
    let old = store.revision().unwrap();
    station.name = "Renamed".into();
    store.update_station_inventory(&[station]).unwrap();
    assert_eq!(
        ObservationStore::open_revision(&path, old)
            .unwrap()
            .station_locations()
            .unwrap()[0]
            .station
            .name,
        "Station"
    );
    pollster::block_on(async {
        let db = turso::Builder::new_local(path.to_str().unwrap())
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        conn.execute("PRAGMA foreign_keys=ON", ()).await.unwrap();
        let mut rows = conn
            .query("SELECT name,sql FROM sqlite_master WHERE type='table'", ())
            .await
            .unwrap();
        let mut names = Vec::new();
        while let Some(row) = rows.next().await.unwrap() {
            let turso::Value::Text(name) = row.get_value(0).unwrap() else {
                panic!("table name")
            };
            let turso::Value::Text(sql) = row.get_value(1).unwrap() else {
                panic!("table SQL")
            };
            assert!(!sql.to_ascii_lowercase().contains("payload"));
            assert!(!sql.to_ascii_lowercase().contains("json"));
            for removed in [
                "row_sha256",
                "metadata_sha256",
                "samples_sha256",
                "row_key",
                "negative_zero",
                "value_present",
            ] {
                assert!(!sql.contains(removed), "unexpected {removed} in {name}");
            }
            names.push(name);
        }
        for expected in [
            "station",
            "observation_series",
            "observation_dataset",
            "observation_replacement",
            "station_offset",
            "level_reference",
            "station_observed_variable",
            "station_metadata",
            "registry",
            "observation_revision",
            "precipitation_flag",
            "acquisition_coverage",
            "partial_coverage",
            "acquisition_source",
        ] {
            assert!(names.iter().any(|s| s == expected), "missing {expected}");
        }
        for (table, count) in [
            ("station", 1),
            ("station_metadata", 2),
            ("observation_series", 1),
        ] {
            let mut rows = conn
                .query(&format!("SELECT COUNT(*) FROM {table}"), ())
                .await
                .unwrap();
            assert_eq!(
                rows.next().await.unwrap().unwrap().get_value(0).unwrap(),
                turso::Value::Integer(count)
            );
        }
        assert!(!names.iter().any(|name| name == "observation_sample"));
        let mut objects = conn
            .query(
                "SELECT object_id,sha256,byte_length FROM observation_dataset",
                (),
            )
            .await
            .unwrap();
        let row = objects.next().await.unwrap().unwrap();
        let turso::Value::Text(object) = row.get_value(0).unwrap() else {
            panic!("object identity");
        };
        let object_path = dir
            .path()
            .join("objects/observed")
            .join(format!("{object}.nc"));
        let dataset = terrio::multidim::open(object_path.to_str().unwrap()).unwrap();
        assert_eq!(
            dataset.array("value").unwrap().info.data_type,
            terrio::DataType::F64
        );
        assert_eq!(
            dataset.array("valid").unwrap().read().unwrap().bytes,
            [1, 0]
        );
        let values = dataset.array("value").unwrap().read().unwrap().bytes;
        assert_eq!(f64::from_le_bytes(values[..8].try_into().unwrap()), 0.0);
        assert!(objects.next().await.unwrap().is_none());
        assert!(
            conn.execute("UPDATE station_metadata SET latitude=1000", ())
                .await
                .is_err()
        );
        assert!(
            conn.execute("UPDATE observation_series SET unit='cm'", ())
                .await
                .is_err()
        );
        assert!(
            conn.execute(
                "INSERT INTO observation_series VALUES ('unknown','missing',2,'rain','raw','mm',3600,'2026-01-01T00:00:00')",
                ()
            )
            .await
            .is_err()
        );
    });
    assert_eq!(
        store.station_locations().unwrap()[0]
            .station
            .latitude
            .unwrap(),
        0.0
    );
}

#[test]
fn application_sources_cannot_reintroduce_storage_envelopes_or_conversion() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for name in [
        "src/app/legacy_conversion.rs",
        "tools/export_legacy_registry.py",
        "tests/support/legacy_saved_fixture.py",
    ] {
        assert!(!root.join(name).exists());
    }
    for name in [
        "src/store/observations.rs",
        "src/store/observations/relational.rs",
    ] {
        let text = std::fs::read_to_string(root.join(name)).unwrap();
        assert!(
            !text.contains("serde_json"),
            "serialized database fields in {name}"
        );
    }
    let draft = std::fs::read_to_string(root.join("src/store/draft.rs")).unwrap();
    assert!(!draft.contains("__mgb_value"));
    assert!(!draft.contains("serde_json::to_value"));
    for name in [
        "src/store/netcdf.rs",
        "src/store/inundation.rs",
        "src/store/inundation/write.rs",
    ] {
        assert!(
            !std::fs::read_to_string(root.join(name))
                .unwrap()
                .contains("schema_version")
        );
    }
}
