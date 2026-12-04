use mgb_ops::{NormalizeForecastRequest, normalize_forecast};

fn document() -> String {
    r#"provider = "ecmwf"
model = "ifs"
product = "fc"
cycle_utc = "2026-07-20T00:00:00Z"
operation_timezone = "America/Sao_Paulo"
source = "missing.grib2"
crop_bbox = [-60.0,-35.0,-50.0,-25.0]
catalog = "assets/registry.sqlite"
artifact_root = "assets/objects/forecast"
"#
    .into()
}
#[test]
fn invalid_requests_do_not_create_catalog_or_artifacts() {
    let dir = tempfile::tempdir().unwrap();
    let request_file = dir.path().join("normalize.toml");
    for contents in [
        document() + "unexpected = 'secret-value'\n",
        document().replace("2026-07-20T00:00:00Z", "2026-07-20T00:00:00-03:00"),
        document().replace("2026-07-20T00:00:00Z", "2026-07-20T00:00:00.001Z"),
        document().replace("America/Sao_Paulo", "Invalid/Zone"),
        document().replace("source = \"missing.grib2\"", "source = \" \""),
        document().replace("product = \"fc\"", "product = \"unsupported\""),
    ] {
        std::fs::write(&request_file, contents).unwrap();
        let error = normalize_forecast(NormalizeForecastRequest {
            invocation_dir: dir.path().to_path_buf(),
            workspace: ".".into(),
            request_file: "normalize.toml".into(),
        })
        .unwrap_err();
        assert!(!error.to_string().contains("secret-value"));
        assert!(!dir.path().join("assets").exists());
    }
}

#[test]
fn library_and_cli_normalize_the_same_canonical_values() {
    use std::process::Command;
    let dir = tempfile::tempdir().unwrap();
    let fixture =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/forecast/noaa.grib2");
    let request_text = document()
        .replace("provider = \"ecmwf\"", "provider = \"noaa\"")
        .replace("model = \"ifs\"", "model = \"gfs\"")
        .replace("missing.grib2", "sources/noaa.grib2")
        .replace("[-60.0,-35.0,-50.0,-25.0]", "[-180.0,-90.0,180.0,90.0]");
    std::fs::create_dir(dir.path().join("requests")).unwrap();
    std::fs::write(dir.path().join("requests/normalize.toml"), &request_text).unwrap();
    for name in ["library", "cli"] {
        let sources = dir.path().join(name).join("sources");
        std::fs::create_dir_all(&sources).unwrap();
        std::fs::copy(&fixture, sources.join("noaa.grib2")).unwrap();
    }
    let report = normalize_forecast(NormalizeForecastRequest {
        invocation_dir: dir.path().to_path_buf(),
        workspace: "library".into(),
        request_file: "requests/normalize.toml".into(),
    })
    .unwrap();
    std::fs::write(dir.path().join("cli/config.toml"),
        "[run]\ntime_zone='America/Sao_Paulo'\n[spatial]\nbounds=[-180.0,-90.0,180.0,90.0]\n[acquisition]\nbuffer_fraction=0.0\n",
    ).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_mgb-ops"))
        .current_dir(dir.path())
        .args([
            "forecast",
            "normalize",
            "--workspace",
            "cli",
            "--source",
            "cli/sources/noaa.grib2",
            "--provider",
            "noaa",
            "--model",
            "gfs",
            "--product",
            "fc",
            "--cycle",
            "2026-07-20T00:00:00Z",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let cli: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(cli["asset_id"].as_str().is_some_and(|id| !id.is_empty()));
    assert!(cli["source_id"].as_str().is_some_and(|id| !id.is_empty()));
    let a = mgb_ops::store::read_grid_series(&report.native_artifact).unwrap();
    let b = mgb_ops::store::read_grid_series(std::path::Path::new(
        cli["native_artifact"].as_str().unwrap(),
    ))
    .unwrap();
    assert_eq!(a.timeline, b.timeline);
    assert_eq!(a.grid, b.grid);
    assert_eq!(a.values, b.values);
    assert_eq!(a.valid, b.valid);
    assert_eq!(a.provenance.processing, b.provenance.processing);
    assert_eq!(
        report.native_shape,
        [
            a.timeline.bounds.len(),
            a.grid.latitudes.len(),
            a.grid.longitudes.len()
        ]
    );
    assert_eq!(
        cli["native_shape"],
        serde_json::json!([
            b.timeline.bounds.len(),
            b.grid.latitudes.len(),
            b.grid.longitudes.len()
        ])
    );
    assert_eq!(
        a.provenance.source_ids.as_slice(),
        std::slice::from_ref(&report.source_id)
    );
    assert_eq!(
        b.provenance.source_ids,
        [cli["source_id"].as_str().unwrap()]
    );
    let library_catalog = mgb_ops::store::ForecastCatalog::open_read_only(
        &dir.path().join("library"),
        std::path::Path::new("assets/registry.sqlite"),
    )
    .unwrap();
    let cli_catalog = mgb_ops::store::ForecastCatalog::open_read_only(
        &dir.path().join("cli"),
        std::path::Path::new("assets/registry.sqlite"),
    )
    .unwrap();
    assert_eq!(
        library_catalog.source_files(&report.asset_id).unwrap(),
        cli_catalog
            .source_files(cli["asset_id"].as_str().unwrap())
            .unwrap()
    );
    let retry = normalize_forecast(NormalizeForecastRequest {
        invocation_dir: dir.path().to_path_buf(),
        workspace: "library".into(),
        request_file: "requests/normalize.toml".into(),
    })
    .unwrap();
    assert_eq!(retry.asset_id, report.asset_id);
    assert_eq!(retry.source_id, report.source_id);
    assert_eq!(retry.native_artifact, report.native_artifact);
    let source_path = dir.path().join("library/sources/noaa.grib2");
    std::fs::write(&source_path, b"changed external source").unwrap();
    assert_eq!(
        mgb_ops::store::read_grid_series(&report.native_artifact).unwrap(),
        a
    );
    assert!(dir.path().join("library/assets/objects/forecast").is_dir());
}
