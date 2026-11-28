use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AnaPartialCoverage {
    pub(super) stations: BTreeMap<(String, Vec<String>), PartialDay>,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct PartialDay {
    pub(super) day: NaiveDate,
    pub(super) through_utc: i64,
}
impl AnaPartialCoverage {
    fn key(station: &str, variables: &[String]) -> Result<(String, Vec<String>), String> {
        let mut variables = variables.to_vec();
        variables.sort();
        variables.dedup();
        if variables.is_empty()
            || variables
                .iter()
                .any(|v| !matches!(v.as_str(), "rain" | "flow" | "level"))
        {
            return Err("invalid coverage variables".into());
        }
        Ok((station.to_owned(), variables))
    }
    pub(crate) fn covers(
        &self,
        station: &str,
        variables: &[String],
        day: NaiveDate,
        through_utc: i64,
    ) -> Result<bool, String> {
        Ok(self
            .stations
            .get(&Self::key(station, variables)?)
            .is_some_and(|entry| entry.day == day && entry.through_utc >= through_utc))
    }
    pub(crate) fn record(
        &mut self,
        station: &str,
        variables: &[String],
        day: NaiveDate,
        through_utc: i64,
    ) -> Result<(), String> {
        let key = Self::key(station, variables)?;
        self.stations
            .entry(key)
            .and_modify(|entry| {
                if entry.day != day {
                    *entry = PartialDay { day, through_utc };
                } else {
                    entry.through_utc = entry.through_utc.max(through_utc);
                }
            })
            .or_insert(PartialDay { day, through_utc });
        Ok(())
    }
}
