use std::path::Path;

use rust_hdf5::{H5Dataset, H5File, H5Type};

pub fn flood_source(
    path: &Path,
    time_zone: &str,
    units: &str,
    historical_count: usize,
    provenance: &str,
    ids: &[i64],
    (depth, channel): (&[f32], &[f32]),
) {
    let file = H5File::create(path).unwrap();
    file.set_attr_numeric("historical_count", &(historical_count as i64))
        .unwrap();
    for (name, value) in [
        ("artifact_kind", "flood_source"),
        ("units", "m"),
        ("operation_timezone", time_zone),
        (
            "source_id",
            serde_json::from_str::<serde_json::Value>(provenance).unwrap()["source_ids"][0]
                .as_str()
                .unwrap(),
        ),
        ("crs", "EPSG:4326"),
        ("processing_json", provenance),
    ] {
        file.set_attr_string(name, value).unwrap();
    }
    let count = depth.len() / ids.len();
    let time = file
        .new_dataset::<i64>()
        .shape([count])
        .create("time")
        .unwrap();
    let bounds = file
        .new_dataset::<i32>()
        .shape([2])
        .create("bounds")
        .unwrap();
    let basin = file
        .new_dataset::<i32>()
        .shape([ids.len()])
        .create("basin")
        .unwrap();
    for (id, scale, name) in [
        (0, &time, "time"),
        (
            1,
            &bounds,
            "This is a netCDF dimension but not a netCDF variable. 2",
        ),
        (
            2,
            &basin,
            "This is a netCDF dimension but not a netCDF variable. basin",
        ),
    ] {
        scale.set_scale(Some(name)).unwrap();
        scale
            .new_attr::<i32>()
            .create("_Netcdf4Dimid")
            .unwrap()
            .write_numeric(&id)
            .unwrap();
    }
    for (name, value) in [
        ("units", units),
        ("calendar", "proleptic_gregorian"),
        ("bounds", "time_bounds"),
    ] {
        text(&time, name, value);
    }
    time.write_raw(
        &(1..=count as i64)
            .map(|idx| idx * 3_600)
            .collect::<Vec<_>>(),
    )
    .unwrap();
    let time_bounds: Vec<_> = (0..count as i64)
        .flat_map(|idx| [idx * 3_600, (idx + 1) * 3_600])
        .collect();
    variable(
        &file,
        "time_bounds",
        &time_bounds,
        &[(0, &time), (1, &bounds)],
    );
    variable(&file, "mini_id", ids, &[(2, &basin)]);
    text(
        &variable(
            &file,
            "hand_relative_level",
            depth,
            &[(0, &time), (2, &basin)],
        ),
        "units",
        "m",
    );
    text(
        &variable(&file, "channel_depth", channel, &[(2, &basin)]),
        "units",
        "m",
    );
    file.close().unwrap();
}

fn variable<T: H5Type>(
    file: &H5File,
    name: &str,
    values: &[T],
    scales: &[(i32, &H5Dataset)],
) -> H5Dataset {
    let shape: Vec<_> = scales.iter().map(|(_, scale)| scale.shape()[0]).collect();
    let variable = file.new_dataset::<T>().shape(&shape).create(name).unwrap();
    for (axis, (_, scale)) in scales.iter().enumerate() {
        variable.attach_scale(axis, scale).unwrap();
    }
    let coordinates: Vec<_> = scales.iter().map(|(id, _)| *id).collect();
    variable
        .new_attr::<i32>()
        .shape([coordinates.len()])
        .create("_Netcdf4Coordinates")
        .unwrap()
        .write_array(&coordinates)
        .unwrap();
    variable.write_raw(values).unwrap();
    variable
}

pub fn text(variable: &H5Dataset, name: &str, value: &str) {
    variable
        .new_attr::<u8>()
        .create(name)
        .unwrap()
        .write_string(value)
        .unwrap();
}
