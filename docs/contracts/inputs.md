# Registered run inputs

For imported canonical data, the workspace registers immutable versions of selected inputs and records their
identities in a run manifest. Station metadata, corrections, offsets,
flags, acquisition coverage and station-dataset references are stored in
`assets/registry.sqlite` as revisions. Station samples reside in immutable
NetCDF files under `assets/objects/observed/`. Forecast grids, IMERG grids, model baselines and other file inputs
are shared objects under `assets/objects/`; object metadata includes checksums.
A change creates another version. A retained manifest continues to select its
original revision and objects after acquisition or editing.

## Manifest and payload

`runs/<id>.toml` alone records the recipe, selected file references, observation
revisions, ordered corrections and outcome. Independent scenario selections are
resolved inside that record. Shared objects are flat files in `observed/`,
`forecast/` and `model/`. There is no permanent `selections/`, current-input
pointer or separate recipe document. A temporary preparation can carry a checked
projection for materialization; it is discarded after execution.

Application-owned TOML is written directly from typed records. Optional fields
are omitted when unknown. Corrections explicitly select `action = "exclude"`
or `action = "replace"` with a numeric `value`; an empty instruction list applies
no corrections. Ordered arrays preserve correction and scenario-edit order.
There are no generic envelopes or null markers. Provider and protocol formats
retain their original representations.

## Defaults and experiments

Workspace TOML supplies routine defaults; the shared session owns current
experiments and revision-checked job admission. Saving settings is explicit.
A run records resolved settings and does not supply defaults to a later run.
Historical rainfall selects Chua stations, imported canonical stations, or registered
IMERG. [Collection inputs](acquisition.md) define the Chua selection and its limits.

## Collection selection and replay

Chua station rainfall stays in its existing collection. The run records absolute
collection/dataset selectors, QC settings and ordered edit values. It has no Ops
rainfall revision, raw sample registration or per-run rainfall snapshot. Recipe
replay reopens the selection and reprocesses current collection values; retained
recipes do not guarantee historical source identity. Retention still preserves
necessary model files. Missing source data fails without replacing active results.

Portable export of any recipe containing a Chua rainfall dependency is explicitly
unsupported and fails. Ordinary `inputs execute` with a local run record remains
available. Do not treat a collection selector as a self-contained bundle.

## Capture, export and replay

Capture registers the necessary additional model inputs and retains a dated
operation record. Acquired canonical data is reused directly. `inputs capture`
returns its ID; `inputs save --run-id ID --workspace /region --output /saved`
exports that exact capture, while omission of `--run-id` selects the active
experiment. The desktop remembers its captured ID for export or release.

An independent export contains one run record and actual selected files,
including observation SQLite snapshots with adjacent station NetCDFs and a typed
forecast catalog. A typed dataset catalog snapshot retains selected generic
station/grid metadata and provenance without duplicating their native payloads.
The portable run indexes these metadata files by checksum; unexpected, missing or
changed catalogs fail verification. They are transport projections of the sole
run authority. Distinct scenario observation revisions receive distinct
snapshots. No executable is included. Replay verifies all dependencies, imports
foreign canonical observations into the receiving registry, rebinds per-scenario
references and regenerates forcing with a matching installed executable.
The original workspace may be deleted before replay; the resulting run remains
reproducible after pruning and another export.

## Retention and failure behavior

The active experiment and explicitly retained or captured recipes pin their
necessary inputs. Before replacement, choose retain or discard for the reviewed
active ID in the Rust API, CLI, desktop or automation. Retain preserves recipes
and necessary inputs; results and reports remain disposable. Export a result
bundle before replacement to preserve them independently.

Failures preserve previous cache and useful diagnostics. Explicit pruning can
reclaim inactive, unretained records and unreferenced model/forecast objects.
Canonical observed data remains archival. Missing or corrupt dependencies stop
pruning. See [execution and retention](operations.md#active-run-and-rainfall-cache).
