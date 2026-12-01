use super::{
    CALENDAR, CHUNK, FILL, InundationLevel, InundationMetadata, LEVELS, TIME_UNITS, format_error,
    schema,
};
use crate::store::netcdf::{attach_dimensions, mark_scale, new_file, put_text};
use crate::store::{StoreError, sync_directory};
use chrono::TimeZone;
use rust_hdf5::{H5Dataset, H5File};
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use terrio::Window;

pub(crate) struct InundationStage {
    _lock: File,
    directory: Option<PathBuf>,
}

impl InundationStage {
    pub(crate) fn lock(results: &Path, scenario: &str) -> Result<Self, StoreError> {
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(results.join(format!(".inundation-{scenario}.lock")))?;
        lock.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => StoreError::Integrity(format!(
                "inundation processing is already active for scenario {scenario}"
            )),
            TryLockError::Error(error) => StoreError::Io(error),
        })?;
        Ok(Self {
            _lock: lock,
            directory: None,
        })
    }

    pub(crate) fn temporary_file(&mut self, parent: &Path) -> Result<PathBuf, StoreError> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = parent.join(format!(
            ".inundation-{}-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir)?;
        let file = dir.join(super::FLOOD_MASK_FILE);
        self.directory = Some(dir);
        Ok(file)
    }

    pub(crate) fn publish(
        &self,
        staged: &Path,
        destination: &Path,
        replace: bool,
        check_cancelled: impl FnOnce() -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        let parent = destination
            .parent()
            .ok_or_else(|| schema("flood mask has no parent"))?;
        File::open(staged)?.sync_all()?;
        // Keep the original inode until directory synchronization succeeds.
        let original = staged.with_file_name("previous_flood_mask.nc");
        if replace {
            fs::hard_link(destination, &original)?;
        }
        check_cancelled()?;
        if replace {
            replace_file(staged, destination)?;
        } else {
            fs::hard_link(staged, destination)?;
        }
        if let Err(error) = sync_directory(parent) {
            if replace {
                replace_file(&original, destination)?;
            } else {
                fs::remove_file(destination)?;
            }
            return Err(format_error(error));
        }
        Ok(())
    }
}

fn replace_file(from: &Path, to: &Path) -> Result<(), StoreError> {
    #[cfg(windows)]
    atomicwrites::replace_atomic(from, to)?;
    #[cfg(not(windows))]
    fs::rename(from, to)?;
    Ok(())
}

impl Drop for InundationStage {
    fn drop(&mut self) {
        if let Some(directory) = &self.directory {
            let _ = fs::remove_dir_all(directory);
        }
    }
}

pub(crate) struct InundationWriter {
    file: H5File,
    levels: Vec<H5Dataset>,
}

impl InundationWriter {
    pub(crate) fn create(path: &Path, meta: &InundationMetadata) -> Result<Self, StoreError> {
        meta.validate()?;
        let file = new_file(path)?;
        let processing = serde_json::to_string(&meta.provenance).map_err(format_error)?;
        for (name, value) in [
            ("Conventions", "CF-1.8"),
            ("artifact_kind", "flood_mask"),
            ("processing_json", &processing),
            ("operation_timezone", &meta.timeline.time_zone),
        ] {
            put_text(name, value, |name, kind, bytes| {
                file.set_attr_typed(name, kind, bytes)
            })?;
        }
        file.set_attr_numeric(
            "historical_count",
            &i64::try_from(meta.historical_count).map_err(format_error)?,
        )?;
        for (name, value) in [
            ("origin_x", meta.origin_x),
            ("origin_y", meta.origin_y),
            ("pixel_width", meta.pixel_width),
            ("pixel_height", meta.pixel_height),
        ] {
            file.set_attr_numeric(name, &value)?;
        }
        write_projection(&file, meta.epsg)?;
        let time = write_time(&file, meta)?;
        let mut levels = Vec::with_capacity(LEVELS.len());
        for (index, level) in LEVELS.into_iter().enumerate() {
            levels.push(define_mask(&file, meta, level, &time, 2 + 2 * index)?);
        }
        Ok(Self { file, levels })
    }

    pub(crate) fn write(
        &mut self,
        level: InundationLevel,
        time: usize,
        window: Window,
        data: &[u8],
    ) -> Result<(), StoreError> {
        self.levels[level.index()].write_slice(
            &[time, window.y, window.x],
            &[1, window.height, window.width],
            data,
        )?;
        Ok(())
    }

    pub(crate) fn close(self) -> Result<(), StoreError> {
        self.file.close()?;
        Ok(())
    }
}

fn text(variable: &H5Dataset, name: &str, value: &str) -> Result<(), StoreError> {
    put_text(name, value, |name, kind, bytes| {
        variable.set_attr_typed(name, kind, bytes)
    })
}

fn write_projection(file: &H5File, epsg: i32) -> Result<(), StoreError> {
    let crs = file.new_dataset::<i32>().shape([]).create("crs")?;
    let srs = terrio::crs::SpatialRef::from_epsg(epsg as u32).map_err(format_error)?;
    let wkt = srs
        .to_wkt()
        .ok_or_else(|| schema("missing source CRS WKT"))?;
    let (semi_major, inverse_flattening) = match epsg {
        4326 => (6_378_137.0_f64, 298.257_223_563_f64),
        4618 => (6_378_160.0_f64, 298.25_f64),
        _ => return Err(schema("unsupported geographic CRS")),
    };
    text(&crs, "grid_mapping_name", "latitude_longitude")?;
    text(&crs, "crs_wkt", &wkt)?;
    crs.new_attr::<i32>()
        .create("epsg_code")?
        .write_numeric(&epsg)?;
    for (name, value) in [
        ("longitude_of_prime_meridian", 0.0_f64),
        ("semi_major_axis", semi_major),
        ("inverse_flattening", inverse_flattening),
    ] {
        crs.new_attr::<f64>().create(name)?.write_numeric(&value)?;
    }
    crs.write_raw(&[0_i32])?;
    Ok(())
}

fn define_mask(
    file: &H5File,
    meta: &InundationMetadata,
    level: InundationLevel,
    time: &H5Dataset,
    y_id: usize,
) -> Result<H5Dataset, StoreError> {
    let (name, y, x) = level.names();
    let (width, height) = meta.dimensions(level);
    let y = write_coordinate(file, meta, level, y, height, false, y_id)?;
    let x = write_coordinate(file, meta, level, x, width, true, y_id + 1)?;
    let mask = file
        .new_dataset::<u8>()
        .shape([meta.timeline.bounds.len(), height, width])
        .chunk(&level.chunk(width, height))
        .deflate(1)
        .fill_value(FILL)
        .create(name)?;
    attach_dimensions(&mask, &[(0, time), (y_id, &y), (y_id + 1, &x)])?;
    mask.new_attr::<u8>()
        .create("_FillValue")?
        .write_numeric(&FILL)?;
    text(&mask, "grid_mapping", "crs")?;
    if meta.historical_count < meta.timeline.bounds.len() {
        text(&mask, "coordinates", "forecast_reference_time")?;
    }
    mask.new_attr::<u8>()
        .shape([2])
        .create("valid_range")?
        .write_array(&[0, level.maximum()])?;
    if level == InundationLevel::Full {
        text(&mask, "long_name", "inundation extent")?;
        text(&mask, "units", "1")?;
        mask.new_attr::<u8>()
            .shape([2])
            .create("flag_values")?
            .write_array(&[0_u8, 1])?;
        text(&mask, "flag_meanings", "dry wet")?;
    } else {
        text(
            &mask,
            "long_name",
            "percentage of block pixels classified as wet",
        )?;
        text(&mask, "units", "%")?;
    }
    Ok(mask)
}

fn write_coordinate(
    file: &H5File,
    meta: &InundationMetadata,
    level: InundationLevel,
    name: &str,
    len: usize,
    east: bool,
    id: usize,
) -> Result<H5Dataset, StoreError> {
    let variable = file.new_dataset::<f64>().shape([len]).create(name)?;
    mark_scale(&variable, id, Some(name), len)?;
    let (axis, standard_name, units) = if east {
        ("X", "longitude", "degrees_east")
    } else {
        ("Y", "latitude", "degrees_north")
    };
    for (name, value) in [
        ("axis", axis),
        ("standard_name", standard_name),
        ("units", units),
    ] {
        text(&variable, name, value)?;
    }
    for start in (0..len).step_by(CHUNK) {
        let end = (start + CHUNK).min(len);
        let values: Vec<_> = (start..end)
            .map(|i| meta.coordinate(level, east, i))
            .collect();
        variable.write_slice(&[start], &[end - start], &values)?;
    }
    Ok(variable)
}

fn write_time(file: &H5File, meta: &InundationMetadata) -> Result<H5Dataset, StoreError> {
    let zone: chrono_tz::Tz = meta.timeline.time_zone.parse().map_err(format_error)?;
    let len = meta.timeline.bounds.len();
    let mut bounds = Vec::with_capacity(len * 2);
    let mut values = Vec::with_capacity(len);
    for interval in &meta.timeline.bounds {
        let start = zone
            .from_local_datetime(&interval.start)
            .single()
            .ok_or_else(|| schema("invalid local time"))?;
        let end = zone
            .from_local_datetime(&interval.end)
            .single()
            .ok_or_else(|| schema("invalid local time"))?;
        bounds.extend([start.timestamp(), end.timestamp()]);
        values.push(end.timestamp());
    }
    let time = file.new_dataset::<i64>().shape([len]).create("time")?;
    mark_scale(&time, 0, Some("time"), len)?;
    for (name, value) in [
        ("standard_name", "time"),
        ("units", TIME_UNITS),
        ("calendar", CALENDAR),
        ("bounds", "time_bounds"),
        ("axis", "T"),
    ] {
        text(&time, name, value)?;
    }
    time.write_raw(&values)?;
    let bound_scale = file.new_dataset::<i32>().shape([2]).create("bounds")?;
    mark_scale(&bound_scale, 1, None, 2)?;
    let time_bounds = file
        .new_dataset::<i64>()
        .shape([len, 2])
        .create("time_bounds")?;
    attach_dimensions(&time_bounds, &[(0, &time), (1, &bound_scale)])?;
    time_bounds.write_raw(&bounds)?;
    if meta.historical_count < len {
        let reference = file
            .new_dataset::<i64>()
            .shape([])
            .create("forecast_reference_time")?;
        text(&reference, "standard_name", "forecast_reference_time")?;
        text(&reference, "units", TIME_UNITS)?;
        text(&reference, "calendar", CALENDAR)?;
        reference.write_raw(&[values[meta.historical_count - 1]])?;
    }
    Ok(time)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{IntervalAxis, TimeInterval};

    #[test]
    fn compressed_windows_preserve_fill_and_reopen_at_chunk_edges() {
        let start = chrono::NaiveDate::from_ymd_opt(2026, 1, 1)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap();
        let metadata = InundationMetadata {
            width: 259,
            height: 258,
            epsg: 4326,
            origin_x: -55.0,
            origin_y: -30.0,
            pixel_width: 0.001,
            pixel_height: -0.001,
            timeline: IntervalAxis {
                time_zone: "UTC".into(),
                bounds: vec![TimeInterval {
                    start,
                    end: start + chrono::TimeDelta::hours(1),
                }],
            },
            historical_count: 1,
            provenance: super::super::InundationProvenance {
                run_manifest_sha256: "a".repeat(64),
                scenario: "reference".into(),
                hand_sha256: "b".repeat(64),
                catchments_sha256: "c".repeat(64),
                flood_source_sha256: "d".repeat(64),
                hand_sidecars: vec![],
                catchments_sidecars: vec![],
                vertical_datum: "Z0".into(),
                hand_vertical_shift_m: 0,
                include_nonpositive_hand: false,
                hand_in_decimetres: false,
            },
        };
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("mask.nc");
        let mut writer = InundationWriter::create(&path, &metadata).unwrap();
        writer
            .write(
                InundationLevel::Full,
                0,
                Window::new(255, 255, 3, 2),
                &[0, 1, 0, 1, 0, 1],
            )
            .unwrap();
        writer
            .write(InundationLevel::Full, 0, Window::new(258, 257, 1, 1), &[1])
            .unwrap();
        assert!(
            writer
                .write(InundationLevel::Full, 0, Window::new(259, 257, 1, 1), &[0])
                .is_err()
        );
        writer.close().unwrap();

        let mask = super::super::InundationMask::open(&path).unwrap();
        assert_eq!(mask.metadata(), &metadata);
        assert_eq!(
            mask.read_window(InundationLevel::Full, 0, 254, 254, 5, 4)
                .unwrap(),
            [
                255, 255, 255, 255, 255, 255, 0, 1, 0, 255, 255, 1, 0, 1, 255, 255, 255, 255, 255,
                1,
            ]
        );
        assert_eq!(
            mask.read_window(InundationLevel::Overview16, 0, 16, 16, 1, 1)
                .unwrap(),
            [255]
        );
        mask.validate_payload(|| Ok(())).unwrap();
    }
}
