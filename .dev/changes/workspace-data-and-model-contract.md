# Workspace data contract implementation

The [collection-input refactor](chua-run-inputs.md) supersedes this document's
provider acquisition and Chua-rainfall freezing requirements. Its status and
remaining acceptance apply to the new collection route; the implementation and
provider evidence below describe the preceding increment.

This specification covers all seven deliverables of the
[workspace data and model plan](../plans/workspace-data-and-model-contract.md).
It is the authority for delivery status and remaining acceptance requirements,
with validation distinct from platform and operator acceptance. Supported
behavior remains in the contracts; lasting ownership decisions remain in the architecture. This is
the application's own implementation. Legacy sources and frozen cases provide
references and scientific evidence, not a requirement to reproduce their design.
The external MGB executable remains the numerical engine.

This specification retains the workspace foundation and its outstanding
station-file follow-up. The
[Chua and MGB Core increment](chua-and-river-engine-integration.md) owns the
current acquisition and engine replacement status and acceptance. The regional
engine and provider qualifications below describe their recorded implementation;
they do not qualify those replacements.

## Delivery status

All seven deliverables are implemented in the working tree. The completed paths
replace the earlier station-only foundation; that earlier fresh workspace did
not qualify this contract. The new [regional qualification](../../references/regression/registry-storage.md#complete-workspace-contract)
uses this implementation, full ordinary execution and the flat workspace.

The NetCDF/HDF5 dependency consolidation is implemented in the working tree;
its qualification is recorded in the [follow-up status](#station-file-management-and-netcdf-consolidation).
Stable appendable station files remain pending. The earlier regional engine run
does not by itself qualify this I/O change, the station-file follow-up or an
upstream Terrio contribution.

| Deliverable | Implementation | Acceptance evidence |
| --- | --- | --- |
| 1. Canonical intake | Station revisions, paired wind/scalar station NetCDF, IMERG UTC-day registration, flat typed forecast catalog; temporary provider downloads | Provider normalization and publication fixtures, revised/repeated values, missingness, source identity, cancellation and process-interruption tests; fresh live ANA intake |
| 2. Objects and working area | Flat observed/forecast/model objects and cache/scenario files; one permanent run authority | Actual SQLite/NetCDF and directory inspection; retention, pruning and portable replay |
| 3. Engine definitions and geometry | Bundled regional role definition across inspection, capture, adapters and replay; generated aliases from one geometry | Alternate-name fixture; minimal regional baseline and independent ordinary-stream comparison |
| 4. Complete scenario execution | One ordinary full-axis run per scenario, independent selections, historical-only support | Independent scenario replay tests; actual historical-only and forecast-interpreted regional executions |
| 5. Simulation dataset and consumers | Unrounded metre levels, offsets on chart read, raw stream disposal, shared rainfall and inundation consumers | Consumer suites; exact regional flow/level/depth comparison against an independently executed engine |
| 6. Experiment retention | Explicit API/CLI/desktop/automation choice; flat publication/read leases; durable cache/prune recovery; capture/export | Stale-choice and concurrent-reader checks, subprocess crash boundaries, repeated recovery, prune/replay and portable-input bundle regression |
| 7. Other variables | BNDMET wind, satellite observations and signed declared scalar station/grid intake | Paired wind and signed temperature fixtures with zero, missingness, bounds/statistics and provenance revisions |

Current automated validation and runtime measurements are recorded under
[test-suite simplification](#test-suite-simplification). Ordinary test success
establishes neither external-provider qualification nor graphics/platform evidence.
The separate regional qualification covers complete ordinary execution, portable replay, state capture and resource
measurements. Independent scenarios also pass export, deletion of the entire
original workspace, receiver replay, pruning and another export.

Both desktop-enabled release binaries built and the CLI passed version/help
checks. Desktop startup reached window initialization but could not open a window
because no X11/Wayland display was supplied. Operator graphics hardware and Windows
remain unverified. Incremental debug artifacts are retained for development.
Live BNDMET/ONS/IMERG and new temperature providers are not claimed by fixtures;
future provider-specific integrations, new interpolation recipes and forcing
remain outside this plan. Existing frozen expectations were preserved, including
the documented historical execution-environment discrepancy.

## Test-suite simplification

Ordinary integration suites share one executable, use smaller scenario fixtures
and reuse the compiled engine fixture. The design cleanup removes retired-product
and old-preference fixtures, source-text and exact dependency-version guards,
duplicate execution paths and timing-dependent cancellation tests. Scientific
checks now assert expected fixture values; the controlled cancellation test
verifies that the previous active result survives a cancelled replacement.
Runtime behavior, storage formats and frozen scientific expectations are unchanged.

Locked desktop validation passed with 283 tests and ten explicit ignored checks,
including all 11 architecture tests. Desktop Clippy with warnings denied,
formatting and a targeted default-feature preparation check passed.
The full desktop command took 2m52s with a warm build cache; its integration
section took 2m17s, so durable filesystem workflows remain the main test cost.
No external regional/provider or graphics qualification was repeated.
The [validation rules](../../docs/contracts/rules-exceptions.md#validation-and-evidence)
select the applicable default or desktop sequence, with both configurations
required for dependency, feature or build-configuration changes.

Before this design cleanup, the initial build consolidation reduced local default
build/test time from 14m02s to 4m25s and generated executable size from 24.3 GB to
4.5 GB. That comparison reused warmed source/build-script caches; it does not
establish another machine's speedup. The current timing also benefits from the
preserved incremental cache.

## Review acceptance gaps

One correctness gap remains from the workspace foundation review:

- Initial run-ID reservation creates `runs/<id>.toml` before writing and
  syncing its contents. Interruption or a write failure can leave an incomplete
  record which subsequent cache recovery cannot parse, blocking execution and
  pruning. Publish the initial record atomically and qualify interruption before
  its contents become durable. The existing reservation test covers only a
  fully written record. A disposable empty-record probe reproduced pruning's
  parse failure.

The revised-rainfall automatic-QC finding is resolved by the
[Chua integration](chua-and-river-engine-integration.md). Its acceptance evidence
is recorded there; the run-ID reservation finding remains open.

## Canonical intake and publication

All intake follows acquisition, normalization and automatic registration.
Downloaded XML, CSV, GRIB and HDF responses are disposable; preserve their
identity, checksum, byte length and request provenance without a dangling path.
User-supplied import files remain untouched. A canonical dataset becomes
selectable only after its validated files and typed catalog records publish
durably. Interruption must not expose a partial dataset or mark an incomplete
request as covered. Successful independent station/provider datasets survive a
sibling failure or cancellation, with precise outcomes in the report.

Store station and observed-grid NetCDF directly in `assets/objects/observed/`
and forecast NetCDF directly in `assets/objects/forecast/`, with descriptive
immutable file identities. SQLite owns typed catalog, scientific revision,
coverage and provenance relationships. Model inputs belong directly under
`assets/objects/model/` in their required scientific formats; they are not all
NetCDF. Do not add a directory or metadata document for each canonical file.
Retain the existing no-schema-version, no-storage-converter and typed SQL rules.

Publication must verify dimensions, coordinate order, types, units, interval
bounds, operation timezone, finite valid payloads and explicit missingness.
Distinguish a valid zero, an explicit missing sample and an absent station row.
Preserve sparse station labels and scientific precision. The common intake
description must identify variable, units and station/grid support without
assuming every meteorological value is nonnegative accumulated precipitation.
Define actual variable schemas before accepting them; an unvalidated generic
payload does not implement a variable.

### Station storage and ANA

Implemented: station files hold bounded batches of sparse local labels, f64 rain
and flow, i32 centimetre levels and validity masks. SQLite indexes their series,
revision, time bounds and file identity. Metadata edits do not rewrite samples.
Writable recovery reconciles interrupted object installation against committed
catalog rows. Snapshots include adjacent objects and publish the catalog last;
exports retain those dependencies, and pruning protects archival observations.

ANA now downloads into temporary storage, normalizes hourly readings and
publishes station samples, coverage and provenance together. CSV import preserves
the supplied source. Existing selection, quality control and correction behavior
continues to apply; see [ANA acquisition](../../docs/contracts/acquisition.md#chua-station-rainfall)
and the [observation schema](../../docs/contracts/observations.md#data-model).

### Station-file management and NetCDF consolidation

Implemented locally: canonical station, scalar/wind, grid, forcing, simulation,
flood-source and mask I/O uses the pinned `rust-hdf5` dependency. The IMERG
adapter uses it for raw provider HDF5. Native `netcdf` and Terrio's
`netcdf-hdf5` feature are removed, including their test-fixture routes. Terrio
continues to supply GRIB, GeoTIFF, vector, rasterization and CRS capabilities.
The schemas, scientific values and current immutable station batches remain
unchanged; no application storage migration or converter is introduced.

Store's private schema adapter validates numeric types, dimension-scale identities,
coordinate order, units, fill and masks. New files finalize before create-only
publication. Regional masks retain compressed window writes, partial edges,
unwritten fill and all three resolutions without a whole-mask or encoded-file
buffer. The backend owns encoding, chunk indexes and compression. The adapter
covers the application's flat canonical NetCDF-4 profile, rather than arbitrary
HDF5 layouts.

The [upstream Terrio plan](../plans/terrio-netcdf-hdf5-upstream.md) covers one PR
for the complete capability: creation, compressed window writes, supported
reopen/append, streaming output, applicable bindings and validation. Independent
fixtures and resource measurements can proceed alongside implementation; there
is no prerequisite PR chain. Terrio should reuse its existing metadata readers
rather than adopt the local bridge. The upstream PR is open; review, merge and
application adoption remain pending, as recorded in that plan.

Independent netCDF-C and h5py checks passed for application-produced canonical
formats, retained ANA station files and every regional mask pixel at all three
resolutions. The complete frozen four-scenario mask regression also passed with
unchanged expectations.
The [I/O qualification record](../../references/regression/registry-storage.md#rust-netcdfhdf5-io-consolidation)
owns fixture coverage, scoped counts, measured resource tradeoffs and
independent-decoder identities.

Required default and desktop checks passed, as recorded in the
[delivery status](#delivery-status). Windows and desktop graphics remain
separate acceptance.
One provider's fixtures or a direct backend probe do not qualify another
provider or its full registration path.

The requested station-file follow-up still replaces per-intake files with one
stable NetCDF per series: append new timestamps, keep unchanged repeats a no-op,
and preserve selected revisions when adding corrections. It requires SQLite
batch/record-range indexes, sliced selection, connection reuse, consistent
snapshots/exports, file/catalog interruption recovery and retained selections.
Physical backend append probes do not implement these application semantics.
Current immutable whole-file identities/checksums must be addressed explicitly
before that redesign. It remains outside this I/O dependency increment.

The application's NetCDF/HDF5 routes use one direct dependency. The desktop's
`rsplot` still brings a separate older rust-hdf5 version, and Terrio's core
raster dependency brings `wbhdf`; neither supplies application NetCDF I/O.
This is not a claim of one HDF5 implementation throughout the resolved graph.
The current contracts establish no classic CDF-1/2/5 input requirement; those
formats are outside this HDF5-backed canonical profile.

### Readable scientific filenames

The [workspace filename policy](../../docs/contracts/workspace.md#operating-layout)
is implemented across station batches, generic observed datasets, model inputs,
forecast publication and portable captures. Checksums and scientific revisions
remain registry metadata. Existing object identities remain stable while the
catalog records readable file locations. Registration reuses verified inputs and
allocates collision suffixes only when a name is occupied.

Forecast recovery, snapshots, pruning and receiver registration resolve the
catalogued filename. New portable IMERG members follow selection order instead
of using object IDs as filenames; retained reads resolve their catalog bindings
without filename-format dispatch, including per-scenario paths. Station
publication is create-only; recovery
removes an uncommitted payload only when it is the staged file, preserving an
unrelated file that occupied the requested name.

The required checks passed as recorded in the [delivery status](#delivery-status).
Fixtures cover occupied and missing catalogued filenames, unchanged intake,
metadata-only provenance changes and retained station values. Process
interruption checks preserve pre-existing files at every generic/forecast
publication boundary. Forecast bundle replay into an occupied receiver, another
export and a second replay pass. IMERG catalog-binding fixtures cover ID-named
and arbitrary readable members at root and scenario scopes, rejecting changed
payloads; the end-to-end IMERG replay also passes.

Preserved workspaces remain untouched. The earlier regional scientific
qualification was not repeated for this naming follow-up. No storage converter
or migration is added.

### Other dependencies in the Rust consolidation follow-up

The [dependency rules and existing deviations](../../docs/contracts/rules-exceptions.md#existing-deviations-without-approval)
remain authoritative. NetCDF replacement alone does not remove AWS-LC or ring:
the resolved desktop graph also enables reqwest's provider through `walkers`.
Both existing Linux release binaries contain AWS-LC symbols; dynamic-library
inspection alone cannot establish a Rust-only application closure.

[rustls-graviola](https://docs.rs/rustls-graviola/0.4.0/rustls_graviola/) is a candidate provider that requires no C compiler, while using
Rust, assembly and CPU intrinsics. Evaluate supported operator CPUs and safe
failure on unsupported hardware. A coordinated change would select provider-free
TLS features in reqwest and lettre, address `walkers`' provider-enabling feature,
and initialize the chosen provider for library, CLI and desktop callers. Preserve
certificate/hostname verification and trust behavior. No provider replacement
is implemented or qualified. Acceptance needs HTTPS acquisition, desktop tiles,
SMTP TLS/STARTTLS and failure cases, plus resolved feature/source/build-script
and actual linkage audits on Linux and Windows, including build/test dependencies.

### BNDMET / INMET

Acquisition now registers station rain revisions and paired wind NetCDF directly.
Raw responses occupy disposable temporary storage. Preserve the established
normalizers through this publication path. Preserve station identity, coordinates when available,
requested dates, product codes, coverage and revision provenance.

For rain, preserve the established I175 hour-ending sum in millimetres,
identical-reading deduplication and conflicting-reading failure. For wind, retain
I111 speed in m/s and I113 direction in degrees with the same source instant;
an absent component makes the vector missing, while valid zero remains valid.
Declare the NetCDF component representation, angular convention and missingness
before replacing wind TOML. Do not average direction as an ordinary scalar.
Preserve bounded request windows, timezone handling, cancellation and per-station
partial outcomes. Credentials must never enter canonical files or reports.

### ONS hydraulic observations

Acquisition now automatically registers immutable canonical flow series
with distinct reservoir and inflow/outflow identities, m³/s units and retained
request/source revision provenance. Preserve signed inflow, valid zero and
explicit missing values. Keep the established São Paulo 23:59-to-next-midnight
normalization and report unexpected non-hourly labels and conflicting duplicate
hours. Provider revisions must not change already selected data.

Acquired hydraulic observations and operator reservoir-release schedules have
different provenance. Keep their identities and selection precedence explicit;
registration must not silently turn a measured outflow into a future schedule.
ONS meteorological forecast products remain outside scope.

### IMERG observed grids

Acquisition now publishes complete UTC days independently and discards CMR/HDF
downloads. Each acquired day validates 48 half-hour source identities and bounds.
Manual canonical imports remain an explicit user-source workflow.

Retain Early Run V07 granule identities and checksums, source UTC intervals,
spatial coordinates, crop and operation timezone. Preserve hourly depth as the
sum of two half-hour mm/h rates multiplied by 0.5 hours, explicit bounds and
per-cell masks. Either half missing makes the hourly cell missing; a missing
granule or changed grid must not publish a purported complete dataset. A revised
product creates another immutable object. Retained source metadata must be
sufficient to identify both half-hour contributions after their HDF files are
removed. Keep missing cells distinct from missing requested coverage.

### ECMWF and NOAA forecast grids

Both providers now register flat forecast NetCDF payloads in the shared typed
SQLite catalog. Original GRIB/NetCDF provider downloads are temporary. Preserve provider/model/product, source
UTC cycle, native intervals, grid/crop, operation timezone and source identities.
Revised cycles coexist with earlier versions; verified reuse and explicit
refresh must not mutate previous selections. Delete acquired provider payloads
only after canonical publication, without requiring them for reuse or replay.

Keep established normalization semantics: ECMWF metres become millimetres,
NOAA kg/m² totals are millimetres, start-zero cumulative fields are differenced,
rolling fields are excluded from that differencing, and lead zero supplies an
initial cumulative state. Preserve missing operands, finite negative-difference
clipping and processing provenance. Reject conflicting duplicates, infinities,
changed grids and inconsistent product/cycle metadata. Validate native lead
coverage and requested crop before reuse. Provider fallback and request pacing
remain acquisition concerns, separate from model execution.

### Temperature and future variables

The common scalar-station API now accepts signed temperature with declared units,
time support, ranges, bounds and masks. No live temperature acquisition provider
is claimed. The BNDMET precipitation parser is not reused for signed variables.
The grid API validates interval-ending support, ranges, masks and declared
mean, accumulation, minimum or maximum statistics. A signed temperature grid
fixture covers negative values, zero, missing cells and provenance revisions.

Provider/product choice, source units, aggregation and concrete schema require
their own fixtures and specification before a new integration is claimed.
Qualify the common API with signed temperature and non-rainfall station/grid
fixtures; do not label those fixtures live provider support. This deliverable
covers acquisition through registration. New interpolation recipes, variable
selection into those recipes and temperature forcing remain outside this plan.

## Run authority and scenario inputs

`runs/<id>.toml` must alone own the resolved recipe, ordered observation and grid
corrections, selected input revisions, executable/engine identity and outcome.
Remove `assets/selections/`, its current-selection pointer and permanent separate
recipe copies. A temporary preparation or publication journal may refer to the
run, but must not become another recipe authority. Portable exports must retain
the run and actual dependencies, not rely on a deleted selection manifest.

Resolve workspace defaults and explicit scenario choices once under admission.
Each scenario may select different observations, grids, corrections, geometry,
calibration, hydraulic support, initial state and station-reference metadata.
Freeze values or immutable input identities, not mutable source paths or hashes
whose data were discarded. Do not require scenarios to have equal historical
forcing or model inputs. Shared inputs may be reused when their identity agrees.
Historical-only requests need a complete interval and no invented forecast.
Optional forecast boundaries describe interpretation in app/analysis.

## Cache publication and retention

The scientific working area is literally `cache/<scenario>/` with files directly
inside each scenario and shared scientific inputs at cache root. Publish one
`cache/active.toml`. Do not add per-run directory levels or repeat run IDs in
product filenames. Retain useful diagnostics, optional states, flood products
and spatial derivatives only for distinct purposes. Engine staging stays under
`work/`, separate from immutable registered inputs.

Before replacing an existing experiment, Rust callers must supply retain or
discard and the identity they reviewed. Recheck that identity under the workspace
operation lock; a stale decision fails before destructive replacement. First
publication has no preceding experiment to retain. CLI execution/replay commands
must expose the choice, desktop must obtain it during job admission, and every
automation execution step must configure an explicit policy. The existing keep
results command and desktop retention placeholder do not satisfy this decision.

Retain saves the prior run's reproducible recipe and only additional immutable
inputs needed for replay. Already registered observations/forecasts are reused.
Discard releases the experiment's replay root, while preserving archival
observations and attempt diagnostics. Neither choice creates a permanent cache
archive or registers results/reports as inputs. A generated state becomes a
registered scientific input when selected by a later experiment.

Readers hold a shared cache lock for their complete read. Replacement waits for
readers, then publishes the fully staged experiment under an exclusive lock.
Recover temporary publication bookkeeping before reader admission. Coordinate
operation and cache locks consistently and avoid lock upgrades that deadlock.
Cancellation or failure before commit leaves the prior experiment readable.
Recovery must resolve crashes before and after every directory/pointer commit
boundary without publishing a mixed experiment or leaking registered inputs.

Pruning traverses active and explicitly retained recipes and their immutable
input dependencies, including selected generated states. Unretained attempt
diagnostics do not imply indefinite scientific-input retention. Preserve acquired
archival observations. Reclamation must stop safely on unresolved references;
reader protection and interrupted cleanup remain testable lifecycle requirements.

## Engine definitions and complete execution

Bundle tool-owned per-engine definitions mapping scientific roles to filenames
and declared capabilities. The workspace selects an executable and input folder,
not a filename map. Use the definitions consistently in inspection, capture,
preparation, forcing, calibration, state, execution, output conversion and
inundation. Cover the roles enumerated in the plan. Qualify alternate names with
an engine fixture so hard-coded regional names cannot bypass the definition.

One selected geometry is authoritative. When an engine needs both `Cell.hig` and
`MINI.gtp`, derive or stage its required representations from that same selection
and validate consistent topology, IDs and order. Do not independently select or
edit the two representations. Supply each scenario's other selected model files
through the same role definitions, preserving immutable source data.

For each scenario, generate full-interval ordinary forcing and execute the
engine once. Read complete ordinary flow and unadjusted level, plus optional
depth for supported inundation. Remove `SharedHistory`, forecast workers,
`_prev` decoding and historical-prefix stitching. Forecast interpretation stays
in app/analysis, independent of engine controls.

The qualified regional executable overrides configured mode zero and always
parses `Previsao.meta`. Its adapter must generate that file transiently with
horizon zero and start equal to the final simulation label plus one timestep;
`PARHIG.hig` covers the full interval. A zero horizon with an arbitrary date is
insufficient. Users do not supply or maintain the file. Ignore and discard empty
forecast streams, and require complete ordinary output lengths and finite values.
Direct probes establish the engine route; the production adapter now generates
these transient controls for every complete scenario. See [engine evidence](../../references/regression/rs-hourly/rust-qualification.md#complete-scenario-engine-contract).

State save and restart are separate capabilities: existing evidence qualifies
regional state capture, not restart consumption or alternate routing. Reject
unsupported requests explicitly. State controls must use the scenario interval
without inventing a forecast period. Keep cancellation, owned child reaping,
bounded progress and useful execution diagnostics across the cutover.

## Simulation products and consumers

Publish one `simulation.nc` per scenario containing rainfall, ordinary flow and
unrounded raw engine levels with axes, bounds, units, masks, mini IDs, timezone
and scientific provenance. Preserve source float precision without centimetre
quantization or station offsets. Validate converted arrays before removing raw
time-series binaries. Depth, saved state, inundation masks and spatial
derivatives may be separate products for their distinct purpose; specify and
validate their input relationship to that same simulation.

Remove persistent `station.nc` and duplicate basin-rainfall cache. Loading a
station chart resolves the scenario's frozen station-to-mini mapping and signed
offset, and subtracts it from the unrounded metre level. Unknown offsets remain
unknown; explicit zero remains valid. Multiple stations may use one mini with
different offsets. Apply display rounding only at the consumer boundary and
keep optional AR(1)/analysis corrections separate from fixed reference conversion.

Adapt series queries/CSV exports, comparison and analysis, rainfall charts/maps,
inundation, bulletin/return-period reports, run inspection, sharing and replay,
CLI and desktop together. They must use the chosen scenario's geometry, inputs
and products rather than a global observed branch or stale station dataset.
Historical-only consumers must not require a forecast segment; reports that
specifically require forecast leads must report absent coverage explicitly.

## Acceptance and evidence

- Inspect actual SQLite columns, keys and constraints and actual NetCDF files,
  dimensions, units, types and masks. Verify the flat directory layout, absence
  of permanent provider copies and duplicate recipe/product authorities, and
  untouched user source files. No JSON domain documents in SQL or storage
  schema-version dispatch.
- For each provider above, exercise normalization and publication, retry/reuse,
  revised data, explicit missingness, valid zero, signed values where applicable,
  time boundaries, conflicting duplicates and partial failure. Exercise grids
  independently of station storage. Test provenance/replay after downloads are
  removed, and process interruption around file/catalog publication.
- Run independent scenarios with different observation corrections and model
  inputs, including historical-only and forecast-interpretation cases. Check
  alternate engine filenames, geometry aliases, full ordinary output lengths,
  one invocation per scenario, optional depth/state behavior and child cleanup.
- Exercise retain/discard and stale identity in Rust, CLI, desktop and automation;
  open readers during replacement; terminate at publication boundaries; recover,
  prune and replay retained recipes after original mutable sources are removed.
- Independently compare raw levels, station-reference subtraction, rainfall,
  flow and depth; verify maps, charts, reports, exports, sharing and inundation
  use the same scenario. Record changed execution semantics rather than requiring
  the old forecast-prefix corruption. Keep historical frozen tests unchanged.
- Qualify real workspace acquisition, execution, regional memory/storage/time
  and desktop startup separately from synthetic tests and direct engine probes.
  Distinguish live provider data, saved imports and generated test values. Record
  the engine/runtime identity and Linux, Windows and graphics limits accurately.
- Run the required Rust/desktop checks for corresponding source changes, link
  and content checks for documentation, and the prescribed release handoff.

### Completed foundation evidence

The station foundation passed formatting, Clippy and architecture checks,
201 default tests and 276 desktop tests. Installation/snapshot process-crash
tests cover uncommitted and committed publication, relocation and retry. The
[station-storage comparison](../../references/regression/registry-storage.md#station-netcdf-foundation)
matched the preserved release and repeats for complete raw streams and existing
NetCDF arrays. The known historical frozen-stream discrepancy remains unchanged.
The [engine tests](../../tests/engine_contract.rs) separately passed both explicit
release probes, including all 362 ordinary flow/level/depth rows. These checks
qualified that foundation only. The delivery status and new regional
qualification above cover the completed execution and retention paths.

The earlier [fresh-run evidence](../../references/regression/registry-storage.md#fresh-station-netcdf-workspace)
records the station-only subset and copied baseline. It did not qualify the
complete contract; the separate current qualification above supplies that evidence.
