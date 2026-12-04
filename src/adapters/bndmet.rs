use super::chua::Readings;
use super::local_hour;
use crate::store::{WindSample, WindVector};
#[cfg(test)]
use chrono::NaiveDate;
use chrono::NaiveDateTime;
#[cfg(test)]
use chrono_tz::America::Sao_Paulo;
use chrono_tz::Tz;
#[derive(Clone, Copy)]
pub(crate) enum BndmetProduct {
    Rain,
    Speed,
    Direction,
}
impl BndmetProduct {
    pub(crate) fn code(self) -> &'static str {
        self.native().code()
    }
    pub(crate) fn variable(self) -> &'static str {
        self.native().variable()
    }
    fn native(self) -> chua::acquisition::providers::inmet::bndmet::BndmetProduct {
        use chua::acquisition::providers::inmet::bndmet::BndmetProduct as Native;
        match self {
            Self::Rain => Native::Rain,
            Self::Speed => Native::Speed,
            Self::Direction => Native::Direction,
        }
    }
}
#[cfg(test)]
pub(crate) fn parse_bndmet(
    bytes: &[u8],
    station: &str,
    product: BndmetProduct,
    start: NaiveDate,
    end: NaiveDate,
) -> Result<Readings, String> {
    let range = chua::acquisition::DateRange::new(start, end).map_err(|e| e.to_string())?;
    let zone = Sao_Paulo
        .name()
        .parse::<chua::store::Timezone>()
        .map_err(|e| e.to_string())?;
    let batches = chua::acquisition::providers::inmet::bndmet::parse_with_timezone_default(
        bytes,
        station,
        product.native(),
        range,
        Some(&zone),
    )
    .map_err(|e| e.to_string())?;
    native_bndmet(&batches, station, product)
}
pub(crate) fn native_bndmet(
    batches: &[chua::acquisition::Batch],
    station: &str,
    product: BndmetProduct,
) -> Result<Readings, String> {
    let units = match product {
        BndmetProduct::Rain => "mm",
        BndmetProduct::Speed => "m/s",
        BndmetProduct::Direction => "degree",
    };
    let readings = super::chua::rows(
        batches,
        "inmet",
        station,
        "bndmet",
        product.variable(),
        units,
    )?;
    if readings
        .values()
        .flatten()
        .any(|v| *v < 0. || matches!(product, BndmetProduct::Direction) && *v > 360.)
    {
        return Err("invalid BNDMET measurement range".into());
    }
    Ok(readings)
}
pub(crate) fn hourly_bndmet_rain(
    readings: Readings,
    zone: Tz,
) -> Result<Vec<(NaiveDateTime, Option<f64>)>, String> {
    super::chua::hourly(readings, zone, chua::analysis::TemporalMethod::Sum)
}
pub(crate) fn hourly_bndmet_wind(
    station: &str,
    speed: &Readings,
    direction: &Readings,
    zone: Tz,
) -> Result<Vec<WindSample>, String> {
    let hours: std::collections::BTreeSet<_> = speed.keys().chain(direction.keys()).collect();
    hours
        .into_iter()
        .map(|at| {
            let wind = speed
                .get(at)
                .copied()
                .flatten()
                .zip(direction.get(at).copied().flatten())
                .map(|(speed_mps, direction_degrees)| WindVector {
                    speed_mps,
                    direction_degrees,
                });
            Ok(WindSample {
                series_id: format!("inmet:{station}"),
                at: local_hour(*at, zone)?,
                wind,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rain_replays_legacy_schema_without_double_counting_or_filling_missing() {
        let day = "2026-11-22".parse().unwrap();
        let raw = br#"{"data":{"data":[["2026-11-22T11:30:00Z",1.25],
            ["2026-11-22T08:30:00",1.25],{"timestamp":"2026-11-22T09:00:00-03:00","chuva":"0"},
            ["22/11/2026 10:00","-"]]}}"#;
        let readings = parse_bndmet(raw, "A801", BndmetProduct::Rain, day, day).unwrap();
        let result = hourly_bndmet_rain(readings, Sao_Paulo).unwrap();
        assert_eq!(
            result,
            [
                ("2026-11-22T09:00:00".parse().unwrap(), Some(1.25)),
                ("2026-11-22T10:00:00".parse().unwrap(), None)
            ]
        );
        assert!(
            parse_bndmet(
                br#"{"message":"denied"}"#,
                "A801",
                BndmetProduct::Rain,
                day,
                day
            )
            .is_err()
        );
    }

    #[test]
    fn wind_pairs_by_instant_and_keeps_unpaired_values_missing() {
        let day = "2026-11-22".parse().unwrap();
        let speed = parse_bndmet(
            br#"[["2026-11-22T09:00:00",0],["2026-11-22T10:00:00",2]]"#,
            "A801",
            BndmetProduct::Speed,
            day,
            day,
        )
        .unwrap();
        let direction = parse_bndmet(
            br#"{"data":[["2026-11-22T12:00:00Z",360]]}"#,
            "A801",
            BndmetProduct::Direction,
            day,
            day,
        )
        .unwrap();
        let rows = hourly_bndmet_wind("A801", &speed, &direction, Sao_Paulo).unwrap();
        assert_eq!(rows[0].wind.unwrap().speed_mps, 0.0);
        assert_eq!(rows[0].wind.unwrap().direction_degrees, 360.0);
        assert_eq!(rows[1].wind, None);
    }
}
