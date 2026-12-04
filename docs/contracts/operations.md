# Saved preparation and execution

## Run from a workspace

The CLI and desktop use the same Rust application workflow. Run All reads
selected inputs, records the recipe, prepares complete scenario
forcing, runs each scenario once, validates outputs and publishes the experiment.
Desktop **Capture inputs** and `inputs capture` stop before execution; `operation
prepare` also materializes forcing. Relative command paths resolve from the
invocation directory; configured resource paths resolve from the workspace.

```sh
mgb-ops operation run-all --workspace /region --json
mgb-ops operation prepare --workspace /region --output /prepared --json
mgb-ops operation execute --workspace /region --prepared /prepared --json
```

For replacement, include the reviewed active ID with `--retain-active RUN_ID`
or `--discard-active RUN_ID`. The first publication needs no replacement choice.
The choice is validated before preparation and again at publication.

`--reference-time`, `--lookback-days` and `--forecast-days` override defaults.
History labels start at midnight on the reference date minus lookback days and
end at the reference hour. Rainfall labels are interval ends. Future labels start
one hour after the reference and end at reference plus forecast days plus one
hour. `--forecast-days 0` requests history only. Explicit preparation documents
omit both forecast endpoints for historical simulations. Half-present endpoints,
ambiguous/nonexistent local labels and windows crossing an offset change fail.

## Scenarios

Each scenario has a unique ID matching `[A-Za-z0-9][A-Za-z0-9_-]{0,63}`. Its
future rainfall base is zero, a canonical forecast asset ID or an earlier scenario.
Plain `zero` and asset IDs are supported; provider/cycle shorthands are rejected.
With no explicit list, the default is zero future rainfall. Historical-only selection needs no forecast.

Ordered grid edits select `[start,end)` whole-hour intervals and optionally a
geographic bounding box. They apply nonnegative multiplication, pixel translation
and counterclockwise rotation to the previous working grid, using nearest-cell
sampling and preserving missingness. Processing order is native accumulation to
hourly values, bilinear resampling, ordered edits, then basin interpolation.
An inherited base composes its forecast and edits; it does not inherit another
scenario's observed-data or model-input overrides.

Typed `RunScenario.inputs` / `ScenarioDocument.inputs` can override observed
selection and revision, inline corrections, geometry, grid, interpolation, QC,
level mappings, model input folder, forcing, calibration or state request.
`disable_forcing`, `disable_calibration` and `disable_hot_start` explicitly clear
inherited optional selections. Selecting and disabling the same input fails.
Scenarios in one experiment use the same installed executable and requested time
axis. They may have different observed forcing and model geometry or parameters.
No shared historical simulation or equality of historical rainfall is required.

The run record contains resolved per-scenario recipes when independent selections
are used. Imported canonical inputs pin observation revisions, corrections, offsets and model
inputs. Chua rainfall records collection/dataset selectors and corrections; replay
reads current source values as described in [collection inputs](acquisition.md). Replay and consumers use those resolved selections. CLI structured
scenario values and workspace scenario TOML use this same typed API.

## Active run and rainfall cache

The working experiment is literally `cache/<scenario>/`; `cache/active.toml`
references its run ID. Publication replaces the whole experiment after every
requested scenario succeeds. Failed/cancelled attempts preserve the previous
cache and retain bounded useful diagnostics in `runs/<id>.toml`.

The Rust API takes a `CacheReplacement { expected_active, decision }` through
`OperationControl::with_replacement`. A missing decision for an active cache or
an identity changed since review fails. The desktop asks retain/discard before
admitting a replacement. Automation execution steps require `replacement =
"retain"` or `"discard"`, resolved against the active ID under operation admission.

Retain saves the recipe and necessary registered input references. It does not
archive results or reports. `run keep`, `run release` and `run retained` manage
recipe retention. Export a run bundle before replacing cache to keep its results.
`runs/<id>.toml` is the sole recipe, selected-input and outcome authority; permanent
selection manifests and separate recipe copies are absent.

A reader holds a shared cache lease for its entire read. Publication waits for
those readers before replacing the flat directory. A durable temporary intent
coordinates the previous tree, staged tree and active reference; the reference
is the commit boundary. Recovery rolls back an uncommitted replacement or
finishes committed cleanup. A cleanup error after commit is reported as a
publication warning while preserving success. Session snapshots include the run
ID, so reuse of the same cache path cannot silently switch their experiment.

Explicit history pruning previews or reclaims unretained, inactive recipes and
unreferenced model/forecast objects. Active and retained recipes, configured
IMERG inputs and archival observed data are protected. Missing/corrupt dependency
graphs stop reclamation. Apply recomputes reachability under admission and reader
locks. A durable deletion intent resumes interrupted cleanup before new
retention or write admission. Independent exports own their dependencies.

## Execution lifecycle

One workspace admits one operation at a time. App records scientific selections,
store retains immutable canonical/model inputs or reads selected Chua rainfall, analysis produces forcing and model serializes
engine inputs. Each scenario gets an isolated disposable worker under `work/`.
The external executable runs once over its complete ordinary forcing axis.
There is no extra history worker or forecast-specific result stitching.

Every launched process is waited for and every worker is joined. All required
outputs must validate before publication. Raw output binaries are converted to
NetCDF, checked and discarded. The worker and materialized preparation are then
removed. Failed attempts retain useful logs without exposing partial cache.

## Prepared dependencies and run files

A saved preparation contains verified sources, engine identity and scientific
inputs plus generated forcing and a temporary preparation descriptor. It can
execute after mutable originals are removed. A preparation is temporary working
data, not another permanent recipe registry. Portable retained inputs are
specified in the [input contract](inputs.md#capture-export-and-replay).

Each flat scenario directory contains `simulation.nc`, selected geometry and
model inputs, `rainfall_grid.nc` for spatial maps, optional `flood_source.nc` (or
an explicit unavailable diagnostic), optional generated state files and
`state.toml`, and execution logs. Geometry and rainfall correspond to that
scenario. Basin rainfall is read from simulation.nc; no second basin-rainfall
cache or adjusted station-results dataset is produced. Shared spatial derivatives
live in disposable work storage.

`discover_trials` selects the active cache. `read_trial` validates canonical
products and requested state, without requiring discarded raw streams. Independent
bundles contain results, one run record and optional retained scientific inputs;
regeneration requires a matching installed executable.

## Controlled actions and cancellation

Use a fresh `OperationControl` per operation. Clones provide `cancel()`, progress
and concurrent observer events. Cancellation checks preparation boundaries, stops
and reaps owned engines, joins workers and cleans up under the workspace lock.
Cancellation before commit preserves the previous experiment; after commit it
preserves success. Hard termination is recovered at the next writable admission.
Engine-created descendant processes are outside the normal cancellation guarantee.

CLI SIGINT requests cancellation. Live console output identifies each scenario
and stream; JSON commands keep progress on stderr. Slow consoles may skip chunks
with an explicit count, while diagnostic files keep the engine's original bytes.
`tail_log` reads a bounded tail. Reports include resolved artifacts and outcomes;
operational failure exits 1, argument errors 2 and success 0.

## Engine and canonical results

The tool-owned [mgb-core-river definition](../../assets/engines/mgb-core-river.toml)
selects the dedicated modern protocol. Workspace setup supplies an executable and
a reviewed model input folder; recipes record the definition ID. Capture freezes
the configured scientific roles and every nested series reference. Geometry is
one ordered `mini.gtp` source. Regional recipes and filename maps are unsupported.

The committed runner selects routing globally from `routing_mode`; the retained
`Hdr` geometry column does not select individual routing methods. Ops executes
inertial models (`routing_mode=1`). Muskingum-Cunge controls parse as engine
configuration, but execution is rejected because that engine path does not
compute hydraulic elevations required by the canonical simulation product.
No level values or alternate routing are substituted. See the [source qualification](../../references/regression/river-engine.md#routing-capability-limit).

Each scenario runs once in an isolated directory with lowercase `input/`,
`output/` and `hotstart/`. The process receives `MGB_NONINTERACTIVE=1` and an
explicit OpenMP thread count. The engine ignores input/output directory environment
variables. Cancellation kills and reaps the owned process, and publication retains
the previous active experiment until every required scenario product validates.
The scenario retains `model.log` and available boundary/outlet volume ledgers
beside process logs, including diagnostics from a failed engine attempt.

Rainfall is little-endian f32, time outermost and catchment innermost. Canonical
rainfall covers intervals ending at `e`; engine labels are their starts `e-step`.
Both engine endpoints are inclusive and each label advances one interval. Ops
writes the first and final interval starts to the namelist, then decodes each
output row at its canonical interval end. Instantaneous boundary observations keep
their genuine timestamps. Interpolation needs at least two valid samples spanning
the physical run through its final closing instant; explicit missing records
between valid endpoints are retained and bridged by the engine. Missing
instantaneous observations preserve the engine's last estimated correction.

Ordinary flow and level streams must have the exact full-axis length and finite
f32 values. `simulation.nc` preserves those values as f64 flow and unadjusted
metre levels, with precipitation, coordinates, interval bounds, timezone,
validity masks and provenance. `time_segment` distinguishes historical/future
interpretation externally. Reference time is absent for historical-only results.
There is no packing or early centimetre rounding.

Charts compute `(raw_level_m - station_offset_m) * 100` when loading station
levels in centimetres. Multiple stations can select one MINI with different,
full-precision offsets. Missing mappings remain unavailable; requested comparison
mappings must agree. No station-adjusted result file or implicit AR(1) is stored.

`discharge.bin` is the outgoing flow at the final hydraulic substep, rather than
an outer-interval mean. `level.bin` is raw water-surface elevation in metres.
`flooded_level.bin` is signed HAND-relative stage; it may be negative.
[Inundation](inundation.md) compares it directly with HAND elevations.

State capture must follow a complete scenario interval. Initial-state capture is
rejected before execution because mode 3 overwrites that checkpoint. Final
closing capture uses mode 1. Intermediate capture uses mode 3 and resolves the
committed engine's filename lag: an intermediate physical boundary `t` is written
under the native label `t - 1 hour`, while the final closing filename is correct.
Ops validates the selected native payloads and retains them under their actual
physical timestamp. Retained-bundle validation never applies this mapping again.
The [exact comparison](../../references/regression/river-engine.md#checkpoint-label-qualification)
against an independent closing checkpoint establishes this serialization rule.
A captured set includes paired
`runoff_state_DATE.bin` and `inertial_state_DATE.bin`, the connection companion
when lateral connections are enabled, and the assimilation companion when
local assimilation targets exist. Outlet-only hydraulics need no assimilation
companion. The selected checkpoint and state manifest are retained
as one unit. Mode 2 schedules are not used because the committed engine does not
honor them. Restart selection is explicitly rejected until Ops continuous/split
qualification passes; direct engine restart tests establish separate evidence.
Capture checks runoff dimensions against N/HRU and routing reach bounds and
requires identical runoff sizes at every available physical mode-3 boundary,
excluding the overwritten initial state. It validates exact
inertial array dimensions and matching finite controller/connection records.

Linux is the qualification platform. Graphics startup and Windows limitations
must be reported with validation evidence; ordinary execution success alone does
not establish hydrological validity.
