# Architecture

Use one Rust Cargo package with a shared library, thin CLI and optional native
desktop interface. Desktop dependencies are enabled only by the `desktop` feature.
The external MGB Core executable remains the numerical engine. Add owners only when
behavior exists; app, store, adapters, analysis and model own the implemented
inspection, saved-forcing and execution capabilities.

## Product direction

The intended application targets Linux and Windows. Core operations remain
available through the CLI and shared library workflows.
Operational capabilities belong in Rust. This application has its own ownership
and execution design; regional Python and VB.NET sources inform scientific and
operational requirements without prescribing its structure. Regional data and
settings remain in independently selected workspaces.

The intended scope includes acquisition, QC/corrections, forcing preparation,
scenario execution and hot starts, geometry/calibration editors, analysis,
bulletins, completed-run sharing, scheduling, and email. ONS meteorological
forecast products are excluded; ONS hydraulic observations and reservoir schedules
are included. Both existing bulletin families inform report content, with PDF,
Markdown, HTML, and relevant CSV exports. Sharing concerns completed runs between
independent workspaces; live multi-operator editing is outside scope. These are
product commitments; the [workspace](contracts/workspace.md),
[observation](contracts/observations.md), [forecast](contracts/forecasts.md) and
[operation](contracts/operations.md) contracts describe implemented behavior.

## Ownership

| Owner | Responsibility | Allowed internal dependencies |
| --- | --- | --- |
| `store` | Canonical data, schemas, metadata, persistence, queries, provenance, file lifecycle | None |
| `adapters` | Chua acquisition integration and native-to-canonical mapping; return data without deciding persistence | `store` |
| `analysis` | QC, corrections, transformations, forcing, diagnostics, metrics, report content/rendering | `store` |
| `model` | Engine prerequisites, input serialization, execution, state mechanics, staged decoding, fixed station-reference conversion | `store` |
| `app` | Workflows, private configuration/path resolution, selection, preparation/scenario coordination, failures, run outcomes | All four core owners |
| CLI and desktop | Arguments/project selection, invocation-directory capture, presentation and interactive state | Intended public library APIs |

```mermaid
flowchart TD
    accTitle: Module dependencies and the external engine
    accDescr: CLI and desktop enter through public library APIs. App calls adapters, analysis, model and store. Adapters, analysis and model depend on store. Model invokes the external MGB executable.
    interfaces["CLI and desktop"] --> facade["Public library APIs"]
    facade --> app["app"]
    app --> adapters["adapters"]
    app --> analysis["analysis"]
    app --> model["model"]
    app --> store["store"]
    adapters --> store
    adapters -. uses .-> chua["Chua library: provider acquisition and native data"]
    app -. controls .-> chua
    analysis --> store
    model --> store
    model -. invokes .-> engine["External MGB executable"]
```

These boundaries keep scientific processing independent of acquisition, registry
lookups, and execution coordination. Canonical values work without database
connections or filesystem state. Adapters, analysis, and model do not depend on
each other. App supplies selected data to analysis for canonical forcing, then to
model for serialization, execution, and staged decoding. App also coordinates
analysis for downstream diagnostics and rendering.

Chua owns provider transport, parsing and reusable temporal operations. Adapters
translate its explicit native values and source receipts into the application's
declared canonical schemas. Ops owns immutable registration, QC, corrections and
run selections downstream of that boundary. A mutable Chua collection is not an
alternative authority for the inputs frozen by a retained run. Acquisition and
saved-provider imports use the same dependency rather than maintaining another
provider implementation in Ops. App owns the lifetime of transient source
artifacts through canonical publication or abort. Store retains typed source
facts, without Chua handles or temporary paths.

Keep storage implementations private in store, rendering private in analysis,
and interactive state in interfaces. Configuration/path helpers stay private in
app; core modules receive explicit resolved inputs. Model never imports app's
configuration/report types. App assembles inspection findings from model's explicit
prerequisite checks. The root facade declares modules and re-exports intended APIs;
composition lives in app. Prefer deep modules with narrow APIs and private internals.

Define concrete schemas, units, interval bounds, and missing-value semantics when
first used. Do not equate missing values with zero or silently discard timezones.

## Operational data flow

```mermaid
flowchart TD
    accTitle: Operational data flow and responsibility boundaries
    accDescr: App coordinates adapters, store, analysis and model. Sources become canonical assets and frozen inputs, analysis prepares forcing, model runs MGB and decodes results, and app requests publication through store.
    sources[Providers and saved source files] --> chua[Chua: acquire and decode native data]
    chua --> intake[adapters: map native values and source receipts]
    intake --> assets[store: reusable canonical assets]
    defaults[TOML defaults and session experiments] --> select[app: resolve selection and effective settings]
    assets --> select
    select --> frozen[store: freeze and index selected input values]
    baseline[Reviewed model and calibration inputs] --> frozen
    frozen --> forcing[analysis: QC, edits and canonical forcing]
    forcing --> model[model: serialize inputs and execute]
    model --> engine[External MGB numerical engine]
    engine --> decode[model: validate streams and decode outputs]
    decode --> outcome{app: all required outputs valid?}
    outcome -->|Yes| publish[store: publish results and rainfall generation]
    outcome -->|No| failed[store: retain attempt manifest and diagnostics]
    publish --> reports[analysis: diagnostics and report rendering]
    publish --> interfaces[CLI and desktop: display selected results]
```

Arrows describe data movement, not additional module dependencies. App
coordinates cross-owner stages through the ownership boundaries above.
Reviewed model and calibration inputs travel with frozen inputs; numerical
simulation remains in the external executable. The engine contract defines
supported checkpoint capture and restart behavior.

| Decision | Owner | Reason |
| --- | --- | --- |
| Which data, edits, settings and scenarios enter a run? | `app` | Selection policy belongs to the workflow, independent of provider parsing and storage |
| How are canonical files validated, indexed and published? | `store` | One owner controls integrity and file lifecycle |
| How do observations and forecast grids become forcing? | `analysis` | Scientific transformations can run on explicit values without provider or storage access |
| How are inputs serialized and engine outputs interpreted? | `model` | Engine format and execution mechanics stay together |
| Is a complete attempt ready to become active? | `app` | Success and failure policy spans all requested scenarios and outputs |
| How is the new generation made visible? | `store` | Atomic publication and retirement are persistence responsibilities |

Supported layouts and formats live in the [workspace contract](contracts/workspace.md#operating-layout),
input retention in [input sets](contracts/inputs.md), and the operator execution
sequence in [operations](contracts/operations.md#run-from-a-workspace).

## Application sessions and the assistant

App owns the process-local session for an explicitly selected workspace. It
holds the configuration selection, the viewed run, and the current run
parameters. Reads of active artifacts hold a shared cache lease for their full
duration. Publication waits for those readers, replaces the flat cache under an
exclusive lease and commits its active reference. Run parameter proposals apply to the same
session and revision, with updates serialized against job admission.

Saved assistant conversations are local application state, separate from regional
operational records, so browsing an inspect-only workspace does not require
initialized acquisition assets. Store owns their persistence. Agent working
directories remain isolated per conversation; connection credentials are ephemeral.

The assistant uses ACP for agent interaction and an MCP connection scoped to
the conversation. App owns dispatch and uses the same run parameters as
operators. Operator approval applies proposed parameter changes to the open
form. See the [assistant contract](contracts/assistant.md).

## Operational data decisions

Canonical station samples occupy immutable NetCDF files. Typed relational tables
in SQLite own their catalog, scientific revisions, metadata and acquisition
coverage. Metadata updates preserve changed entities without rewriting sample
files or retaining serialized documents. Shared file objects also retain
canonical NetCDF grids and other input files. Store owns
registration, immutable input identities and atomic publication. Acquisition
and review publish new revisions; retained runs select the original values.
The pure Rust GeoPackage reader remains a spatial capability. Independent exports
include selected data and require a matching installed engine for replay.

TOML owns routine defaults; app's shared session owns experiments and revisioned
job admission; run manifests own resolved values and input references. Historical
attempts retain their manifests. Active results and registered inputs have
independent lifecycles. Derived forcing and scenario grids are disposable.

Geometry and CRS readers are store capabilities using the pinned Terrio vector
integration. Analysis derives upstream membership from validated model topology and local areas, not map-coordinate
area estimates. Reference CSV adapters parse values; app resolves explicit station
identities and store replaces references transactionally. Read-only opens never migrate. See the [spatial](contracts/spatial.md) and
[reference-level](contracts/observations.md#station-reference-levels) contracts.

Observation replacements preserve raw measurements and support a point or a
[start,end) period, with an absent end meaning indefinitely. Explicit exclusion instructions mask observations. Automatic precipitation flags mask raw rainfall in the
final observation view before replacements; ordered selected instructions apply with last match winning.
App selects a base and ordered working-grid edits for each scenario. The run
manifest owns the resolved base identity and edit values. See [scenario selection](contracts/operations.md#scenarios).


Canonical timestamps use the operation's timezone, recorded in artifact metadata.
Forecast normalization converts source UTC timestamps into that convention while
preserving source cycle and interval provenance. This keeps canonical observation,
forcing, and result times aligned with the operation.

### Level reference and analysis corrections

Store persists fixed station-offset records alongside station metadata. Records
are keyed by station and identify the supplying model mini-basin, signed offset
in metres, and provenance. Different stations may share a mini-basin and have
different offsets. Missing offsets remain unknown; explicit zero is valid.

App resolves each scenario's fixed references at chart loading: station level
is unrounded engine level minus signed offset, converted to centimetres for the
consumer. Model preserves ordinary engine levels in metres in the single
simulation dataset. Station observations retain signed integer centimetres;
result values and offsets retain their full floating precision. Missing mappings
remain unknown and explicit zero remains valid. Raw streams are temporary
conversion inputs, not permanent duplicate results.

Fixed reference conversion belongs to result loading. Analysis may separately
apply observation-based AR(1) to flow or level series for comparisons and reports;
it does not rewrite canonical simulations or the frozen reference metadata.
See [analysis and bulletins](contracts/saved-data.md#analysis-and-bulletins).

## Dependency and Rust safety policy

The [repository rules and exceptions](contracts/rules-exceptions.md#rust-safety-and-dependency-policy)
own Rust safety and dependency policy. Store's private NetCDF adapter maps the
supported scientific schemas, dimension scales and typed metadata onto
`rust-hdf5`, which supplies typed reads and compressed window writes in Rust.
The same dependency supplies incremental mask I/O. Chua owns raw provider
decoding; Terrio supplies the spatial integration. The scoped exception for
Chua's native dependency closure is owned by the repository rules and does not
change the application's canonical scientific-array I/O boundary.
The [dependency qualification rules](contracts/rules-exceptions.md#rust-safety-and-dependency-policy)
apply to the complete resolved graph and actual platform linkage.
OS and graphics integration use safe APIs. The ownership and execution lifecycle
in this document apply equally to dependency wrappers and application code.

## Enforcement

Rust privacy protects owner internals. Cargo's `unsafe_code = "forbid"` lint
enforces the owned-code restriction in the repository rules. Dependency compliance additionally
requires the source and feature review described in the repository rules.
The [architecture test](../tests/architecture.rs) enforces these source boundaries:

- Every Rust source under `src/` belongs to a declared owner, the root facade, or
  an interface (`main.rs` or `bin/`). Conditional code is checked too.
- Cross-owner references use explicit `crate::<owner>` paths and obey the table
  above. Relative paths stay within their owner; cross-owner glob imports are
  forbidden. Interfaces use intended public `mgb_ops` APIs.
- The root facade contains only owner module declarations and explicit public
  re-exports. It contains no workflow code or wildcard re-exports.
- Inside an owner, public re-exports expose items from its own private submodules
  through `self::<private_module>::<item>`. Imported foreign items cannot be
  republished to disguise a forbidden dependency.
- Paths in supported macros and attributes are checked. Unsupported constructs
  and generated source are rejected rather than silently left unchecked.

Run `cargo test --locked --test architecture` independently or as part of
`cargo test --locked`.
See the [development checks](../README.md#development) for the full local
validation commands.
The gate checks bounded source syntax, not behavioral ownership or execution
lifecycle correctness; review and behavior tests must cover those responsibilities.
Checker allowlists, parser mechanics, supported syntax, and known limitations stay
beside the test. Extend its checks and fixtures when adding needed syntax, without
weakening the ownership rules to accommodate a bypass.

## Execution lifecycle

Saved preparation and execution follow these rules:

- At startup, app freezes actual selected observations, forecasts, corrections,
  settings, calibration, geometry, initial state, and station offsets, and records
  executable identity.
  Store retains values or immutable versions, not merely selectors, mutable paths,
  or hashes without retained data.
- Later acquisition or editing creates new registered versions without changing
  prior references. Portable exports independently retain the selected inputs and
  regenerate forcing with a matching installed engine.
- Model stages canonical outputs. App owns execution status, overlap/failure policy,
  and scenario-set coordination; store owns persistence and file lifecycle.
- Each workspace publishes a single active generation containing results and
  rainfall from the same validated execution. Inundation products extend that
  generation. Store owns atomic publication and file retirement. App decides
  when to commit based on all requested scenarios and required outputs.
- `runs/<id>.toml` alone owns recipes, selected dependencies and outcomes.
  Independent scenario recipes pin their own scientific selections. Temporary
  preparations and portable metadata catalogs are checked projections, never
  permanent alternative recipe authorities.
- The working experiment is flat `cache/<scenario>/`. App requires an explicit
  retain/discard decision for the reviewed active ID before replacement; store
  waits for whole-read leases and coordinates durable publication/recovery.
- Retention pins recipes and necessary shared inputs. Results/reports remain
  disposable; independent bundles retain results when requested. Explicit
  pruning follows active and retained graphs, protects archival observed data,
  and journals admitted deletions for interrupted cleanup.
- Model uses bundled engine-role definitions consistently. One selected geometry
  defines catchment identities and ordering for all selected scientific inputs;
  nested inputs and checkpoint companions travel with the frozen selection.
  Each scenario executes once over ordinary complete forcing. Model maps the
  canonical interval-ending axis to engine interval starts and maps output rows
  back to their physical interval ends. App interprets historical/future segments. Canonical unrounded
  simulation data feeds chart-time station offsets, maps and reports; engine
  output streams are temporary conversion inputs.

The [operation contract](contracts/operations.md) defines prepared snapshots,
isolated execution and the active cache. App owns cancellation
and progress. Model stops and reaps its owned child processes using an explicit
cancellation signal. CLI uses `ctrlc` for portable SIGINT delivery to that shared
control, rather than asynchronous signal handling inside the engine layer.
State capture and the
limits of restart support are described in [forcing and state](contracts/saved-data.md#forcing-state-and-calibration).
