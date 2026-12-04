//! Operational request selection around Chua's provider-owned intake.
use crate::store::ForecastProvider;
use chrono::NaiveDate;
#[cfg(test)]
use chua::acquisition::ProviderEndpoints;
use chua::acquisition::{
    DateRange, NativeClient, NativeOptions, NativeSource, Request, Source, StreamFailure,
};
use std::{path::Path, time::Duration};

#[derive(Debug)]
pub(crate) enum ProviderError {
    Unavailable(String),
    Invalid(String),
    Cancelled(String),
    Local(String),
    Sink(String),
}
impl std::fmt::Display for ProviderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::Unavailable(s)
        | Self::Invalid(s)
        | Self::Cancelled(s)
        | Self::Local(s)
        | Self::Sink(s)) = self;
        f.write_str(s)
    }
}
impl From<chua::acquisition::StreamError> for ProviderError {
    fn from(e: chua::acquisition::StreamError) -> Self {
        match e.kind {
            StreamFailure::Unavailable => Self::Unavailable(e.message),
            StreamFailure::Cancelled => Self::Cancelled(e.message),
            StreamFailure::Local => Self::Local(e.message),
            StreamFailure::Sink => Self::Sink(e.message),
            StreamFailure::Invalid | StreamFailure::Authentication => Self::Invalid(e.message),
        }
    }
}
pub(crate) fn cycle_hours(provider: ForecastProvider) -> i64 {
    match provider {
        ForecastProvider::Ecmwf => 12,
        ForecastProvider::Noaa => 6,
    }
}
pub(crate) fn forecast_leads(provider: ForecastProvider) -> Vec<i64> {
    match provider {
        ForecastProvider::Ecmwf => chua::acquisition::providers::ecmwf::ifs::forecast_leads(),
        ForecastProvider::Noaa => chua::acquisition::providers::noaa::gfs::forecast_leads(),
    }
}

pub(crate) struct ProviderClient {
    #[cfg(test)]
    endpoints: ProviderEndpoints,
    inner: NativeClient,
}
impl ProviderClient {
    pub(crate) fn new() -> Result<Self, ProviderError> {
        Ok(Self {
            #[cfg(test)]
            endpoints: Default::default(),
            inner: NativeClient::default(),
        })
    }
    #[cfg(test)]
    pub(crate) fn test_ecmwf(mut self, endpoint: String) -> Self {
        self.endpoints.ecmwf = endpoint;
        self.inner = NativeClient::new(self.endpoints.clone());
        self
    }
    #[cfg(test)]
    pub(crate) fn test_ana(mut self, endpoint: String) -> Self {
        self.endpoints.ana = endpoint;
        self.inner = NativeClient::new(self.endpoints.clone());
        self
    }
    pub(crate) fn ana(
        &self,
        station: &str,
        start: NaiveDate,
        end: NaiveDate,
        timeout: Duration,
        scratch: &Path,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<NativeSource, ProviderError> {
        let mut request = Request::new(
            Source::AnaXml,
            DateRange::new(start, end).map_err(|e| ProviderError::Invalid(e.to_string()))?,
        );
        request.stations = vec![station.into()];
        request.source_timezone = Some(
            chrono_tz::America::Sao_Paulo
                .name()
                .parse::<chua::store::Timezone>()
                .map_err(|e| ProviderError::Invalid(e.to_string()))?,
        );
        let mut source = None;
        self.inner.fetch(
            &request,
            &NativeOptions {
                timeout,
                source_timezone_is_default: true,
                ana_invalid_measurements_as_missing: true,
                cancelled: Some(cancelled),
                ..Default::default()
            },
            scratch,
            |unit| {
                source = Some(unit);
                Ok(())
            },
        )?;
        source.ok_or_else(|| ProviderError::Invalid("ANA returned no source unit".into()))
    }
    pub(crate) fn forecast(
        &self,
        selection: &super::NormalizationRequest,
        leads: Vec<i64>,
        scratch: &Path,
        cancelled: &dyn Fn() -> bool,
        progress: &dyn Fn(i64, usize, usize),
    ) -> Result<Vec<NativeSource>, ProviderError> {
        let provider = selection.provider;
        let cycle = selection.cycle_utc;
        let last = leads
            .iter()
            .max()
            .copied()
            .ok_or_else(|| ProviderError::Invalid("empty forecast lead schedule".into()))?;
        let mut request = Request::new(
            match provider {
                ForecastProvider::Ecmwf => Source::Ecmwf,
                ForecastProvider::Noaa => Source::Noaa,
            },
            DateRange::new(
                cycle.date_naive(),
                (cycle + chrono::Duration::hours(last)).date_naive(),
            )
            .map_err(|e| ProviderError::Invalid(e.to_string()))?,
        );
        request.bbox = Some(selection.crop_bbox);
        request.cycle = Some(cycle);
        let options = NativeOptions {
            forecast_leads: Some(leads),
            cancelled: Some(cancelled),
            requesting_lead: Some(progress),
            ..Default::default()
        };
        let mut sources = vec![];
        self.inner.fetch(&request, &options, scratch, |source| {
            sources.push(source);
            Ok(())
        })?;
        Ok(sources)
    }
}

pub(crate) struct SourceClient(NativeClient);
impl SourceClient {
    pub(crate) fn new() -> Result<Self, ProviderError> {
        Ok(Self(NativeClient::default()))
    }
    pub(crate) fn fetch(
        &self,
        request: &Request,
        options: &NativeOptions<'_>,
        scratch: &Path,
    ) -> Result<Vec<NativeSource>, ProviderError> {
        let mut sources = vec![];
        self.0.fetch(request, options, scratch, |source| {
            sources.push(source);
            Ok(())
        })?;
        Ok(sources)
    }
}
