use mgb_ops::store::{ObservationBatch, ObservationSeries, ObservationStore, Station};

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
            names.push(name);
        }
        for expected in [
            "station",
            "observation_series",
            "observation_sample",
            "observation_replacement",
            "station_offset",
            "level_reference",
            "inventory_variable",
            "precipitation_flag",
            "acquisition_coverage",
            "partial_coverage",
            "acquisition_source",
            "acquisition_source_variable",
            "variable_set_member",
        ] {
            assert!(names.iter().any(|s| s == expected), "missing {expected}");
        }
        for (table, count) in [("station", 2), ("observation_series", 1)] {
            let mut rows = conn
                .query(&format!("SELECT COUNT(*) FROM {table}"), ())
                .await
                .unwrap();
            assert_eq!(
                rows.next().await.unwrap().unwrap().get_value(0).unwrap(),
                turso::Value::Integer(count)
            );
        }
        assert!(
            conn.execute("UPDATE station SET latitude_negative_zero=2", ())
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
                "INSERT INTO series_identity VALUES ('unknown','missing','rain')",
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
            .unwrap()
            .to_bits(),
        (-0.0_f64).to_bits()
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
