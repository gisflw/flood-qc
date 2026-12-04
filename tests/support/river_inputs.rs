use std::{fs, path::Path};
/// Reviewed one-catchment modern inputs for orchestration tests. Scientific
/// qualification uses the independently built external engine fixture.
pub fn install(input: &Path) {
    fs::create_dir_all(input).unwrap();
    let columns = [
        (8, "CatID", "1"),
        (8, "Mini", "1"),
        (15, "Xcen", "0"),
        (15, "Ycen", "0"),
        (8, "Sub", "1"),
        (15, "Area_(km2)", "1"),
        (15, "AreaM_(km2)", "1"),
        (15, "Ltr_(km)", "1"),
        (15, "Str_(m/km)", "1"),
        (15, "Lrl_(km)", "1"),
        (15, "Srl_(m/km)", "1"),
        (8, "MiniJus", "-1"),
        (8, "Ordem", "1"),
        (5, "Hdr", "1"),
        (10, "Width", "2.00"),
        (10, "Depth", "8.00"),
        (10, "NMAN", "0.04"),
        (10, "BLC_01", "100.00"),
    ];
    let header: String = columns.iter().map(|(w, n, _)| format!("{n:>w$}")).collect();
    let row: String = columns.iter().map(|(w, _, v)| format!("{v:>w$}")).collect();
    fs::write(input.join("mini.gtp"), format!("{header}\n{row}\n")).unwrap();
    fs::write(
        input.join("config.nml"),
        include_str!("../fixtures/river-config.nml"),
    )
    .unwrap();
    fs::write(
        input.join("climate.reg"),
        "catchment region\n     1     1\n",
    )
    .unwrap();
    let soil = format!(
        "Watershed 1\n       use      Wm       b    Kbas    Kint      XL     CAP      Wc\n{:<10}{}\n{:<10}{:>8}\n{:<10}{:>8}\n{:<10}{:>8}\n{:<10}{:>8}\n",
        "hru",
        [50.0, 0.2, 1.0, 12.0, 0.67, 0.0, 0.3, 0.0]
            .map(|v| format!("{v:8.3}"))
            .concat(),
        "CS",
        "24.0",
        "CI",
        "46.0",
        "CB",
        "100.0",
        "QB_M3/SKM2",
        "0.003"
    );
    fs::write(input.join("soil.par"), soil).unwrap();
    let mut vegetation = String::new();
    for (i, value) in [0.12, 1.0, 0.5, 50.0].iter().enumerate() {
        for _ in 0..if i == 0 { 4 } else { 2 } {
            vegetation.push_str("header\n");
        }
        vegetation.push_str(&format!(
            "{:<10}{}\n",
            "hru",
            format!("{value:5.2}").repeat(12)
        ));
    }
    fs::write(input.join("vegetation.par"), vegetation).unwrap();
    let climate: Vec<f32> = [20.0, 70.0, 10.0, 1.0, 100.0]
        .into_iter()
        .flat_map(|v| [v; 12])
        .collect();
    fs::write(
        input.join("monthly_climatology.bin"),
        climate
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<_>>(),
    )
    .unwrap();
    fs::write(input.join("flood_stage.bin"), 10_i32.to_le_bytes()).unwrap();
    fs::write(
        input.join("flood_area.bin"),
        (1..=100)
            .flat_map(|i| (f64::from(i) * 0.1).to_le_bytes())
            .collect::<Vec<_>>(),
    )
    .unwrap();
    fs::write(input.join("hru.def"), "hru // test controls\n").unwrap();
}
