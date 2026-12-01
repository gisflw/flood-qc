use super::{IntervalAxis, StoreError, TimeInterval};
use chrono::{Offset, Utc};
use rust_hdf5::{FillValue, H5Dataset, H5Type, format::messages::filter::FILTER_DEFLATE};
use serde::{Deserialize, Serialize};
use std::path::Path;

use super::netcdf::{Array, DataType, Dataset, matches_type, scalar_attr};

mod raster;
mod write;
pub(crate) use self::raster::{InundationRasters, cache_catchments};
pub(crate) use self::write::{InundationStage, InundationWriter};
pub(crate) const INUNDATION_TILE: usize = 1024;

pub const FLOOD_MASK_FILE: &str = "flood_mask.nc";
const FILL: u8 = 255;
const CHUNK: usize = 256;
const TIME_UNITS: &str = "seconds since 1970-01-01 00:00:00 +00:00";
const CALENDAR: &str = "proleptic_gregorian";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InundationLevel {
    Full,
    Overview4,
    Overview16,
}

impl std::hash::Hash for InundationLevel {
    fn hash<H: std::hash::Hasher>(&self, hasher: &mut H) {
        hasher.write_usize(self.factor());
    }
}

impl InundationLevel {
    const fn index(self) -> usize {
        match self {
            Self::Full => 0,
            Self::Overview4 => 1,
            Self::Overview16 => 2,
        }
    }

    pub const fn factor(self) -> usize {
        match self {
            Self::Full => 1,
            Self::Overview4 => 4,
            Self::Overview16 => 16,
        }
    }

    const fn names(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Full => ("inundation_mask", "y", "x"),
            Self::Overview4 => ("inundation_mask_4x", "y_4x", "x_4x"),
            Self::Overview16 => ("inundation_mask_16x", "y_16x", "x_16x"),
        }
    }

    const fn maximum(self) -> u8 {
        match self {
            Self::Full => 1,
            Self::Overview4 | Self::Overview16 => 100,
        }
    }

    fn chunk(self, width: usize, height: usize) -> [usize; 3] {
        let span = match self {
            Self::Full | Self::Overview4 => CHUNK,
            Self::Overview16 => CHUNK / 4,
        };
        [1, height.min(span), width.min(span)]
    }
}

const LEVELS: [InundationLevel; 3] = [
    InundationLevel::Full,
    InundationLevel::Overview4,
    InundationLevel::Overview16,
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InundationProvenance {
    pub run_manifest_sha256: String,
    pub scenario: String,
    pub hand_sha256: String,
    pub catchments_sha256: String,
    pub flood_source_sha256: String,
    pub hand_sidecars: Vec<(String, String)>,
    pub catchments_sidecars: Vec<(String, String)>,
    pub vertical_datum: String,
    pub hand_vertical_shift_m: i32,
    #[serde(default)]
    pub include_nonpositive_hand: bool,
    #[serde(default)]
    pub hand_in_decimetres: bool,
}

pub fn verify_inundation_run(
    run: &Path,
    scenario: &str,
    provenance: &InundationProvenance,
) -> Result<(), String> {
    if provenance.scenario != scenario {
        return Err(format!(
            "mask scenario {} does not match {scenario}",
            provenance.scenario
        ));
    }
    let manifest_sha256 = super::digest_file(&super::run_manifest_path(run)?)?.0;
    if provenance.run_manifest_sha256 == manifest_sha256 {
        return Ok(());
    }
    Err("mask was generated for a different run manifest".into())
}

impl InundationProvenance {
    fn validate(&self) -> Result<(), StoreError> {
        let digest = |s: &String| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        };
        if self.vertical_datum != "Z0"
            || self.hand_vertical_shift_m != 0
            || self.scenario.is_empty()
            || ![
                &self.run_manifest_sha256,
                &self.hand_sha256,
                &self.catchments_sha256,
                &self.flood_source_sha256,
            ]
            .into_iter()
            .chain(
                self.hand_sidecars
                    .iter()
                    .chain(&self.catchments_sidecars)
                    .map(|(_, sha)| sha),
            )
            .all(digest)
        {
            return Err(schema("invalid flood-mask provenance"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct InundationMetadata {
    pub width: usize,
    pub height: usize,
    pub epsg: i32,
    /// Northwest corner of the full-resolution grid.
    pub origin_x: f64,
    pub origin_y: f64,
    pub pixel_width: f64,
    /// Signed north-up pixel height.
    pub pixel_height: f64,
    pub timeline: IntervalAxis,
    pub historical_count: usize,
    pub provenance: InundationProvenance,
}

impl InundationMetadata {
    pub fn dimensions(&self, level: InundationLevel) -> (usize, usize) {
        let scale = level.factor();
        (self.width.div_ceil(scale), self.height.div_ceil(scale))
    }

    fn validate(&self) -> Result<(), StoreError> {
        validate_grid(
            self.width,
            self.height,
            self.epsg,
            [
                self.origin_x,
                self.pixel_width,
                0.,
                self.origin_y,
                0.,
                self.pixel_height,
            ],
        )?;
        if self.historical_count == 0 || self.historical_count > self.timeline.bounds.len() {
            return Err(schema("invalid flood-mask history/forecast split"));
        }
        self.timeline.validate().map_err(format_error)?;
        self.provenance.validate()
    }

    // The outermost overview cell can cover less than its nominal footprint.
    fn coordinate(&self, level: InundationLevel, east: bool, index: usize) -> f64 {
        let factor = level.factor();
        let (origin, step, size) = if east {
            (self.origin_x, self.pixel_width, self.width)
        } else {
            (self.origin_y, self.pixel_height, self.height)
        };
        let start = index * factor;
        let len = factor.min(size - start);
        origin + (start as f64 + len as f64 / 2.0) * step
    }
}

fn validate_grid(
    width: usize,
    height: usize,
    epsg: i32,
    transform: [f64; 6],
) -> Result<(), StoreError> {
    let [west, dx, rotate_x, north, rotate_y, dy] = transform;
    let east = west + dx * width as f64;
    let south = north + dy * height as f64;
    if width == 0
        || height == 0
        || !matches!(epsg, 4326 | 4618)
        || !transform.into_iter().all(f64::is_finite)
        || rotate_x != 0.
        || rotate_y != 0.
        || dx <= 0.
        || dy >= 0.
        || west < -180.
        || east > 180.
        || east <= west
        || south < -90.
        || north > 90.
        || south >= north
    {
        return Err(schema(
            "expected a north-up geographic grid in EPSG:4618 or EPSG:4326",
        ));
    }
    Ok(())
}

/// Lazy reader for the retained scenario flood mask.
pub struct InundationMask {
    levels: Vec<H5Dataset>,
    metadata: InundationMetadata,
}

impl std::fmt::Debug for InundationMask {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("InundationMask")
            .field("metadata", &self.metadata)
            .finish_non_exhaustive()
    }
}

impl InundationMask {
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let dataset = Dataset::open(path)?;
        let attrs = &dataset.attributes;
        if attrs["artifact_kind"].as_str() != Some("flood_mask")
            || attrs["Conventions"].as_str() != Some("CF-1.8")
        {
            return Err(schema("unsupported flood-mask schema"));
        }
        let full = dataset.array("inundation_mask")?;
        let [_, height, width] = full
            .handle
            .shape()
            .try_into()
            .map_err(|_| schema("invalid flood-mask shape"))?;
        let projection = checked_array(&dataset, "crs", DataType::I32, &[])?;
        if projection.attributes["grid_mapping_name"].as_str() != Some("latitude_longitude") {
            return Err(schema("invalid flood-mask grid mapping"));
        }
        let epsg = scalar_attr::<i32>(&projection.handle.attr("epsg_code")?)?;
        let pixel = |key: &str| scalar_attr::<f64>(&dataset.attr(key)?);
        let metadata = InundationMetadata {
            width,
            height,
            epsg,
            origin_x: pixel("origin_x")?,
            origin_y: pixel("origin_y")?,
            pixel_width: pixel("pixel_width")?,
            pixel_height: pixel("pixel_height")?,
            timeline: read_timeline(&dataset)?,
            historical_count: usize::try_from(scalar_attr::<i64>(
                &dataset.attr("historical_count")?,
            )?)
            .map_err(format_error)?,
            provenance: serde_json::from_str(
                attrs["processing_json"]
                    .as_str()
                    .ok_or_else(|| schema("missing flood-mask provenance"))?,
            )
            .map_err(format_error)?,
        };
        metadata.validate()?;
        check_forecast_reference(&dataset, &metadata)?;
        let mut levels = Vec::with_capacity(LEVELS.len());
        for level in LEVELS {
            let (name, y, x) = level.names();
            let (width, height) = metadata.dimensions(level);
            let array = checked_array(
                &dataset,
                name,
                DataType::U8,
                &[
                    ("time", metadata.timeline.bounds.len()),
                    (y, height),
                    (x, width),
                ],
            )?;
            if array.attributes["units"].as_str()
                != Some(if level == InundationLevel::Full {
                    "1"
                } else {
                    "%"
                })
                || array.attributes["coordinates"].as_str()
                    != (metadata.historical_count < metadata.timeline.bounds.len())
                        .then_some("forecast_reference_time")
                || scalar_attr::<u8>(&array.handle.attr("_FillValue")?)? != FILL
                || array.handle.fill_value()? != FillValue::UserDefined(vec![FILL])
                || array.attributes["grid_mapping"].as_str() != Some("crs")
                || array.handle.chunk_dims().as_deref() != Some(&level.chunk(width, height))
                || !matches!(array.handle.filters()?.as_slice(), [filter]
                    if filter.id == FILTER_DEFLATE && filter.cd_values == [1])
            {
                return Err(schema(format!("invalid {name} attributes or chunking")));
            }
            check_byte_array_attribute(&array.handle, "valid_range", &[0, level.maximum()])?;
            if level == InundationLevel::Full {
                check_byte_array_attribute(&array.handle, "flag_values", &[0, 1])?;
                if array.attributes["flag_meanings"].as_str() != Some("dry wet") {
                    return Err(schema("invalid mask flag meanings"));
                }
            }
            for (east, (coord, len)) in [(true, (x, width)), (false, (y, height))] {
                let coordinate = checked_array(&dataset, coord, DataType::F64, &[(coord, len)])?;
                if coordinate.attributes["units"].as_str()
                    != Some(if east {
                        "degrees_east"
                    } else {
                        "degrees_north"
                    })
                    || coordinate.attributes["axis"].as_str() != Some(if east { "X" } else { "Y" })
                    || coordinate.attributes["standard_name"].as_str()
                        != Some(if east { "longitude" } else { "latitude" })
                {
                    return Err(schema("invalid mask coordinate metadata"));
                }
                for start in (0..len).step_by(CHUNK) {
                    let count = CHUNK.min(len - start);
                    let values = coordinate
                        .handle
                        .read_numeric_slice_as::<f64>(&[start], &[count])?;
                    if values.len() != count
                        || values
                            .iter()
                            .enumerate()
                            .any(|(i, &value)| value != metadata.coordinate(level, east, start + i))
                    {
                        return Err(schema(format!("invalid {coord} coordinates")));
                    }
                }
            }
            levels.push(array.handle);
        }
        Ok(Self { levels, metadata })
    }

    pub fn metadata(&self) -> &InundationMetadata {
        &self.metadata
    }

    /// Read one time step at the selected level, as row-major pixels.
    pub fn read_window(
        &self,
        level: InundationLevel,
        time: usize,
        x: usize,
        y: usize,
        width: usize,
        height: usize,
    ) -> Result<Vec<u8>, StoreError> {
        let (cols, rows) = self.metadata.dimensions(level);
        if !terrio::Window::new(x, y, width, height).fits(cols, rows) {
            return Err(StoreError::InvalidValue(
                "flood-mask window is outside the grid".into(),
            ));
        }
        let (name, _, _) = level.names();
        let bytes =
            self.levels[level.index()].read_slice::<u8>(&[time, y, x], &[1, height, width])?;
        if bytes.len()
            != width
                .checked_mul(height)
                .ok_or_else(|| schema("mask window overflow"))?
        {
            return Err(schema("incomplete mask window"));
        }
        if bytes.iter().any(|&n| n != FILL && n > level.maximum()) {
            return Err(StoreError::Integrity(format!("invalid values in {name}")));
        }
        Ok(bytes)
    }

    pub(crate) fn validate_payload(
        &self,
        mut cancelled: impl FnMut() -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        let times = self.metadata.timeline.bounds.len();
        let mut pixels = Vec::new();
        for level in LEVELS {
            let (name, _, _) = level.names();
            let variable = &self.levels[level.index()];
            let (width, height) = self.metadata.dimensions(level);
            let span = INUNDATION_TILE / level.factor();
            for time in 0..times {
                for y in (0..height).step_by(span) {
                    let rows = span.min(height - y);
                    for x in (0..width).step_by(span) {
                        cancelled()?;
                        let columns = span.min(width - x);
                        pixels.resize(rows * columns, 0_u8);
                        variable.read_slice_into(
                            &mut pixels,
                            &[time, y, x],
                            &[1, rows, columns],
                        )?;
                        if pixels
                            .iter()
                            .any(|&value| value != FILL && value > level.maximum())
                        {
                            return Err(schema(format!("invalid values in {name}")));
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

fn check_byte_array_attribute(
    dataset: &H5Dataset,
    name: &str,
    expected: &[u8],
) -> Result<(), StoreError> {
    let attr = dataset.attr(name)?;
    if !matches_type(&attr.datatype()?, u8::hdf5_type())
        || attr.read_numeric_as::<u8>()? != expected
    {
        return Err(schema(format!("invalid mask {name}")));
    }
    Ok(())
}

fn read_timeline(dataset: &Dataset) -> Result<IntervalAxis, StoreError> {
    let time = dataset.array("time").map_err(format_error)?;
    let [len] = time
        .handle
        .shape()
        .try_into()
        .map_err(|_| schema("invalid flood-mask time shape"))?;
    let time = checked_array(dataset, "time", DataType::I64, &[("time", len)])?;
    if time.attributes["units"].as_str() != Some(TIME_UNITS)
        || time.attributes["calendar"].as_str() != Some(CALENDAR)
        || time.attributes["bounds"].as_str() != Some("time_bounds")
    {
        return Err(schema("invalid flood-mask time metadata"));
    }
    let bounds = checked_array(
        dataset,
        "time_bounds",
        DataType::I64,
        &[("time", len), ("bounds", 2)],
    )?
    .handle
    .read_numeric_as::<i64>()?;
    let ends = time.handle.read_numeric_as::<i64>()?;
    if len.checked_mul(2) != Some(bounds.len()) || ends.len() != len {
        return Err(schema("incomplete flood-mask time buffers"));
    }
    let time_zone = dataset.attributes["operation_timezone"]
        .as_str()
        .ok_or_else(|| schema("missing flood-mask operation timezone"))?;
    let zone: chrono_tz::Tz = time_zone.parse().map_err(format_error)?;
    let local = |n| {
        let timestamp = chrono::DateTime::<Utc>::from_timestamp(n, 0)
            .ok_or_else(|| schema("flood-mask timestamp is out of range"))?
            .with_timezone(&zone);
        timestamp
            .naive_utc()
            .checked_add_offset(timestamp.offset().fix())
            .ok_or_else(|| schema("flood-mask local timestamp is out of range"))
    };
    let bounds = bounds
        .as_chunks::<2>()
        .0
        .iter()
        .zip(&ends)
        .map(|(&[start, end], &label)| {
            if label != end {
                return Err(schema("flood-mask time label differs from interval end"));
            }
            Ok(TimeInterval {
                start: local(start)?,
                end: local(end)?,
            })
        })
        .collect::<Result<_, StoreError>>()?;
    Ok(IntervalAxis {
        time_zone: time_zone.into(),
        bounds,
    })
}

fn check_forecast_reference(
    dataset: &Dataset,
    metadata: &InundationMetadata,
) -> Result<(), StoreError> {
    use chrono::TimeZone;

    if metadata.historical_count == metadata.timeline.bounds.len() {
        if dataset.contains("forecast_reference_time") {
            return Err(schema(
                "historical mask must not invent a forecast reference",
            ));
        }
        return Ok(());
    }

    let time = checked_array(dataset, "forecast_reference_time", DataType::I64, &[])?;
    if time.attributes["units"].as_str() != Some(TIME_UNITS)
        || time.attributes["calendar"].as_str() != Some(CALENDAR)
        || time.attributes["standard_name"].as_str() != Some("forecast_reference_time")
    {
        return Err(schema("invalid flood-mask forecast reference metadata"));
    }
    let values = time.handle.read_numeric_as::<i64>()?;
    let [reference] = values.as_slice() else {
        return Err(schema("invalid forecast reference size"));
    };
    let zone: chrono_tz::Tz = metadata.timeline.time_zone.parse().map_err(format_error)?;
    let expected = zone
        .from_local_datetime(&metadata.timeline.bounds[metadata.historical_count - 1].end)
        .single()
        .ok_or_else(|| schema("invalid forecast reference local time"))?
        .timestamp();
    if *reference != expected {
        return Err(schema(
            "flood-mask forecast reference differs from the last historical interval",
        ));
    }
    Ok(())
}

fn checked_array(
    dataset: &Dataset,
    name: &str,
    kind: DataType,
    shape: &[(&str, usize)],
) -> Result<Array, StoreError> {
    let array = dataset.array(name)?;
    if array.data_type != kind
        || array
            .dimensions
            .iter()
            .map(|d| (d.name.as_str(), d.size))
            .ne(shape.iter().copied())
    {
        return Err(schema(format!("invalid {name} type or dimensions")));
    }
    Ok(array)
}

fn schema(message: impl Into<String>) -> StoreError {
    StoreError::Schema(message.into())
}

fn format_error(error: impl std::fmt::Display) -> StoreError {
    StoreError::Format(error.to_string())
}

fn path_str(path: &Path) -> Result<&str, StoreError> {
    path.to_str()
        .ok_or_else(|| StoreError::InvalidPath(format!("path is not UTF-8: {}", path.display())))
}
