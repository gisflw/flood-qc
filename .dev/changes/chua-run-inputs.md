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

## Limits

Chua grid/forecast selection, arbitrary temporal resampling and combined Chua
rain/hydraulic observation/reference selections are not implemented. Canonical
station/hydraulic, forecast and registered IMERG workflows remain available.
Self-contained Chua export remains separate work. Replay intentionally depends
on current collection availability and values; retained recipes are not immutable
source histories. No Chua pin/features or native exceptions change in this PR.

## Validation

Formatting and desktop all-target Clippy with warnings denied passed. The full
desktop suite passed 277 tests with 11 explicit environment/data/graphics ignores
and no failures. The verified source archive ran on native Linux storage with
four test threads; an earlier shared-data-filesystem run exceeded the unchanged
cache reader/publication test's ten-second wait.

The integration coverage includes:

- Actual pinned INMET automatic parser output, offset and zoned-local clocks,
  bounded selection, explicit interval-end metadata, valid zero and missingness.
- Ordinary CLI prepare and Run All, automatic QC before ordered edits, and recipe
  replay after replacing collection values. Synthetic rainfall results change
  from `[0, 2]` to `[4, 2]` mm. Unfilled flagged rain and a missing collection fail
  while preserving the active result.
- No Chua rain station/series rows, revision or snapshot in the Ops catalog;
  untouched collection values; explicit input/bundle export rejection without
  a published destination; default-versus-runtime rainfall overrides and mixed
  plain/independent Chua scenarios sharing the same workspace edit file.
- Overlapping station IDs with inherited workspace edits, explicit other-source
  replacement IDs, explicit empty inline edits and explicit inline values.
  Prepared forcing independently verifies the selected edit for every scenario.
- Existing database edits remain readable until the first explicit file save;
  an empty file overrides them. Invalid edit bounds preserve prior saved values.

The baseline is `9bf3cbb`. Excluding test-only Rust items and the test input helper,
physical production source lines decrease from 60,404 to 55,862: 995 added and
5,537 deleted, net deletion 4,542. Comments and blank lines remain included. The
raw `src/` diff is 1,011 added and 6,985 deleted lines.

Both Linux release binaries built with the locked desktop feature graph. Release
CLI version/help, canonical-only forecast/observation command surfaces, Chua run
flags, provider-free configuration example and fresh workspace initialization all
passed. Desktop startup on an existing Wayland compositor remained alive for the
20-second probe and emitted no errors; the probe then terminated it. Application
state and the startup workspace were disposable. This is startup evidence,
without operator-hardware, rendering-performance or regional-data qualification.
The existing main-checkout release CLI and desktop hashes were unchanged after
building the separate worktree release artifacts.

Windows, live provider acquisition, regional memory/storage/performance and
hydrological accuracy are not qualified by synthetic workflow checks. Historical
frozen numerical comparisons remain unchanged; the saved regional harness now
requires independently prepared canonical ECMWF/NOAA grids through
`MGB_RS_CANONICAL_FORECASTS`, because provider normalization no longer exists in Ops.
