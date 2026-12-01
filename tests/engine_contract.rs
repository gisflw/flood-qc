//! Explicit qualification of the preserved regional binary. Startup metadata
//! and configured ICALIB are tested independently of application orchestration.
use chrono::{Datelike, Timelike};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const MINIS: usize = 8649;
const ENGINE_SHA256: &str = "263381e450484e5bc345e269f21c54e84d89afdff97ca2d9752eb951907f88eb";
const ORDINARY: [&str; 3] = ["QTUDO_Inercial_Atual.MGB", "YTUDO.MGB", "HANDTUDO.MGB"];
const FORECAST: [&str; 2] = ["QTUDO_Inercial_Prev.MGB", "YTUDO_prev.MGB"];

fn control_row(bytes: &[u8], markers: &[&[u8]], replacement: &[u8]) -> Vec<u8> {
    let mut lines: Vec<_> = bytes.split_inclusive(|b| *b == b'\n').collect();
    let matching: Vec<_> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| {
            markers
                .iter()
                .all(|marker| line.windows(marker.len()).any(|s| s == *marker))
        })
        .map(|(i, _)| i)
        .collect();
    assert_eq!(matching.len(), 1);
    lines[matching[0] + 1] = replacement;
    lines.concat()
}

struct Fixture {
    root: PathBuf,
    par: Vec<u8>,
    metadata: Vec<u8>,
    source: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let reference =
            PathBuf::from(std::env::var_os("MGB_RS_REFERENCE").expect("set MGB_RS_REFERENCE"));
        let engine = reference.join("frozen/runner/MGB_Inercial_Prev_RSH");
        assert_eq!(
            mgb_ops::store::digest_file(&engine).unwrap().0,
            ENGINE_SHA256
        );
        fs::create_dir_all("runs").unwrap();
        let root = tempfile::Builder::new()
            .prefix("engine-contract-")
            .tempdir_in("runs")
            .unwrap()
            .keep()
            .canonicalize()
            .unwrap();
        let source = reference.join("capture/runs/zero/Input");
        mgb_ops::store::copy_tree(&source, &root.join("Input")).unwrap();
        mgb_ops::store::copy_tree(&engine, &root.join("engine")).unwrap();
        let par = fs::read(source.join("PARHIG.hig")).unwrap();
        let metadata = fs::read(source.join("Previsao.meta")).unwrap();
        eprintln!("Engine control qualification: {}", root.display());
        Self {
            root,
            par,
            metadata,
            source,
        }
    }
    fn configure(&self, mode: usize, total: usize, horizon: usize) {
        assert!(horizon < total);
        let first = chrono::NaiveDate::from_ymd_opt(2026, 7, 10)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap();
        let forecast_first = first + chrono::Duration::hours((total - horizon) as i64);
        let save_after = first + chrono::Duration::hours(total as i64 + 1);
        let par = control_row(
            &self.par,
            &[b"NT", b"DT"],
            format!("{total:10}{:10.1}\r\n", 3600.0).as_bytes(),
        );
        let par = control_row(&par, &[b"ICALIB"], format!("{mode:10}\r\n").as_bytes());
        fs::write(self.root.join("Input/PARHIG.hig"), par).unwrap();
        let metadata = control_row(
            &self.metadata,
            &[b"HORIZ(NT)"],
            format!("{} {horizon}\r\n", forecast_first.format("%Y %m %d %H")).as_bytes(),
        );
        fs::write(self.root.join("Input/Previsao.meta"), metadata).unwrap();
        fs::write(
            self.root.join("Input/DATA.hot"),
            format!(
                "{:6}{:6}{:6}{:6}\n",
                save_after.year(),
                save_after.month(),
                save_after.day(),
                save_after.hour()
            ),
        )
        .unwrap();
        let expected = total * MINIS * 4;
        let mut rainfall = Vec::new();
        fs::File::open(self.source.join("CHUVABIN.hig"))
            .unwrap()
            .take(expected as u64)
            .read_to_end(&mut rainfall)
            .unwrap();
        assert_eq!(rainfall.len(), expected);
        fs::write(self.root.join("Input/CHUVABIN.hig"), rainfall).unwrap();
    }
    fn run(&self, name: &str) -> (std::process::ExitStatus, PathBuf) {
        let root = self.root.join(name);
        fs::create_dir(&root).unwrap();
        let output = root.join("Output");
        fs::create_dir(&output).unwrap();
        fs::copy(self.root.join("Input/PARHIG.hig"), root.join("PARHIG.hig")).unwrap();
        if self.root.join("Input/Previsao.meta").exists() {
            fs::copy(
                self.root.join("Input/Previsao.meta"),
                root.join("Previsao.meta"),
            )
            .unwrap();
        }
        let mut child = Command::new(self.root.join("engine"))
            .current_dir(&root)
            .env_clear()
            .env("MGB_INPUT_DIR", self.root.join("Input"))
            .env("MGB_OUTPUT_DIR", &output)
            .env("OMP_NUM_THREADS", "1")
            .env("TZ", "America/Sao_Paulo")
            .stdin(Stdio::null())
            .stdout(fs::File::create(root.join("stdout.log")).unwrap())
            .stderr(fs::File::create(root.join("stderr.log")).unwrap())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                return (status, output);
            }
            if Instant::now() >= deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("regional engine control probe timed out");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn stream(output: &Path, name: &str, rows: usize) -> Vec<u8> {
    let bytes = fs::read(output.join(name)).unwrap();
    assert_eq!(bytes.len(), rows * MINIS * 4, "{name}");
    assert!(
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .all(|v| f32::from_le_bytes(*v).is_finite()),
        "{name}"
    );
    bytes
}

#[test]
#[ignore = "requires the explicit frozen RS reference and Linux numerical engine"]
fn regional_binary_reads_metadata_and_configured_mode_zero_still_forecasts() {
    let fixture = Fixture::new();
    fixture.configure(0, 3, 2);
    fs::remove_file(fixture.root.join("Input/Previsao.meta")).unwrap();
    let (status, output) = fixture.run("missing-metadata");
    assert!(!status.success());
    let stderr = fs::read_to_string(output.parent().unwrap().join("stderr.log")).unwrap();
    assert!(stderr.contains("Previsao.meta") && stderr.contains("Cannot open file"));
    fs::write(fixture.root.join("Input/Previsao.meta"), b"").unwrap();
    let (status, output) = fixture.run("empty-metadata");
    assert!(!status.success());
    let stderr = fs::read_to_string(output.parent().unwrap().join("stderr.log")).unwrap();
    assert!(stderr.contains("Previsao.meta") && stderr.contains("End of file"));

    fixture.configure(0, 3, 2);
    let (status, mode0) = fixture.run("mode0-active-forecast");
    assert!(status.success());
    stream(&mode0, ORDINARY[0], 1);
    for name in FORECAST {
        stream(&mode0, name, 2);
    }
    fixture.configure(2, 3, 2);
    let (status, mode2) = fixture.run("mode2-active-forecast");
    assert!(status.success());
    for name in ORDINARY.into_iter().chain(FORECAST) {
        assert_eq!(
            fs::read(mode0.join(name)).unwrap(),
            fs::read(mode2.join(name)).unwrap(),
            "{name}"
        );
    }
}

#[test]
#[ignore = "requires the explicit frozen RS reference and Linux numerical engine"]
fn regional_binary_supports_full_ordinary_run_with_inert_startup_metadata() {
    let fixture = Fixture::new();
    fixture.configure(0, 362, 0);
    let (status, output) = fixture.run("full-ordinary");
    assert!(status.success());
    for name in ORDINARY {
        stream(&output, name, 362);
    }
    for name in FORECAST {
        stream(&output, name, 0);
    }
}
