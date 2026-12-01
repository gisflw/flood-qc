// One executable avoids repeatedly linking the application and its dependencies.
// Keep suites in separate modules so `cargo test --test integration operation::`
// still selects a focused workflow. External qualification targets stay separate.

mod acquisition;
mod bulletins;
mod canonical_netcdf;
mod forecast_catalog;
mod forecast_normalization;
mod forecast_preparation;
mod forecast_workflow;
mod inspection;
mod inundation;
mod observation_review;
mod observations;
mod observed_forcing;
mod operation;
mod references_topology;
mod results_netcdf;
mod series_g07;
mod session;
mod spatial;
mod storage_contract;
mod workspace_tools;
