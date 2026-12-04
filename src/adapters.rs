use chrono::{DateTime, NaiveDateTime, TimeZone, Timelike, Utc};
use chrono_tz::Tz;

mod chua;
mod references;
pub use self::references::{
    ParsedReferences, ReferenceRow, normalize_station_code, read_reference_csvs,
};
mod ana;
mod forecast;
mod provider_http;

pub(crate) use self::ana::{
    AnaAggregation, AnaReading, AnaStation, AnaVariable, aggregate_ana, ana_station_code,
    native_ana, read_ana_csv, read_ana_inventory,
};
pub(crate) use self::provider_http::{
    ProviderClient, ProviderError, SourceClient, cycle_hours, forecast_leads,
};

pub use self::forecast::{
    ForecastMessageEvidence, NormalizationError, NormalizationRequest, NormalizedForecast,
    normalize_saved_forecast,
};

pub(crate) use self::forecast::normalize_native_forecast;

mod bndmet;
pub(crate) use self::bndmet::{
    BndmetProduct, hourly_bndmet_rain, hourly_bndmet_wind, native_bndmet,
};
mod ons;
pub(crate) use self::ons::native_ons;
mod imerg;
pub(crate) use self::imerg::{NormalizedImerg, normalize_native_imerg};

fn local_hour(at: DateTime<Utc>, zone: Tz) -> Result<NaiveDateTime, String> {
    let local = at.with_timezone(&zone).naive_local();
    if local.minute() != 0
        || local.second() != 0
        || local.nanosecond() != 0
        || zone.from_local_datetime(&local).single().is_none()
    {
        return Err(format!(
            "{at} does not have an unambiguous hour label in {zone}"
        ));
    }
    Ok(local)
}

const OBSERVATION_CSV_HEADER: [&str; 5] = [
    "provider_code",
    "station_code",
    "observed_at",
    "variable_code",
    "value",
];
