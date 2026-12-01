use super::input::metadata_fields;
use super::output::read_stream_bytes;
use super::{EnginePlan, GeometryFile};
use crate::store::{FloodSource, ResultSeries, TimeInterval};
use chrono::{Duration, NaiveDate, NaiveDateTime};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

fn read(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|error| format!("{}: {error}", path.display()))
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn start_time(year: &str, month: &str, day: &str, hour: &str) -> Option<NaiveDateTime> {
    NaiveDate::from_ymd_opt(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?)?
        .and_hms_opt(hour.parse().ok()?, 0, 0)
}

fn match_hours(mut end: NaiveDateTime, bounds: &[TimeInterval]) -> Result<(), String> {
    for interval in bounds {
        let start = end
            .checked_sub_signed(Duration::hours(1))
            .ok_or("engine time overflow")?;
        if interval.start != start || interval.end != end {
            return Err(format!(
                "engine interval ending {end} differs from flood source timeline"
            ));
        }
        end = end
            .checked_add_signed(Duration::hours(1))
            .ok_or("engine time overflow")?;
    }
    Ok(())
}

fn check_timing(plan: &EnginePlan, simulation: &ResultSeries) -> Result<(), String> {
    let bounds = &simulation.timeline.bounds;
    if simulation.timeline.time_zone != plan.time_zone || bounds.is_empty() {
        return Err("engine timezone or simulation interval differs from flood source".into());
    }
    let par = read(&plan.input.join(&plan.definition.controls))?;
    let fields = metadata_fields(&par, &[b"DIA", b"MES", b"ANO", b"HORA"])?;
    let [day, month, year, hour] = fields[..] else {
        return Err("invalid simulation start".into());
    };
    let start = start_time(year, month, day, hour).ok_or("invalid simulation start")?;
    let fields = metadata_fields(&par, &[b"NT", b"DT"])?;
    let [count, step] = fields[..] else {
        return Err("invalid simulation count or step".into());
    };
    if count.parse::<usize>().ok() != Some(bounds.len()) || step.parse::<f32>().ok() != Some(3600.0)
    {
        return Err("engine count or step differs from flood source timeline".into());
    }
    match_hours(start, bounds)
}

fn read_z0(bytes: &[u8], mini_ids: &[i64]) -> Result<Vec<f64>, String> {
    let mut lines = bytes.split(|byte| *byte == b'\n');
    let header = lines.next().unwrap_or_default();
    let header = std::str::from_utf8(header).map_err(|error| error.to_string())?;
    if !header
        .split_ascii_whitespace()
        .eq(["Minibacia", "Z0(m)", "Zfp(m)", "Areafp(km2)"])
    {
        return Err("invalid COTA_AREA.FLP header".into());
    }
    let mut current = None;
    let mut z0s = Vec::with_capacity(mini_ids.len());
    for line in lines {
        let line = std::str::from_utf8(line).map_err(|error| error.to_string())?;
        let mut fields = line.split_ascii_whitespace();
        let Some(mini) = fields.next() else { continue };
        let mini = mini
            .parse::<i64>()
            .map_err(|_| "invalid COTA_AREA.FLP MINI")?;
        let z0 = fields
            .next()
            .and_then(|token| token.parse::<f64>().ok())
            .filter(|value| value.is_finite())
            .ok_or("invalid COTA_AREA.FLP Z0")?;
        if fields.count() != 2 {
            return Err("invalid COTA_AREA.FLP row".into());
        }
        if current == Some(mini) {
            if z0s.last() != Some(&z0) {
                return Err(format!("COTA_AREA.FLP Z0 changes for MINI {mini}"));
            }
        } else {
            if mini_ids.get(z0s.len()) != Some(&mini) {
                return Err(format!("COTA_AREA.FLP order disagrees at MINI {mini}"));
            }
            z0s.push(z0);
            current = Some(mini);
        }
    }
    if z0s.len() != mini_ids.len() {
        return Err("COTA_AREA.FLP MINI count mismatch".into());
    }
    Ok(z0s)
}

fn read_hand(plan: &EnginePlan, rows: usize, minis: usize) -> Result<(Vec<f32>, String), String> {
    let samples = rows
        .checked_mul(minis)
        .ok_or("flood stream length overflow")?;
    let path = plan.output.join(&plan.definition.depth);
    let bytes = read_stream_bytes(&path, samples)?;
    let depth: Vec<_> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|bytes| f32::from_le_bytes(*bytes))
        .collect();
    if let Some(index) = depth
        .iter()
        .position(|value| !value.is_finite() || *value < 0.0)
    {
        return Err(format!(
            "{}: invalid depth at row {}, MINI column {}",
            path.display(),
            index / minis + 1,
            index % minis + 1
        ));
    }
    Ok((depth, sha256(&bytes)))
}

fn check_levels(
    depth: &[f32],
    levels: &[f64],
    bed: &[f32],
    timeline: &[TimeInterval],
    mini_ids: &[i64],
) -> Result<(), String> {
    if bed.is_empty()
        || bed.len() != mini_ids.len()
        || timeline.len().checked_mul(bed.len()) != Some(depth.len())
        || levels.len() != depth.len()
    {
        return Err("HANDTUDO depth and raw YTUDO have different shapes".into());
    }
    for (time, (depth_row, level_row)) in depth
        .chunks_exact(bed.len())
        .zip(levels.chunks_exact(bed.len()))
        .enumerate()
    {
        for (mini, (&depth, (&level, &bed))) in
            depth_row.iter().zip(level_row.iter().zip(bed)).enumerate()
        {
            let expected = (level as f32 - bed).max(0.0);
            if !bed.is_finite() || !level.is_finite() || depth != expected {
                return Err(format!(
                    "HANDTUDO disagrees with raw YTUDO at {} for MINI {}",
                    timeline[time].end, mini_ids[mini]
                ));
            }
        }
    }
    Ok(())
}

pub(crate) fn capture_flood_source(
    plan: &EnginePlan,
    scenario: &str,
    simulation: &ResultSeries,
    historical_count: usize,
) -> Result<FloodSource, String> {
    let mini_ids = &simulation.basins.mini_ids;
    let (depth_m, hand_sha256) = read_hand(plan, simulation.timeline.bounds.len(), mini_ids.len())?;
    check_timing(plan, simulation)?;
    let cell_path = plan.input.join(&plan.definition.geometry);
    let cell = read(&cell_path)?;
    let cell_sha256 = sha256(&cell);
    let cells =
        GeometryFile::parse(cell).map_err(|error| format!("{}: {error}", cell_path.display()))?;
    if !cells
        .rows()
        .iter()
        .map(|row| row.mini as i64)
        .eq(mini_ids.iter().copied())
    {
        return Err("engine geometry MINI order disagrees with simulation".into());
    }
    let channel_depth_m = cells.rows().iter().map(|row| row.depth as f32).collect();
    let cota = read(&plan.input.join(&plan.definition.floodplain))?;
    let cota_sha256 = sha256(&cota);
    let z0 = read_z0(&cota, mini_ids)?;
    let bed: Vec<_> = z0
        .iter()
        .zip(cells.rows())
        .map(|(z0, row)| (z0 - row.depth) as f32)
        .collect();
    check_levels(
        &depth_m,
        &simulation.raw_level_m,
        &bed,
        &simulation.timeline.bounds,
        mini_ids,
    )?;
    let mut provenance = simulation.provenance.clone();
    let processing = provenance
        .processing
        .as_object_mut()
        .ok_or("invalid flood source provenance")?;
    let mut source = serde_json::Map::new();
    for (key, value) in [
        ("scenario", scenario),
        ("depth_datum", "model_channel_bed"),
        (
            "bed_elevation",
            "floodplain Z0 minus geometry channel depth (float32)",
        ),
        ("handtudo_sha256", &hand_sha256),
        ("cell_hig_sha256", &cell_sha256),
        ("cota_area_flp_sha256", &cota_sha256),
    ] {
        source.insert(key.into(), value.into());
    }
    processing.insert("flood_source".into(), source.into());
    Ok(FloodSource {
        timeline: simulation.timeline.clone(),
        mini_ids: mini_ids.clone(),
        depth_m,
        channel_depth_m,
        historical_count,
        provenance,
    })
}

#[cfg(test)]
mod tests {
    use super::{check_levels, match_hours, read_z0, start_time};
    use crate::store::TimeInterval;
    use chrono::Duration;

    #[test]
    fn distinguishes_mini_order_and_conflicting_z0() {
        let cota = b" Minibacia Z0(m) Zfp(m) Areafp(km2)\r\n1 1122 1123 .91\r\n1 1122 1124 1.02\r\n2 10 11 1.00\r\n";
        assert_eq!(read_z0(cota, &[1, 2]).unwrap(), [1122.0, 10.0]);
        assert!(read_z0(cota, &[2, 1]).unwrap_err().contains("order"));
        assert!(read_z0(cota, &[1, 2, 3]).unwrap_err().contains("count"));
        let conflicting = b"Minibacia Z0(m) Zfp(m) Areafp(km2)\n1 10 11 1\n1 11 12 2\n";
        assert!(read_z0(conflicting, &[1]).unwrap_err().contains("changes"));
    }

    #[test]
    fn validates_canonical_hour_positions_and_signed_level_difference() {
        let hour = Duration::hours(1);
        let start = start_time("2026", "7", "20", "0").unwrap();
        let mut bounds = [
            TimeInterval {
                start,
                end: start + hour,
            },
            TimeInterval {
                start: start + hour,
                end: start + hour * 2,
            },
        ];
        match_hours(start + hour, &bounds).unwrap();
        check_levels(&[0.0, 2.5], &[1.0, 4.5], &[2.0], &bounds, &[4]).unwrap();
        assert!(
            check_levels(&[0.0, 2.49], &[1.0, 4.5], &[2.0], &bounds, &[4])
                .unwrap_err()
                .contains("2026-07-20 02:00:00 for MINI 4")
        );
        bounds[1].start += hour;
        bounds[1].end += hour;
        assert!(match_hours(start + hour, &bounds).is_err());
    }
}
