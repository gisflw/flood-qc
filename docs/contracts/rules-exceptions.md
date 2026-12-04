# Repository rules and exceptions

This is the authoritative home for repository-wide engineering rules and their
exceptions. A dependency already present in the tree is not automatically an
approved exception. Record the affected behavior, reason, limits, evidence, and
condition for retiring each exception. An exception does not change unrelated
rules or establish precedent for other dependencies.

## Rule map

| Subject | Authoritative home |
| --- | --- |
| Engineering rules, dependency policy, exceptions, documentation and validation | This document |
| Product scope, module ownership, allowed dependencies and execution lifecycle | [Architecture](../architecture.md) |
| Supported commands, configuration, file formats and operator behavior | [Workspace](workspace.md) and the other documents in this directory |
| Desktop time presentation and interaction | [Desktop contract](desktop.md) |
| Setup, basic usage and navigation | [README](../../README.md) |
| Agent delegation, local source locations and final build handoff | [AGENTS.md](../../AGENTS.md) |
| Delivery status, gaps and acceptance evidence for active work | The relevant specification under [`.dev/changes/`](../../.dev/changes/) |
| Frozen expectations, scientific provenance and reproduction | [References](../../references/regression/rs-hourly/README.md) and the other records under `references/` |

Keep each fact in one authoritative home and link to it elsewhere. Preserve the
scope of broader plans when specifying one implementation increment.

## Implementation and ownership

Use the shared Rust library for CLI and desktop workflows. The external MGB
executable remains the numerical engine. Follow the architecture's ownership
table and lifecycle rules; add modules only for implemented behavior. Keep core
scientific processing independent of presentation, acquisition orchestration,
and implicit configuration or working-directory selection.

Rust privacy and the architecture gate enforce source boundaries. Keep checker
mechanics, allowlists, supported syntax and fixtures beside the checker. Extend
the checker for legitimate syntax rather than weakening an ownership rule to
accommodate a bypass. Review behavioral responsibility and lifecycle correctness
as well as import direction; passing the syntax gate establishes only its
documented source-level guarantees.

Define schemas, units, interval bounds and missing-value semantics when first
used. Preserve valid zero, unknown values, timezones, original inputs and
scientific provenance. Desktop controls display local times; timezone names and
UTC offsets appear only in the bottom status strip, as specified in the desktop
contract.

## Persistence and reproducibility

Application-owned SQLite data uses typed relational columns, indexed keys,
foreign keys and domain constraints. Do not store JSON documents, serialized
metadata payloads, or opaque serialized domain objects in database columns.
Keep scientific numeric precision, recorded missingness and instruction order.
Use ordinary SQL numbers and NULL; positive and negative zero are equivalent.
Use readable domain tables and natural keys. Do not add database row checksums,
metadata checksums, revision membership hashes or a self-authentication layer.
Checksums identify acquired source files and registered file inputs.
Immutable data revisions identify scientific data; they are not schema versions.

Write application TOML directly from domain types. Use ordinary root fields and
named domain tables. Do not introduce generic record envelopes, intermediate JSON
documents, reserved null tags or a general-purpose null codec. An exclusion is
an explicit domain action; optional metadata is absent when unknown.

Do not emit or require application schema-version fields in SQLite, TOML,
NetCDF or flood masks. Validate the actual required structure, types, units,
relationships and values. Do not add application storage converters, automatic
migrations, compatibility readers, version dispatch or old-layout fallbacks.
An incompatible store fails without migration. External provider/protocol
formats, external standard identifiers, scientific revisions and preserved
frozen-reference evidence retain their own identities and formats.

A workspace has one authoritative operation record per attempt in
`runs/<id>.toml`. Results reference that ID. Recovery bookkeeping is temporary.
For imported canonical/model data, keep enough immutable inputs to replay retained
history, and preserve canonical observations as archival data. Chua station-rainfall
recipes deliberately retain only collection/dataset selectors and edits: replay
reprocesses current collection values, without source revision management or
per-run rainfall snapshots. Portable exports reject those dependencies until
self-contained export is implemented. Explicit pruning may reclaim only inputs proven
unreferenced by the supported retention roots. Verify these requirements against
actual database structure and generated artifacts, as well as behavior tests for
publication, reader retirement, pruning, interruption and replay.

## Rust safety and dependency policy

Owned Rust code must contain no `unsafe`, including library, binaries, tests,
examples and build scripts. Keep Cargo's `unsafe_code = "forbid"`; do not weaken
the lint or move unsafe code into a local helper crate or generated wrapper.
Dependencies may use unsafe internally, but every API called by owned code must
be safe.

Application implementations must be Rust. Direct or transitive dependencies
must not compile, bundle, statically link, dynamically load or call C/C++
application libraries outside the approved exceptions below. A safe Rust API,
vendored build, optional feature or system installation does not itself grant
an exception. The rule covers default and desktop builds, normal/build/test
dependencies, and Linux and Windows targets.

Review the resolved feature and dependency graph, implementation sources and
build scripts when adding, updating or reconfiguring dependencies. Cargo's
package-local unsafe lint does not inspect dependency implementation languages.
Native-link metadata is a useful lead, not a complete inventory: system-library
dependencies and dynamically loaded libraries also need review. Record actual
platform linkage evidence separately from merely resolving its dependency graph.

The dependency rule covers the Rust/Cargo application and its build/test crates.
Independent external reference-capture tools may use recorded native decoders
for scientific qualification. Keep those tools out of the application runtime
and ordinary test prerequisites, and preserve their source and decoder identity
with the reference. They do not grant an application-library exception.

## Approved C-backed exceptions

| Rust/native path | Permitted scope | Reason and retirement condition |
| --- | --- | --- |
| Rust standard library and OS bindings such as `rustix`, `libc`, `windows` and `windows-sys` | Files, processes, sockets, clocks, signals and other platform services through safe APIs | Platform integration is permitted. This does not authorize C-backed application algorithms. |
| X11/XCB, XKB and Wayland bindings, including `x11-dl`, `xkbcommon-dl`, `wayland-sys` and the Wayland logging shim | Native window and keyboard integration through safe APIs, including libX11, libxcb, libxkbcommon and libwayland-client | Required platform integration for the selected desktop backends. |
| `wgpu` platform bindings and graphics loaders, including Vulkan/EGL and Windows graphics APIs | Rendering through safe Rust APIs | Graphics-driver integration is permitted; software-rendering evidence and hardware evidence remain distinct. |
| Direct `chua` dependency → bundled SQLite; Blosc, LZ4, Snappy C++, zlib (including build-only `libz-sys`), Zstd; `ring` and AWS-LC | The audited native closure required by Chua's storage, source codecs and acquisition transport through safe Rust APIs | Explicitly approved for the Chua integration. This does not approve unrelated application transport, SMTP or map crypto routes. Re-audit the locked default and desktop graphs when Chua's pin or features change. Retire each native path when updated Chua features or a qualified Rust replacement removes its requirement. |

Exact crate versions and enabled features are owned by
[Cargo.toml](../../Cargo.toml) and [Cargo.lock](../../Cargo.lock). Ordinary
scientific-array I/O and desktop mask reads continue through Rust. The separately
executed MGB numerical engine is the architectural engine boundary, not an
in-process Rust dependency or permission to add other C-backed application code.

### NetCDF replacement qualification

The former netCDF-C, HDF5 and native zlib mask-I/O exceptions are retired.
Application NetCDF/HDF5 I/O now uses Rust, including incremental compressed mask
output and qualification fixtures. Independent native reference tools remain
permitted only under the separate reference-capture rule above.

When changing scientific I/O dependencies or enabled features, retain
bounded-memory compressed writes, compatible dimensions/scales and typed
metadata, fill semantics and all supported overview formats. Check regional
values, memory, storage and runtime; report resource tradeoffs rather than
assuming that equal filter settings produce identical bytes or sizes.
The [I/O qualification record](../../references/regression/registry-storage.md#rust-netcdfhdf5-io-consolidation)
owns the measured evidence, while the
[inundation reference](../../references/regression/rs-hourly/inundation.md)
owns the numerical expectations. One implementation or platform's tests do not
qualify another. Keep final delivery status in the active specification.

### Existing deviations without approval

These paths outside Chua remain present in the resolved application graph.
Listing them records noncompliance; shared compiled crates from Cargo feature
unification do not extend Chua's scoped exception to unrelated uses.

| Existing path | Native implementation | Status |
| --- | --- | --- |
| Map transport through `walkers`/`reqwest` → Rustls → `aws-lc-rs` → `aws-lc-sys` | AWS-LC C and assembly | Unapproved application-crypto dependency; replacement or an explicit scoped exception remains open. Direct Ops acquisition HTTP was removed in favor of Chua. |
| `lettre` and TLS verification → `ring` | C and assembly crypto primitives | Unapproved application-crypto dependency; replacement or an explicit scoped exception remains open. |

Removing native NetCDF also removes its former deployment-specific DAP,
network, XML and filter-library closure. Continue auditing static and dynamic
linkage: a short dynamic-library list does not establish the absence of native
code. Cargo feature unification still includes AWS-LC and ring through their
existing routes. Windows runtime linkage remains unverified until checked on
Windows.

## Documentation rules

Before writing, establish the responsibilities, relationships, invariants and
non-obvious behavior. Before creating a document, identify its unique reader
need and check for an existing document at the same planning level.

| Location | Content |
| --- | --- |
| `README.md` | Setup, basic usage and navigation |
| `docs/architecture.md` | Lasting scope, ownership, dependency, lifecycle and enforcement design decisions and their reasons |
| `docs/contracts/` | Supported behavior, configuration and formats; this file owns repository governance |
| `references/` | Legacy source maps, frozen expectations, irreplaceable provenance and reproduction |
| `.dev/plans/` | Broader functionality plans spanning implementation increments; retain their full scope |
| `.dev/changes/` | One increment's scope, interactions, delivery status, remaining acceptance criteria and validation |
| `.dev/reports/` | Brief disposable implementation/review records; historical evidence, not architecture or required reading |

A broader plan does not replace an implementation specification. Put an
increment's specification in `.dev/changes/` and link to its broader plan; do
not narrow or repurpose the plan without an explicit request to change it.
Do not create a completion report by default.

Retire plans and specifications after their entire scope is accepted or
abandoned. Acceptance of one increment does not retire its broader plan, and a
specification stays while acceptance is disputed. When retiring temporary
tracking documents, preserve unique durable decisions in architecture, supported
behavior in contracts, and scientific provenance in references. Repair links and
remove temporary navigation. Reports may remain for Git history and later be deleted;
do not move them into permanent documentation.

Keep private helpers, checker allowlists, parser mechanics and test procedures
in code/tests. Omit agent/model names, fixing-round counts, installation
narratives and temporary paths from project documentation. Keep scientific
caveats with the reference they qualify. Do not turn implementation workarounds
into architectural requirements. Resolve links relative to their containing
document and apply these rules to delegated work too.

## Validation and evidence

Use the locked dependency graph and selected toolchain. For Rust changes without
desktop changes run:

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

For desktop changes use this sequence instead:

```sh
cargo clippy --locked --features desktop --all-targets -- -D warnings
cargo test --locked --features desktop
```

Run formatting once for either sequence. Both test commands include the
architecture gate and build the binaries used by integration tests. A separate
architecture invocation or development build is needed only for a focused check.
When changing dependencies, feature declarations or build configuration, validate
both default and desktop configurations; their resolved graphs can differ.
Focused tests are useful during iteration; complete the applicable sequence before
handoff. External engine/data and graphics qualifications remain explicit checks.

Clippy uses its default group plus `dbg_macro`, `todo` and `unimplemented`.
Lint exceptions must be narrowly scoped and give a concrete reason. Documentation
changes require link and content checks; documentation alone does not require
rerunning Rust tests. Graphics tests remain explicit ignored checks.

Update the active implementation specification when capabilities, evidence,
blockers or remaining requirements change. Distinguish planned from implemented
behavior. Legacy applications supply reference material, not an implicit parity
requirement; qualify the behavior specified for this implementation.
State platform evidence explicitly: Linux first; Windows remains unverified
until checked. Prerequisite inspection establishes neither engine execution,
numerical equivalence nor hydrological validity. Preserve frozen comparison
requirements when an execution environment changes; record discrepancies and
limits rather than silently weakening scientific acceptance.

## Sources, experiments and handoff

[AGENTS.md](../../AGENTS.md#sources-and-experiments) records current local source
and external data locations. Preserve legacy sources, operational data,
historical provenance and frozen evidence. Keep large data, binaries and
credentials outside Git. Disposable captures, repeats, probes and validation
experiments, including scripts, logs and review outputs, belong under this
repository's gitignored `runs/`; remove them after review. Preserve accepted
frozen reference artifacts separately.

After validation, follow the [handoff](../../AGENTS.md#handoff): preserve the
incremental debug cache, build both release binaries, and provide working terminal
commands. Perform scoped cleanup only when explicitly requested. Never remove the
entire `target/` tree while it holds external workspaces or frozen data. Report checks and material qualification limits
accurately, and reconcile the local checkout after merging its PRs.
