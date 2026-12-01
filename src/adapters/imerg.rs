use std::{collections::BTreeMap, path::Path};

use chrono::{DateTime, TimeDelta, Utc};
use reqwest::Url;
use rust_hdf5::{
    H5Dataset, H5File, LinkClass, StorageLayout, format::messages::datatype::IeeeFormat,
};
use serde::Deserialize;

use crate::store::RegularGridSpec;

const RESOLUTION: f64 = 0.1;

#[derive(Deserialize)]
struct Search {
    feed: Feed,
}

#[derive(Deserialize)]
struct Feed {
    entry: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    producer_granule_id: String,
    time_start: DateTime<Utc>,
    time_end: DateTime<Utc>,
    links: Vec<Link>,
}

#[derive(Deserialize)]
struct Link {
    href: String,
    rel: Option<String>,
    #[serde(default)]
    inherited: bool,
}

pub(crate) struct ImergGranule {
    pub(crate) id: String,
    pub(crate) url: Url,
}

pub(crate) fn imerg_catalog(
    bytes: &[u8],
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> Result<BTreeMap<DateTime<Utc>, ImergGranule>, String> {
    let search: Search = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let halfway = TimeDelta::minutes(30);
    let mut granules = BTreeMap::new();
    for entry in search.feed.entry {
        if !(start..end).contains(&entry.time_start) {
            continue;
        }
        let id = entry.producer_granule_id;
        if !id.starts_with("3B-HHR-E.MS.MRG.3IMERG.")
            || !id.ends_with(".HDF5")
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        {
            return Err(format!("invalid IMERG Early granule ID {id}"));
        }
        let duration = entry.time_end - entry.time_start;
        if duration < halfway - TimeDelta::seconds(1)
            || duration > halfway
            || (entry.time_start - start).num_milliseconds() % halfway.num_milliseconds() != 0
        {
            return Err(format!("invalid IMERG half-hour interval for {id}"));
        }
        let url = entry
            .links
            .iter()
            .filter(|link| {
                !link.inherited
                    && link
                        .rel
                        .as_deref()
                        .is_some_and(|rel| rel.ends_with("/data#"))
            })
            .filter_map(|link| Url::parse(&link.href).ok())
            .find(|url| {
                url.scheme() == "https"
                    && url.host_str() == Some("data.gesdisc.earthdata.nasa.gov")
                    && url.port().is_none()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none()
                    && url.path().starts_with("/data/GPM_L3/GPM_3IMERGHHE.07/")
                    && url.path_segments().and_then(Iterator::last) == Some(id.as_str())
            })
            .ok_or_else(|| format!("no GES DISC download link for {id}"))?;
        if granules
            .insert(entry.time_start, ImergGranule { id, url })
            .is_some()
        {
            return Err(format!(
                "multiple IMERG Early granules at {}",
                entry.time_start
            ));
        }
    }
    let mut at = start;
    while at < end {
        if !granules.contains_key(&at) {
            return Err(format!("IMERG Early has no granule at {at}"));
        }
        at += halfway;
    }
    Ok(granules)
}

fn coordinate(
    array: &H5Dataset,
    name: &str,
    origin: f64,
    max_size: usize,
) -> Result<Vec<f64>, String> {
    if array.shape() != [max_size] {
        return Err(format!(
            "expected {max_size} native IMERG {name} coordinates"
        ));
    }
    require_local_data(array)?;
    if !matches!(
        array.datatype().map_err(|e| e.to_string())?.ieee_format(),
        Some(IeeeFormat::Binary32 | IeeeFormat::Binary64)
    ) {
        return Err("expected floating-point IMERG coordinates".into());
    }
    let values = array.read_numeric_as::<f64>().map_err(|e| e.to_string())?;
    let native: Vec<_> = (0..max_size)
        .map(|i| origin + i as f64 * RESOLUTION)
        .collect();
    if values.len() != max_size
        || values
            .iter()
            .zip(&native)
            .any(|(raw, expected)| !raw.is_finite() || (raw - expected).abs() > 0.00002)
    {
        return Err(format!("unexpected IMERG {name} coordinate grid"));
    }
    Ok(native)
}

fn crop(axis: &[f64], lower: f64, upper: f64) -> std::ops::Range<usize> {
    let margin = RESOLUTION / 2.0;
    axis.partition_point(|&v| v + margin <= lower + 1e-10)
        ..axis.partition_point(|&v| v - margin < upper - 1e-10)
}

pub(crate) struct ImergField {
    pub(crate) grid: RegularGridSpec,
    rates: Vec<Option<f64>>,
}

pub(crate) fn read_imerg_granule(path: &Path, bbox: [f64; 4]) -> Result<ImergField, String> {
    let file = H5File::open(path).map_err(|e| e.to_string())?;
    if file
        .root_group()
        .link_class("Grid")
        .map_err(|e| e.to_string())?
        != LinkClass::Hard
    {
        return Err("IMERG Grid must be stored in the granule".into());
    }
    let group = file.root_group().group("Grid").map_err(|e| e.to_string())?;
    let [west, south, east, north] = bbox;
    let dataset = |name: &str| {
        if group.link_class(name).map_err(|e| e.to_string())? != LinkClass::Hard {
            return Err(format!("IMERG {name} must be stored in the granule"));
        }
        file.dataset(&format!("/Grid/{name}"))
            .map_err(|e| e.to_string())
    };
    let latitudes = coordinate(&dataset("lat")?, "latitude", -89.95, 1800)?;
    let longitudes = coordinate(&dataset("lon")?, "longitude", -179.95, 3600)?;
    let field = dataset("precipitation")?;
    require_local_data(&field)?;
    if field.shape() != [1, longitudes.len(), latitudes.len()]
        || field.datatype().map_err(|e| e.to_string())?.ieee_format() != Some(IeeeFormat::Binary32)
    {
        return Err("expected native IMERG float32 precipitation (time, lon, lat)".into());
    }
    let attrs = field.attr_names().map_err(|e| e.to_string())?;
    let has_attr = |name: &str| attrs.iter().any(|value| value == name);
    let units = if has_attr("Units") { "Units" } else { "units" };
    let units = field
        .attr(units)
        .and_then(|a| a.read_string())
        .map_err(|e| e.to_string())?;
    if !matches!(
        units.trim().to_ascii_lowercase().as_str(),
        "mm/hr" | "mm/hour" | "mm h-1" | "mm / hr"
    ) {
        return Err("expected IMERG precipitation rate units (mm/hr)".into());
    }
    let fill = if has_attr("_FillValue") {
        let attr = field.attr("_FillValue").map_err(|e| e.to_string())?;
        if attr.datatype().map_err(|e| e.to_string())?.ieee_format() != Some(IeeeFormat::Binary32) {
            return Err("expected a float32 IMERG _FillValue".into());
        }
        let values = attr.read_numeric_as::<f32>().map_err(|e| e.to_string())?;
        let [fill] = values.as_slice() else {
            return Err("invalid IMERG _FillValue length".into());
        };
        Some(*fill)
    } else {
        None
    };
    if has_attr("scale_factor") || has_attr("add_offset") {
        return Err("unexpected packed IMERG precipitation rates".into());
    }
    let y_indices = crop(&latitudes, south, north);
    let x_indices = crop(&longitudes, west, east);
    let dy = y_indices.len();
    let dx = x_indices.len();
    if dx == 0 || dy == 0 {
        return Err("empty IMERG coordinate crop".into());
    }
    let buffer = field
        .read_numeric_slice_as::<f32>(&[0, x_indices.start, y_indices.start], &[1, dx, dy])
        .map_err(|e| e.to_string())?;
    if buffer.len() != dx * dy {
        return Err("invalid IMERG precipitation payload length".into());
    }
    let rates = (0..dy)
        .flat_map(|iy| {
            let buffer = &buffer;
            (0..dx).map(move |ix| {
                let raw = buffer[ix * dy + iy];
                (raw.is_finite() && raw >= 0.0 && Some(raw) != fill).then_some(f64::from(raw))
            })
        })
        .collect();
    let latitudes = latitudes[y_indices].to_vec();
    let longitudes = longitudes[x_indices].to_vec();
    let margin = RESOLUTION / 2.0;
    let grid = RegularGridSpec {
        requested_bbox: bbox,
        resolution_degrees: RESOLUTION,
        effective_bbox: [
            longitudes.first().ok_or("empty IMERG longitude crop")? - margin,
            latitudes.first().ok_or("empty IMERG latitude crop")? - margin,
            longitudes.last().ok_or("empty IMERG longitude crop")? + margin,
            latitudes.last().ok_or("empty IMERG latitude crop")? + margin,
        ],
        latitudes,
        longitudes,
    };
    grid.validate().map_err(|e| e.to_string())?;
    Ok(ImergField { grid, rates })
}

fn require_local_data(array: &H5Dataset) -> Result<(), String> {
    if array.storage_layout().map_err(|e| e.to_string())? == StorageLayout::Virtual
        || !array
            .external_files()
            .map_err(|e| e.to_string())?
            .is_empty()
    {
        return Err("IMERG data must be stored in the granule".into());
    }
    Ok(())
}

pub(crate) fn imerg_hour_depth(
    first: &ImergField,
    second: &ImergField,
) -> Result<impl Iterator<Item = Option<f64>>, String> {
    if first.grid != second.grid {
        return Err("IMERG half-hour grids disagree".into());
    }
    Ok(first
        .rates
        .iter()
        .copied()
        .zip(second.rates.iter().copied())
        .map(|(a, b)| a.zip(b).map(|(a, b)| a * 0.5 + b * 0.5)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Map, Value};

    #[test]
    fn discovery_requires_both_halves_and_a_trusted_data_link() {
        let start: DateTime<Utc> = "2026-11-22T00:00:00Z".parse().unwrap();
        let end = start + TimeDelta::hours(1);
        let entry = |minute, end_minute, offset| {
            let id = format!(
                "3B-HHR-E.MS.MRG.3IMERG.20261122-S00{minute}00-E00{end_minute}59.{offset}.V07C.HDF5"
            );
            let link = |href: String| {
                BTreeMap::from([
                    (
                        "rel",
                        String::from("http://esipfed.org/ns/fedsearch/1.1/data#"),
                    ),
                    ("href", href),
                ])
            };
            let links = [
                link(format!("https://example.org/{id}")),
                link(format!(
                    "https://data.gesdisc.earthdata.nasa.gov/data/GPM_L3/GPM_3IMERGHHE.07/2026/326/{id}"
                )),
            ];
            Value::Object(Map::from_iter([
                ("producer_granule_id".into(), Value::from(id)),
                (
                    "time_start".into(),
                    Value::from(format!("2026-11-22T00:{minute}:00.000Z")),
                ),
                (
                    "time_end".into(),
                    Value::from(format!("2026-11-22T00:{end_minute}:59.999Z")),
                ),
                ("links".into(), serde_json::to_value(links).unwrap()),
            ]))
        };
        let first = entry("00", "29", "0000");
        let second = entry("30", "59", "0030");
        let catalog = |entries| {
            serde_json::to_vec(&BTreeMap::from([(
                "feed",
                BTreeMap::from([("entry", entries)]),
            )]))
            .unwrap()
        };
        let granules =
            imerg_catalog(&catalog(vec![second.clone(), first.clone()]), start, end).unwrap();
        assert_eq!(
            granules[&start].url.host_str(),
            Some("data.gesdisc.earthdata.nasa.gov")
        );
        let partial = catalog(vec![first.clone()]);
        assert!(imerg_catalog(&partial, start, end).is_err());
        let mut untrusted = first;
        untrusted["links"].as_array_mut().unwrap().pop();
        let unexpected_host = catalog(vec![untrusted, second]);
        assert!(imerg_catalog(&unexpected_host, start, end).is_err());
    }

    fn native_imerg(path: &Path, cells: [f32; 4]) {
        let file = H5File::create(path).unwrap();
        let group = file.create_group("Grid").unwrap();
        for (name, size, origin) in [("lon", 3600, -179.95), ("lat", 1800, -89.95)] {
            let values = (0..size)
                .map(|i| (origin + i as f64 * 0.1) as f32)
                .collect::<Vec<_>>();
            group
                .new_dataset::<f32>()
                .shape([size])
                .create(name)
                .unwrap()
                .write_raw(&values)
                .unwrap();
        }
        let rates = group
            .new_dataset::<f32>()
            .shape([1, 3600, 1800])
            .chunk(&[1, 64, 64])
            .deflate(1)
            .create("precipitation")
            .unwrap();
        rates
            .new_attr::<u8>()
            .create("Units")
            .unwrap()
            .write_string("mm/hr")
            .unwrap();
        rates
            .new_attr::<f32>()
            .create("_FillValue")
            .unwrap()
            .write_numeric(&-9999.9_f32)
            .unwrap();
        rates
            .write_slice(
                &[0, 0, 0],
                &[1, 2, 2],
                &[cells[0], cells[2], cells[1], cells[3]],
            )
            .unwrap();
        file.close().unwrap();
    }

    #[test]
    fn native_grid_crop_transposes_and_requires_two_valid_rates() {
        let bbox = [-180.0, -90.0, -179.8, -89.8];
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.HDF5");
        let second = dir.path().join("second.HDF5");
        native_imerg(&first, [0.0, 4.0, -9999.9, 16.0]);
        native_imerg(&second, [0.0, 8.0, 32.0, -9999.9]);
        let first = read_imerg_granule(&first, bbox).unwrap();
        let second = read_imerg_granule(&second, bbox).unwrap();
        assert_eq!(first.grid.latitudes.len(), 2);
        assert_eq!(first.grid.longitudes.len(), 2);
        assert_eq!(first.rates, [Some(0.0), Some(4.0), None, Some(16.0)]);
        assert_eq!(
            imerg_hour_depth(&first, &second)
                .unwrap()
                .collect::<Vec<_>>(),
            [Some(0.0), Some(6.0), None, None]
        );
    }
}
