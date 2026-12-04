# Chua acquisition and MGB Core integration

This increment replaces provider acquisition with a Chua library dependency and
replaces the regional numerical-engine adapter with MGB Core's committed river
extension protocol. It builds on the
[workspace data contract](workspace-data-and-model-contract.md) and its
[broader plan](../plans/workspace-data-and-model-contract.md). Supported behavior
belongs in the contracts; ownership belongs in the architecture; scientific
qualification belongs in references.

## Delivery status

Both implementation branches remain under review. The clean committed engine
has passed its direct six-hour regression; source, binary and fixture identities
and the limits of that check belong in the
[engine qualification record](../../references/regression/river-engine.md).
Application-driven execution and replay, the final Chua dependency, integrated
default and desktop validation, and release handoff remain pending.
The existing workspace qualification remains evidence for its recorded source
and engine, not evidence for these replacements.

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

## Remaining acceptance

- Replace every supported provider path through the Chua dependency, including
  saved-source imports. Preserve time, unit, completeness, duplicate,
  missingness and paired-component contracts. Qualify independent provider
  publication, retry/reuse, revised sources, partial failure and cancellation.
- Preserve typed per-source receipts, immutable selections and replay after
  download removal. Clear stale automatic rainfall flags on changed samples.
  Verify interrupted publication and unsuccessful-request coverage behavior.
- Review the final default and desktop dependency graphs, native implementation
  sources and build scripts. Distinguish graph resolution, Linux linkage and
  runtime checks from unverified Windows behavior.
- Exercise modern engine inspection, nested input capture, scenario-specific
  preparation, complete-axis execution, decoding, retention and portable replay.
  Check catchment ordering, interval-start/end translation, signed hydraulic
  values and explicit site semantics against a clean build of the target.
- Capture complete checkpoint sets. Enable restart only after application-driven
  continuous/split comparisons qualify it; otherwise reject it explicitly.
- Reject Muskingum–Cunge execution while the canonical result requires hydraulic
  levels: the committed engine does not compute those levels in that mode.
  A future flow-only capability needs its own contract and qualification.
- Review both changes and resolve shared configuration, recipe, documentation
  and test interactions before merging. Run required locked default and desktop
  checks on the integrated state, then build both release binaries, verify the
  CLI and report actual desktop startup and platform limits.

The existing station-file follow-up and unrelated workspace review gaps retain
their status in the workspace implementation specification. New integration
evidence does not silently close them.
