# Chua collection inputs: first refactor

This increment implements the revised rainfall boundary of the
[workspace plan](../plans/workspace-data-and-model-contract.md). It supersedes
provider acquisition and station-rainfall freezing in the preceding
[Chua/engine increment](chua-and-river-engine-integration.md), while retaining the
MGB Core engine path and independent canonical-input workflows.

## Scope and status

Implemented in this branch:

- Workspace defaults, typed/scenario selections, CLI operation overrides and
  desktop New run select an existing Chua collection and explicit station-rainfall
  datasets. Preparation reads selected hourly data, evaluates QC, applies ordered
  edits and produces existing forcing/model results.
- Ordinary recipe replay reads the same current collection selection and
  reprocesses it. Runs retain selectors and edit values, without Chua rainfall
  snapshots, Ops rain registrations or source revisions. Existing Ops catalog
  storage remains for model input retention and independent canonical inputs.
- Ops provider acquisition commands, provider payload normalization/configuration,
  acquisition automation/progress plumbing and desktop acquisition actions are
  removed. The adapters owner is removed; station-reference CSV parsing belongs
  to store. Canonical forecast scenarios select asset IDs; provider/cycle
  shorthands and automatic latest-cycle selection are removed.
- Portable inputs/bundles with Chua dependencies fail explicitly, preserving
  existing self-contained exports for canonical inputs.

The supported native shape and interval-end interpretation are defined in the
[rainfall contract](../../docs/contracts/acquisition.md). Tests use actual output
from the pinned Chua INMET automatic saved-file parser. Station coordinates,
offset and local time bases, valid zero, missingness and explicit interval
metadata are covered. This qualifies a consumer shape, not live providers.

## Limits and remaining acceptance

Chua grid/forecast selection, arbitrary temporal resampling and combined Chua
rain/hydraulic observation/reference selections are not implemented. Canonical
station/hydraulic, forecast and registered IMERG workflows remain available.
Self-contained Chua export remains separate work. Replay intentionally depends
on current collection availability and values; retained recipes are not immutable
source histories. No Chua pin/features or native exceptions change in this PR.

Meaningful validation must cover ordinary CLI preparation/execution and recipe
replay after source replacement, QC before ordered edits, no rain rows/revision
or snapshots in the Ops catalog, explicit export rejection and unchanged active
results after replay failure. Desktop all-target Clippy passed with warnings denied. The two focused Chua
reader and CLI prepare/run/replay tests passed; the expanded runtime-override
regression, full desktop suite, Linux release build, CLI verification and desktop
startup evidence remain to be recorded.
Windows, live provider acquisition, regional memory/storage/performance and
hydrological accuracy are not qualified by synthetic workflow checks. Historical
frozen numerical comparisons remain unchanged; the saved regional harness now
requires independently prepared canonical ECMWF/NOAA grids through
`MGB_RS_CANONICAL_FORECASTS`, because provider normalization no longer exists in Ops.
