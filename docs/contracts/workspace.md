# Workspace and inspection contract

Inspection requires an explicit workspace; neither the working directory nor
environment selects one. Paths may be absolute, outside the workspace, or symlinks.
This is a local workspace selection contract, not a path sandbox.

## Commands

```sh
mgb-ops config example
mgb-ops workspace inspect --workspace /regional/workspace
mgb-ops workspace inspect --workspace /regional/workspace --json
```

Inspection accepts `--config`, `--gpkg-path`, `--engine-executable`, and
`--engine-input-dir`, each with one path value. Workspace is required. Unknown
arguments and repeated single-value options are usage errors. `--help` and
`--version` are supported.

## Library API

The `mgb_ops` crate re-exports `inspect`, `InspectionRequest`, `InspectionReport`,
`FindingStatus`, `FindingCode`, and `example_config`. `example_config()` returns
the editable TOML as a `String`.
`read_workspace_config(path)` and `write_workspace_config(path, config)` use the
same typed TOML schema (`WorkspaceConfig` and its typed sections).
Paths inside the document remain unchanged. Saving validates nonempty configured
paths and atomically replaces the destination; a failed save preserves its bytes.
`inspect(request)` returns an `InspectionReport`, including expected failures;
it does not print output or choose an exit code. Findings are available through
`report.findings`, with their type exposed as `mgb_ops::app::Finding`. Finding
status and code fields use the public enums; their serialized strings are
specified below. Reports implement Serde serialization for the JSON
representation described below.

Construct `InspectionRequest` with a `workspace` path, an absolute `invocation_dir`,
and `config`, `gpkg_path`, `engine_executable`, and `engine_input_dir` overrides
as `Option<PathBuf>` (`None` uses the configuration/default rules below).
Capture `invocation_dir` at the interface boundary, for example with
`std::env::current_dir()`, and handle capture failure there. The library uses the
supplied directory without capturing or validating it; a relative directory does
not provide the absolute report-path guarantee. Resource overrides remain relative
to the workspace, just like CLI overrides.

## Configuration

Rust reads TOML, never Python's `config/custom.yaml`. Generate an editable example:

```sh
mgb-ops config example > /selected/workspace/config.toml
```

The command prints commented TOML to stdout; shell redirection owns file creation.
The parent directory must already exist. The example geometry is a placeholder
and must be edited for the region. Inspection always requires a configuration
file, even when flags supply every setting. Its default location is
`<workspace>/config.toml`; `--config` selects another file.

| Key | Default | Invocation override |
| --- | --- | --- |
| `spatial.mini_layers` | Required nonempty string | `--gpkg-path` |
| `model.executable` | Linux `model/engine`, Windows `model/engine.exe` | `--engine-executable` |
| `model.input_dir` | `model/input` | `--engine-input-dir` |

Precedence is defaults, file, then explicit flags. Omitted tables are permitted
when defaults/flags supply all required values. Reject unknown keys at every
level, duplicate keys, malformed TOML, and wrong types before applying overrides.
Overrides can replace missing/empty strings but cannot repair malformed syntax
or wrong types. Reject all-whitespace effective paths; preserve whitespace in
other paths. Do not echo source configuration lines or unrelated values in errors.
There are no profiles, includes, environment/dotenv loading, generic parameter
flags, implicit variable/tilde expansion, YAML fallback, or implicit migration.

## Operating layout

Select the same workspace directory in the CLI and desktop.

```text
workspace/
├── config.toml
├── model/                         Installed executable and reviewed input folder
├── downloads/                     Disposable provider staging
├── assets/
│   ├── registry.sqlite            Typed scientific registry and file catalogs
│   └── objects/
│       ├── observed/              Archival canonical station and grid NetCDF
│       ├── forecast/              Canonical native forecast NetCDF
│       └── model/                 Shared model input files
├── runs/<run-id>.toml              Sole recipe, inputs and outcome authority
├── cache/
│   ├── active.toml                 Active experiment ID
│   └── <scenario>/                Scientific inputs, simulation.nc, maps, state, logs
└── work/                          Disposable preparation, workers and recovery
```

Scientific files have descriptive names without checksums or registry revision
numbers. Station sample names identify their series and time bounds; forecast
names identify provider, model, product and cycle. A numeric suffix distinguishes
occupied names without overwriting retained files. The registry maps immutable
identities to files and records scientific revisions, checksums and byte lengths;
readers resolve that metadata instead of deriving identity from a filename.
Station values and metadata publish through scientific
revisions. Typed SQLite also catalogs flat forecast, observed-grid and model
objects. Provider acquisition is outside Ops; user-supplied import files remain
untouched. Chua station rainfall is read from an existing collection without
registration in this catalog; its selector is recorded in the run. Canonical scientific arrays use NetCDF-4 backed by HDF5. Extra
meteorological station/grid schemas declare variable, units,
time support and missingness explicitly. Schedules and user-authored wind
forcing tables may be supplied as TOML; acquired paired wind is canonical NetCDF.
See [registered inputs](inputs.md#manifest-and-payload).

Run IDs use the local operational reference hour as `YYYYMMDD-HH`; repeated
attempts receive distinct suffixes. Full timestamps and timezone are retained
in the manifest. Runs refer to shared registered inputs; they do not retain a
separate permanent copy for each attempt. Failed runs retain diagnostics and
leave active cache unchanged. Use [experiment retention](operations.md#active-run-and-rainfall-cache)
and [portable input exports](inputs.md#capture-export-and-replay) when needed.

Initialize a new workspace with `mgb-ops workspace init --workspace /region`.
Configuration and reviewed model sources must already be present. The registry
starts empty. Select an existing [Chua rainfall collection](acquisition.md), or
import supported canonical inputs. Normal Chua operations initialize the catalog
for model-file retention without requiring observation initialization. Existing
incompatible application stores are rejected without modification or migration.

## Path resolution

Resolve relative `--workspace` and explicit `--config` against the working
directory from which the command is invoked. Inspection never changes it. Resolve
resource values in TOML and overrides against the selected workspace, even when
the configuration lives elsewhere.

Reports retain absolute lookup paths for missing as well as existing resources.
Do not lexically collapse symlinks and `..`; preserve filesystem lookup semantics.
Follow symlinks when checking resource kind/readability. Dangling links fail.
Use native platform path semantics; Windows-looking paths are not Windows absolute
paths when running on Linux. JSON uses lossy strings for non-Unicode paths and
promises no lossless round trip.

## Source ownership

Inspection reads only. It never rewrites configuration, creates outputs/caches/
logs, acquires providers, applies corrections, or
launches MGB. Geometry and required inputs receive bounded read-only byte checks,
not format parsing. Optional stores receive metadata checks only.

Preserve directory entries, symlink targets, file bytes, and modification times
on success and failure, including external symlink targets.
Access times from ordinary reads are outside the guarantee. Operational data,
legacy worktrees, and frozen regression evidence remain sources, not test fixtures.
Use disposable copies with no hard links for failure experiments.

## Bounded checks

Workspace and engine input directory must be accessible directories. Configuration
must be a readable UTF-8 TOML regular file. Geometry, executable, and the following
inputs must be readable, nonempty regular files. Check existence, kind,
readability, nonempty contents, then Linux executable bits, reporting each
resource's first failure. Read only a bounded amount of prerequisite file bytes.

Required basic filenames relative to `model.input_dir`, in report order:

| Group | Files |
| --- | --- |
| Controls and geometry | `config.nml`, `mini.gtp` |
| Parameters | `vegetation.par`, `soil.par`, `climate.reg`, `monthly_climatology.bin` |

The tool-owned [mgb-core-river definition](../../assets/engines/mgb-core-river.toml)
supplies this list. Inspection checks these basic files without parsing their
scientific contents or conditional settings. Preparation additionally validates
counts, topology, HRU percentages, modern parameter shapes, climatology and
conditional input references. A reviewed modern model input folder is required;
renaming regional files does not convert their formats or parameter meanings.

The engine uses `config.nml` groups `model`, `forcing`, `routing` and `output`.
The selected model supplies physical settings, entity counts, routing and enabled
capabilities. Ops supplies the complete simulation window, required outputs,
thread count and requested state writes. Inertial routing needs `flood_stage.bin`
(one little-endian int32 bottom elevation per catchment) and `flood_area.bin`
(100 little-endian f64 areas per catchment). Climatology contains 60 catchment
vectors of f32 values: twelve months each of temperature, humidity, radiation,
wind speed and pressure. These bytes are qualified on little-endian Linux only.

Enabled meteorological series, `floodplain_connections.txt`, `boundaries.txt`,
`wind_parameters.txt` and every referenced `boundary_series/<id>.txt` and
`wind_direction/<id>.txt` are captured with their controls. Disabled extensions
need no supporting files. Local sites explicitly select a prescription role,
quantity, sampling, response timescale and labelled proportional gain; outlet
records select a downstream hydraulic condition. See [forcing and state](saved-data.md#forcing-state-and-calibration).
The retired regional definition and incompatible recipes fail with no conversion.

Report metadata presence of the optional registry, workspace cache, and runs directory. Absence or inaccessible metadata is informational. Inspection
does not load those stores or determine which generation is active.

Always report unchecked geometry/input contents, forcing, saved state, runtime
compatibility, and actual execution. Linux executable-bit checks do not establish
loader/shared-library availability, architecture compatibility, mount permissions,
ACLs, security policy, or successful execution. Windows checks are deferred.

## Findings and output

Reports contain `ok`, `workspace`, `config`, and ordered `findings`, including
expected configuration/filesystem failures.
Each finding contains `check`, `status`, `code`, `path` (absolute or null), and
`message`. Messages include a repair suggestion for failures. Scripts should use
stable identifiers/status/codes rather than matching message text.

| Field | Values |
| --- | --- |
| `status` | `pass`, `fail`, `info`, `not_checked` |
| `code` | `ok`, `missing`, `wrong_kind`, `unreadable`, `empty`, `invalid_config`, `not_executable`, `present`, `absent`, `metadata_unavailable`, `prerequisite_failed`, `outside_scope` |

Stable `check` identifiers:

| Identifier | Meaning |
| --- | --- |
| `workspace`, `config`, `geometry` | Selected workspace, effective configuration, and geometry file |
| `dependent_checks` | Checks suppressed by workspace/configuration failure |
| `engine.executable`, `engine.input_dir` | Engine executable and required input directory |
| `engine.input.geometry`, `engine.input.<filename>` | One required input, using the exact filename from the bounded-checks table |
| `engine.inputs` | Individual input checks suppressed by input-directory failure |
| `optional.database`, `optional.cache`, `optional.runs` | Metadata presence of the three optional resources |
| `scope.contents`, `scope.forcing`, `scope.state`, `scope.runtime`, `scope.execution` | The five unchecked areas, always reported |

Order is workspace, config, geometry, executable, input directory, required inputs
in the table order, optional stores, then scope limits. Independent failures are
aggregated. Workspace/config failure produces its root failure plus one dependent
`not_checked`/`prerequisite_failed` finding. An input-directory failure suppresses
individual child failures but leaves independent checks active. Scope limitations
are always present and never cause failure. `ok` is false exactly when a finding
has status `fail`.

Text output presents workspace, findings, and a bounded-scope pass/fail summary.
JSON is the same report as one document followed by a newline, without progress
text/color. Inspection reports, including failures, go to stdout. Usage/output
errors go to stderr. Exit codes: `0` success/help/version, `1` failed inspection or
output, `2` invalid arguments. The example command requires no workspace and does
no workspace I/O.

Passing inspection proves only these prerequisites. It does not prove engine
execution, numerical equivalence, state validity, or hydrological validity.
