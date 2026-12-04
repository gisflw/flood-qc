# Chua acquisition and MGB Core integration

The [collection-input refactor](chua-run-inputs.md) supersedes this document's
provider acquisition and Chua-rainfall freezing requirements. Its status and
remaining acceptance apply to the new collection route; the implementation and
provider evidence below describe the preceding increment.

This increment replaces provider acquisition with a Chua library dependency and
replaces the regional numerical-engine adapter with MGB Core's committed river
extension protocol. It builds on the
[workspace data contract](workspace-data-and-model-contract.md) and its
[broader plan](../plans/workspace-data-and-model-contract.md). Supported behavior
belongs in the contracts; ownership belongs in the architecture; scientific
qualification belongs in references.

## Delivery status

The acquisition and engine implementations passed combined validation. The Chua
prerequisite is merged and the dependency is pinned to that committed source.
Formatting and all-target Clippy with warnings denied passed for both default and
desktop features. The full default suite passed 227 tests with eight explicitly
ignored checks; the desktop suite passed 302 with eleven explicitly ignored.
Neither suite had failures. The real Ops engine qualification also passed
separately. The
[engine qualification record](../../references/regression/river-engine.md)
owns source, binary and fixture identities and scientific limits.

Both Linux release binaries built. Release CLI version/help and fresh workspace
initialization passed. Actual release inspection confirmed native SQLite, codec
and crypto symbols and resolved dynamic dependencies, including the C++ runtime.
The [startup and platform limits](#qualification-and-capability-limits) remain
explicit.

The earlier workspace qualification remains evidence for its recorded source
and engine; it does not qualify these replacements.

## Integration boundaries

- Chua supplies provider transport, native parsing and reusable temporal
  operations. Ops registers immutable canonical inputs and owns downstream QC,
  operator corrections, selections and replay. Chua's mutable collection is not
  the authority for frozen run inputs.
- The Chua prerequisite exposes batches, transient source receipts, execution
  controls and precise partial outcomes without introducing a persistent
  provenance subsystem. Ops retains real source identities after downloads are
  removed and publishes coverage only with committed canonical data.
- The approved native-dependency scope is limited to the audited Chua closure.
  The repository rules own the exception and its limits. Owned Rust continues
  to forbid unsafe code.
- The engine target is committed
  `d0d82d91cd116ffc5e1d7a774e699aeb9e927ebe`. Uncommitted engine work is excluded.
  Regional adapter replacement is intentional: old engine definitions and
  incompatible input layouts fail explicitly, without conversion or fallback.
- Flow sites require explicit new configuration distinguishing local
  assimilation targets from downstream hydraulic conditions. Existing
  substitution mappings do not silently acquire a different scientific meaning.

## Completed acceptance

- ANA XML, BNDMET rain/wind, ONS, IMERG Early, ECMWF and NOAA acquisition and
  saved native-source imports use Chua. Provider-specific fixtures exercise time,
  unit, completeness, duplicate, missingness and paired-component behavior.
  Application publication checks cover retry/reuse, revised sources, partial
  failure and cancellation; these do not establish live-provider coverage.
- Typed per-file receipts and native forecast intervals survive disposable source
  removal. Independent source imports reuse matching local facts; frozen
  selections retain their original identities and native bytes during portable
  import, including into a workspace with an independently registered equivalent.
- Revised rainfall clears automatic flags only for changed samples. Unchanged
  samples retain their flags and frozen historical revisions retain both their
  earlier value and flags. Registration, review and subsequent QC recomputation
  passed. Interrupted publication and unsuccessful-request coverage checks passed.
- Incompatible registry structures are rejected on open. The integrated checks
  cover missing tables, renamed or extra columns and old level-edit constraints;
  this is structural validation, without schema versions or migration.
- The locked default and desktop dependency graphs, implementation sources and
  native build scripts were reviewed for Linux GNU and Windows MSVC. The Turso
  Aegis route selects its Rust implementation. Graph resolution does not establish
  linkage or runtime behavior; existing unrelated crypto deviations remain open
  under the [dependency rules](../../docs/contracts/rules-exceptions.md#rust-safety-and-dependency-policy).
- Modern inspection, nested input capture, scenario-specific preparation,
  complete-axis execution, decoding, retention and portable replay passed.
  The clean target binary qualifies all 8,649 catchments over six hours, exact
  independently decoded flow/raw-level/signed-HAND values, chart datum arithmetic,
  all four intermediate checkpoint payloads and replay after original-source
  removal. Synthetic rainfall and direct engine evidence remain distinguished
  from live acquisition and operational hydrological validation.
- Shared registry, forecast identity, configuration, recipe, forcing and
  documentation interactions have been reconciled. Checkpoint capture maps native
  labels once to qualified physical timestamps and preserves complete companions.

## Qualification and capability limits

Desktop startup was attempted with an isolated fresh workspace and settings. It
reached window initialization, then failed because no X11 or Wayland display was
available. This does not qualify graphics behavior. Windows and operator graphics
hardware remain unqualified; resolving their dependency graphs is not execution
evidence.

Restart consumption remains disabled until an application-driven continuous/split
comparison qualifies it. Initial checkpoint capture is rejected because the
committed engine overwrites that payload. Muskingum–Cunge execution is rejected
while the canonical result requires hydraulic levels, which that engine path does
not compute. A future flow-only capability needs its own contract and evidence.

Earlier regional engine definitions, old model layouts and prior substitution
mappings have no conversion or fallback. Fresh compatible registries, reviewed
modern model inputs and explicit hydraulic-site setup are required. Credentialed live
provider coverage, a complete NOAA forecast schedule, long regional runs and
numerical equivalence to the historical regional engine are not claimed.

The existing station-file follow-up and unrelated workspace review gaps retain
their status in the workspace implementation specification. New integration
evidence does not silently close them.
