# Saved preparation and execution

## Run from a workspace

The CLI and desktop use the same Rust application workflow. Run All acquires
configured inputs, captures immutable selections, prepares complete scenario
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
The choice is validated before acquisition and again at publication.

`--reference-time`, `--lookback-days` and `--forecast-days` override defaults.
History labels start at midnight on the reference date minus lookback days and
end at the reference hour. Rainfall labels are interval ends. Future labels start
one hour after the reference and end at reference plus forecast days plus one
hour. `--forecast-days 0` requests history only. Explicit preparation documents
omit both forecast endpoints for historical simulations. Half-present endpoints,
ambiguous/nonexistent local labels and windows crossing an offset change fail.

## Scenarios

Each scenario has a unique ID matching `[A-Za-z0-9][A-Za-z0-9_-]{0,63}`. Its
future rainfall base is zero, a forecast selector or an earlier scenario. Plain
`zero` and `provider[/model/product][@UTC-cycle]` CLI shorthands are supported.
With a future period and no explicit list, automatic selection chooses zero and
the latest usable cycle per product. Historical-only selection needs no forecast.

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
are used. Each pins its own observation revision, corrections, offsets and model
inputs. Replay and consumers use those resolved selections. CLI structured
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

One workspace admits one operation at a time. App freezes scientific selections,
store registers immutable data, analysis produces forcing and model serializes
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

Tool-owned [engine definitions](../../assets/engines/regional-rsh.toml) map scientific
roles to filenames. The typed preparation API records the engine definition ID;
workspace setup supplies the input folder. Capture selects declared roles, omits
backups and derives required geometry aliases from one authoritative geometry.
Inspection checks the qualified regional role set without requiring generated
forcing or startup controls. When the selected controls expect flow, reservoir
or wind tables, supply reviewed baseline tables or explicit
[forcing mappings and missing modes](saved-data.md#forcing-state-and-calibration).
A minimal static baseline needs `missing_qobs`, `missing_wind` and
`disable_reservoirs` when those inputs are intentionally unavailable.

Rainfall is little-endian f32, time outermost and basin innermost. Controls cover
the complete ordinary simulation. The qualified regional binary always parses
its startup file: the adapter generates a zero-horizon instruction starting one
step after the last simulation label. The user need not supply Previsao.meta.
Setting mode zero alone does not bypass that file. See the
[engine qualification](../../references/regression/rs-hourly/rust-qualification.md#complete-scenario-engine-contract).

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

The regional state-save adapter verifies its six-file set and saves it directly
in the scenario. A selected generated state is a scientific input. Restart and
alternate routing remain subject to actual qualified engine capability; the
preserved regional executable does not consume a requested restart bundle.

Linux is the qualification platform. Graphics startup and Windows limitations
must be reported with validation evidence; ordinary execution success alone does
not establish hydrological validity.
