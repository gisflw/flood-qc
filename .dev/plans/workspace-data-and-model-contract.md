# Workspace data and scenario simplification

## Purpose and scope

Simplify workspace organization while preserving shared inputs, scientific
provenance and reproducible experiments. The tool must support general model
simulations as well as forecasting, without a separate storage design for each
variable or processing stage.

This plan records the agreed target organization and its reasons. Delivery
status and validation belong to the [implementation specification](../changes/workspace-data-and-model-contract.md);
detailed implementation mechanics are outside this document. Existing ownership and
engineering rules remain in the [architecture](../../docs/architecture.md) and
[repository rules](../../docs/contracts/rules-exceptions.md).

## Collection-input direction

The [first collection-input increment](../changes/chua-run-inputs.md) changes the
rainfall boundary: operators acquire once with Chua, Ops selects from the existing
collection and reprocesses on demand. Ops no longer owns provider commands or
source revision management. Chua station-rainfall recipes do not snapshot their
sources; replay reads current collection values. Independent portable exports
remain a separate deliverable. The prior registration/freeze design below
continues to describe imported canonical and model inputs, and supplies historical
context for the remaining broader deliverables; it does not require reimporting
Chua rainfall or retaining removed provider implementations.

## Source data: acquire, normalize, register

Station observations, observed satellite grids and forecasts follow the same
policy:

```text
Download source files → normalize to canonical NetCDF → register in objects
```

Original provider files are disposable downloads. Canonical datasets are
registered automatically; there is no user promotion step for them. Do not keep
another permanent copy of the original XML, CSV, GRIB or HDF download alongside
its canonical dataset.

Organize registered scientific files under `assets/objects/`:

- `observed/`: canonical station observations and observed grids.
- `forecast/`: canonical forecast datasets.
- `model/`: shared model inputs, including geometry, calibration and state.

Use descriptive filenames to distinguish datasets within these folders, without
adding a directory for every file. Keep shared data reusable across experiments.

Cover precipitation, flow, level, wind, observed satellite products, temperature
and upcoming meteorological variables in this acquisition-to-registration cycle.
The organization must work for station series and grids, not just rainfall.
Variable-specific providers and schemas belong to later specifications.
Interpolation recipes and how these datasets are selected into those recipes
are outside the current scope.

## Experiments and the registry

Cache is the scientific working area. All scientific inputs available to an
experiment, including geometry, calibration, initial states and spatial rasters,
are available there along with its working data and results. Registered source
datasets remain shared; using them in an experiment does not require registering
or promoting them again.

Use `cache/<scenario>/` with files directly inside it. A scenario may select
different observed data, corrections or model inputs. Do not assume that all
scenarios share a historical simulation or divide the whole cache into one
observed branch and one forecast branch.

Cache is disposable and lasts until a new run replaces the experiment. Before
replacement, the Rust API must let the user decide whether to retain the
experiment in the registry. Do not build a separate cache archive or elaborate
retention policy.

Retaining an experiment saves its recipe and any additional inputs needed to
reproduce it, reusing inputs already registered. Acquired observations and
forecasts do not go through another promotion step. Simulation results and
reports remain disposable products rather than registry inputs, except when a
generated state is selected as an input to another experiment.

The run TOML is the single authority for the recipe, corrections, selected input
references and run outcome. Remove `selections/` and separate recipe copies.
Do not repeat run IDs in cache filenames; record identity in the TOML.

## Model execution

Remove hard-coded MGB filenames throughout the workflows. Tool-owned engine
configuration files map scientific roles to input and output filenames for each
supported engine version. The Rust API uses these definitions consistently for
geometry, forcing, state and simulation outputs.

The workspace user supplies the model input folder, not individual model
filenames or a filename mapping. Engine definitions belong to the tool at the
API level, outside the workspace configuration and the user's setup duties.

Keep engine-specific names and behavior behind tool-owned definitions rather
than workspace filename maps. The
[Chua and MGB Core increment](../changes/chua-and-river-engine-integration.md)
replaces regional engine support with the committed river-extension protocol.
The preserved regional engine remains scientific reference evidence, not an
execution fallback. Other engine versions require their own qualification.

Use one authoritative geometry input consistently. Multiple names required by an
engine must not become independently maintained geometry sources.

Move forecast handling out of `model`. Manage forecast horizons externally and
run each complete scenario as ordinary observed forcing. Interpret forecast
periods during post-processing. A historical simulation must not require an
invented forecast period, forecast-specific output streams or a second execution
to recover overwritten history.

The external MGB executable remains the numerical engine. The resulting tool
must handle historical simulations, operational forecasts and experiments with
different data or model inputs through the same execution workflow.

### Files in the execution workflow

The regional filenames below identify the file roles to handle. They are a
reference for the tool-owned engine definitions, not filenames the workspace user
must configure or a requirement that every engine version uses this collection.

| File role | Regional examples | What needs to change or remain available |
| --- | --- | --- |
| Simulation controls | `PARHIG.hig` | Prepare the start, step and length for the complete simulation, with no separate forecast horizon in model execution. |
| Geometry and hydraulic parameters | Selected geometry file, currently represented by `Cell.hig` and `MINI.gtp` | Use one selected geometry consistently; remove the need to maintain separate geometry copies. |
| Soil and vegetation calibration | `paruso.hig`, `albiaf.hig` | Supply the scenario's selected soil/response-unit and vegetation/albedo parameters. |
| Hydraulic support | `COTA_AREA.FLP`, `face.con`, `Azimute_Mini.txt` | Supply the configured floodplain relationships, connectivity and channel/wind parameters used by the engine. |
| Reference tables | `medias.cli`, `FCORPLU.txt`, `curvas_chave_parametros.txt` | Supply selected climatology, rainfall correction factors and rating-curve parameters. |
| Precipitation forcing | `CHUVABIN.hig` | Generate precipitation for the full scenario interval, regardless of whether its source is observed or forecast. |
| Flow and reservoir forcing | `QOBS_hora.PRN`, `QSUBST_hora.PRN` | Supply the selected observed-flow and reservoir/substitution inputs over that same interval. |
| Wind forcing | `vento.txt` | Supply selected wind data through the engine's configured wind input. |
| State controls | `DATA.hot`, and `HOT.HOT` where supported | Handle state-save requests and restart selection through the configured engine capabilities. |
| Simulated flow | `QTUDO_Inercial_Atual.MGB` | Read the ordinary simulation flow over the complete interval into the scenario's NetCDF result. |
| Simulated level | `YTUDO.MGB` | Read complete, unadjusted model levels into that result; station offsets belong to chart loading. |
| Inundation depth | `HANDTUDO.MGB` | Capture the optional model depth information needed for inundation products. |

Optional saved-state files are `CI.meta`, `CI_W.HOT`, `CI_VOL.HOT`, `CI_HFL.HOT`,
`CI_VOL1_FL.HOT` and `CI_Q2FL.HOT` in the regional layout. Handle them as a
configured state set when saving or using a state. Their presence does not imply
that the selected engine supports restart. Keep useful execution logs with the
scenario's diagnostics.

Remove user-supplied `Previsao.meta`, forecast-specific preparation and all
`_prev` output streams from the target workflow, including prerequisite checks,
result reading and retained products. The qualified regional executable always
parsed `Previsao.meta`: its earlier adapter generated transient startup controls
with horizon zero and a start one timestep after the last simulation label.
Setting the mode to zero alone was insufficient. That requirement belongs to
the preserved regional qualification, not the replacement engine. Engine startup
mechanics remain private adapter details rather than an application forecast
horizon or an additional run; see the
[engine qualification](../../references/regression/rs-hourly/rust-qualification.md#complete-scenario-engine-contract).
Ordinary simulation outputs must cover the entire requested interval. Raw
time-series outputs are temporary inputs to NetCDF conversion and validation,
then discarded; selected restart state remains a scientific input.

Additional meteorological file roles can be named when those model capabilities
are introduced. The present scope for temperature and other upcoming variables
remains acquisition through canonical registration, not their forcing or
interpolation specifications.

## Simulation products and consumers

Keep one canonical NetCDF simulation result per scenario. Preserve model values
without applying station-reference offsets or prematurely rounding them.
Discard the raw engine output binaries after conversion and validation.

Compute station-reference offsets when loading charts. Do not persist a second
station-result dataset containing adjusted copies of the simulation levels.
Likewise, avoid separately caching basin rainfall already present in the
simulation result.

Account for working scientific grids, inundation products, saved states, spatial
derivatives and useful diagnostics in the scenario layout. Each retained product
must have a distinct purpose; do not preserve every intermediate merely because
a processing stage created it. Shared spatial inputs or derivatives need not be
copied into every scenario.

Charts, maps, inundation processing and reports must use the scenario's selected
inputs and scientific products consistently. Output organization must support
variables beyond rainfall and simulations without a forecast period.

## Intended layout

Angle-bracket entries below describe files or file categories, not additional
folder levels. Exact product filenames are left to the corresponding work.

```text
workspace/
├── config.toml                         Workspace defaults and model input folder
├── model/                              Installed executable and runtime resources
├── downloads/                          Disposable provider files
├── assets/
│   ├── registry.sqlite                 Registry and catalog records
│   └── objects/
│       ├── model/
│       │   └── <model input files>
│       ├── observed/
│       │   └── <canonical station and observed-grid datasets>.nc
│       └── forecast/
│           └── <canonical forecast datasets>.nc
├── runs/
│   └── <run-id>.toml                    Recipe, input references and outcome
├── cache/
│   ├── active.toml                      Active experiment reference
│   ├── <available scientific inputs and shared spatial files>
│   └── <scenario>/
│       ├── <working scientific input files>
│       ├── <simulation result>.nc
│       ├── <optional derived products and saved-state files>
│       └── <useful diagnostics>
└── work/                               Disposable engine execution and staging
```

## Work to deliver

1. Unify source intake through canonical NetCDF registration for observations,
   observed grids and forecasts. Remove permanent provider-download copies.
2. Simplify shared objects and scenario cache organization. Remove nested
   results/checkpoints/baseline trees and duplicate recipe authorities.
3. Support engine-specific filenames through tool-owned configuration files at
   the Rust API level, preparing for multiple engine versions. Keep the user's
   setup to the input folder and use one consistent geometry source.
4. Replace the model's forecast-specific execution with complete scenario
   simulations and external horizon handling.
5. Simplify results to the canonical simulation dataset, compute chart offsets
   on loading, and adapt existing scientific consumers.
6. Keep experiments in cache and offer explicit retention of their recipes and
   necessary additional inputs before a replacement run.
7. Carry wind, satellite observations, temperature and other scoped variables
   through acquisition, normalization and registration without prescribing their
   interpolation recipes here.

Update the authoritative [workspace contract](../../docs/contracts/workspace.md)
and related contracts as these changes are implemented. Preserve existing data
and reference evidence while establishing the new behavior.
