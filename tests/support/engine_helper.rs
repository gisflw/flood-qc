use std::{env, fs};
fn main() {
    if env::args().nth(1).as_deref() == Some("lock") {
        use std::io::{Read, Write};
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(env::args().nth(2).unwrap())
            .unwrap();
        file.try_lock().unwrap();
        std::io::stdout().write_all(b"locked\n").unwrap();
        let mut byte = [0];
        let _ = std::io::stdin().read(&mut byte);
        return;
    }
    let input = env::current_dir().unwrap().join("input");
    let output = env::current_dir().unwrap().join("output");
    let scenario = input
        .parent()
        .unwrap()
        .file_name()
        .unwrap()
        .to_string_lossy();
    let control = fs::read_to_string(input.join("hru.def")).unwrap_or_default();
    if control
        .lines()
        .any(|line| line == format!("log:{scenario}"))
    {
        use std::io::Write;
        write!(std::io::stdout(), "output for {scenario}\r\n").unwrap();
        writeln!(std::io::stderr(), "diagnostic for {scenario}").unwrap();
    }
    if control
        .lines()
        .any(|line| line == format!("wait:{scenario}"))
    {
        let proceed = input.parent().unwrap().join("continue");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !proceed.exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for the CLI test"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    if control
        .lines()
        .any(|line| line == format!("sleep:{scenario}"))
    {
        fs::write(
            input.parent().unwrap().join("pid"),
            std::process::id().to_string(),
        )
        .unwrap();
        std::thread::sleep(std::time::Duration::from_secs(30));
    }
    if control
        .lines()
        .any(|line| line == format!("fail:{scenario}"))
    {
        std::process::exit(3);
    }
    if control
        .lines()
        .any(|line| line == format!("large:{scenario}"))
    {
        use std::io::Write;
        std::io::stdout().write_all(&vec![b'x'; 2_000_000]).unwrap();
        std::io::stderr().write_all(&vec![b'y'; 2_000_000]).unwrap();
    }
    assert_eq!(env::var("MGB_NONINTERACTIVE").unwrap(), "1");
    assert!(env::var_os("MGB_INPUT_DIR").is_none());
    assert!(env::var_os("MGB_OUTPUT_DIR").is_none());
    let history = fs::read(input.join("precipitation.bin")).unwrap().len() / 4;
    let horizon = 0;
    let binary = |count: usize, value: f32| -> Vec<u8> {
        (0..count).flat_map(|_| value.to_le_bytes()).collect()
    };
    fs::write(output.join("discharge.bin"), binary(history, 2.0)).unwrap();
    fs::write(output.join("level.bin"), binary(history, 1.0041)).unwrap();
    if control.lines().any(|line| line == "hand") {
        let levels: Vec<_> = (0..history).map(|index| 3.5 + index as f32).collect();
        let bytes = |values: &[f32]| {
            values
                .iter()
                .copied()
                .flat_map(f32::to_le_bytes)
                .collect::<Vec<_>>()
        };
        let mut mixed = levels.clone();
        mixed[..horizon].fill(5.5);
        fs::write(output.join("level.bin"), bytes(&mixed)).unwrap();
        if !control
            .lines()
            .any(|line| line == format!("hand-missing:{scenario}"))
        {
            let mut depth: Vec<_> = mixed.iter().map(|value| value - 10.0).collect();
            if control
                .lines()
                .any(|line| line == format!("hand-bad:{scenario}"))
            {
                *depth.last_mut().unwrap() = 9.5;
            }
            let mut depth = bytes(&depth);
            if control
                .lines()
                .any(|line| line == format!("hand-length:{scenario}"))
            {
                depth.pop();
            }
            fs::write(output.join("flooded_level.bin"), depth).unwrap();
        }
    }
    if control
        .lines()
        .any(|line| line == format!("malformed:{scenario}"))
    {
        fs::write(output.join("level.bin"), [1]).unwrap();
    }
    if scenario != ".history" {
        fs::write(input.parent().unwrap().join("finished"), b"done").unwrap();
    }
    if control
        .lines()
        .any(|line| line == format!("manifest:{scenario}"))
    {
        fs::create_dir(input.ancestors().nth(3).unwrap().join("active.toml")).unwrap();
    }
}
