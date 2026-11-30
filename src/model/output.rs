use crate::store::{BasinForcing, ResultSeries};
use std::fs::File;
use std::io::Read;
use std::path::Path;

pub(super) fn read_stream_bytes(path: &Path, count: usize) -> Result<Vec<u8>, super::ModelError> {
    let incorrect_length = || {
        super::ModelError::MalformedOutput(format!("{}: incorrect stream length", path.display()))
    };
    let io = |error: std::io::Error| super::ModelError::Io(format!("{}: {error}", path.display()));
    let expected = count.checked_mul(4).ok_or_else(incorrect_length)?;
    let mut file = File::open(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            super::ModelError::MissingOutput(format!("{}: {error}", path.display()))
        } else {
            io(error)
        }
    })?;
    let metadata = file.metadata().map_err(io)?;
    if !metadata.is_file() || metadata.len() != expected as u64 {
        return Err(incorrect_length());
    }
    let mut bytes = Vec::new();
    file.by_ref()
        .take((expected as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(io)?;
    if bytes.len() != expected {
        return Err(incorrect_length());
    }
    Ok(bytes)
}

fn read_stream(path: &Path, count: usize) -> Result<Vec<f64>, super::ModelError> {
    read_stream_bytes(path, count)?
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| {
            let value = f64::from(f32::from_le_bytes(*word));
            if value.is_finite() {
                Ok(value)
            } else {
                Err(super::ModelError::Decode(format!(
                    "{}: nonfinite engine value",
                    path.display()
                )))
            }
        })
        .collect()
}

/// Decode a complete ordinary simulation. Forecast interpretation is supplied
/// by the application and never changes which engine streams are read.
pub(crate) fn decode_outputs(
    files: &super::EngineDefinition,
    output: &Path,
    forcing: BasinForcing,
    time_segment: Vec<u8>,
) -> Result<ResultSeries, super::ModelError> {
    forcing
        .validate()
        .map_err(|error| super::ModelError::Decode(error.to_string()))?;
    let count = forcing.values.len();
    let results = ResultSeries {
        flow: read_stream(&output.join(&files.flow), count)?,
        flow_valid: vec![true; count],
        raw_level_m: read_stream(&output.join(&files.level), count)?,
        raw_level_valid: vec![true; count],
        timeline: forcing.timeline,
        basins: forcing.basins,
        time_segment,
        precipitation: forcing.values,
        precipitation_valid: forcing.valid,
        provenance: forcing.provenance,
    };
    results
        .validate()
        .map_err(|error| super::ModelError::Decode(error.to_string()))?;
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::read_stream;

    #[test]
    fn stream_requires_exact_length_and_preserves_finite_float_bits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stream");
        let value = 1.0041_f32;
        std::fs::write(&path, value.to_le_bytes()).unwrap();
        assert_eq!(read_stream(&path, 1).unwrap(), [f64::from(value)]);
        let malformed = matches!(
            read_stream(&path, 2),
            Err(crate::model::ModelError::MalformedOutput(_))
        );
        assert!(malformed);
        std::fs::write(&path, f32::NAN.to_le_bytes()).unwrap();
        let invalid = matches!(
            read_stream(&path, 1),
            Err(crate::model::ModelError::Decode(_))
        );
        assert!(invalid);
        std::fs::remove_file(&path).unwrap();
        let missing = matches!(
            read_stream(&path, 1),
            Err(crate::model::ModelError::MissingOutput(_))
        );
        assert!(missing);
    }
}
