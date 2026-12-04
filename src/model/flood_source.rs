use super::{EnginePlan, configuration::Configuration, output::read_stream_bytes};
use crate::store::{FloodSource, ResultSeries};
use sha2::{Digest, Sha256};
use std::fs;

/// flooded_level.bin is signed HAND-relative stage, not clipped bed depth.
pub(crate) fn capture_flood_source(
    plan: &EnginePlan,
    scenario: &str,
    simulation: &ResultSeries,
    historical_count: usize,
) -> Result<FloodSource, String> {
    let cfg = Configuration::read(&plan.input.join(&plan.definition.controls))?;
    if cfg.routing.routing_mode != 1 {
        return Err("HAND-relative levels require inertial routing".into());
    }
    let count = simulation.basins.mini_ids.len();
    if simulation.timeline.bounds.is_empty()
        || cfg.start()? != simulation.timeline.bounds[0].start
        || cfg.end()? != simulation.timeline.bounds.last().unwrap().start
        || simulation.timeline.time_zone != plan.time_zone
    {
        return Err("flood source and simulation timing differ".into());
    }
    let bytes = read_stream_bytes(
        &plan.output.join(&plan.definition.depth),
        simulation.raw_level_m.len(),
    )?;
    let hand_relative_level_m: Vec<f32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    if hand_relative_level_m.iter().any(|v| !v.is_finite()) {
        return Err("nonfinite HAND-relative engine level".into());
    }
    let geometry = fs::read_to_string(plan.input.join(&plan.definition.geometry))
        .map_err(|e| e.to_string())?;
    let channel_depth_m: Vec<f32> = geometry
        .lines()
        .skip(1)
        .filter(|s| !s.trim().is_empty())
        .map(|s| {
            s.split_whitespace()
                .nth(15)
                .ok_or("missing bankfull depth")?
                .parse::<f32>()
                .map_err(|_| "invalid bankfull depth")
        })
        .collect::<Result<_, _>>()?;
    let stage =
        fs::read(plan.input.join(&plan.definition.flood_stage)).map_err(|e| e.to_string())?;
    if stage.len() != count.checked_mul(4).ok_or("flood stage length overflow")?
        || channel_depth_m.len() != count
    {
        return Err("flood stage geometry mismatch".into());
    }
    // stage_table(1) is bottom elevation minus bankfull depth. The two engine
    // output paths round at different points; raw level has lost the f64 residue.
    let bottom: Vec<f64> = stage
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f64::from(i32::from_le_bytes(*b)))
        .collect();
    for (i, (&hand, &level)) in hand_relative_level_m
        .iter()
        .zip(&simulation.raw_level_m)
        .enumerate()
    {
        let expected = level - bottom[i % count];
        let tolerance = 4.0
            * f64::from(f32::EPSILON)
            * (level.abs() + bottom[i % count].abs() + f64::from(channel_depth_m[i % count]) + 1.0);
        if (f64::from(hand) - expected).abs() > tolerance {
            return Err(format!(
                "HAND-relative flooded_level.bin disagrees with level.bin at row {}, catchment {}",
                i / count + 1,
                i % count + 1
            ));
        }
    }
    let mut provenance = simulation.provenance.clone();
    let mut detail = serde_json::Map::new();
    detail.insert("scenario".into(), scenario.into());
    detail.insert("datum".into(), "HAND_relative_signed".into());
    detail.insert("engine_stream".into(), "flooded_level.bin".into());
    detail.insert(
        "stream_sha256".into(),
        format!("{:x}", Sha256::digest(&bytes)).into(),
    );
    provenance
        .processing
        .as_object_mut()
        .ok_or("invalid flood provenance")?
        .insert("flood_source".into(), detail.into());
    Ok(FloodSource {
        timeline: simulation.timeline.clone(),
        mini_ids: simulation.basins.mini_ids.clone(),
        hand_relative_level_m,
        channel_depth_m,
        historical_count,
        provenance,
    })
}
