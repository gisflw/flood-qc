# Agent guidance

Read [the repository rules and exceptions](docs/contracts/rules-exceptions.md),
[README.md](README.md) for setup, [the architecture](docs/architecture.md)
for ownership rules, and [the workspace contract](docs/contracts/workspace.md)
for supported behavior. For the workspace data work, read the
[full plan](.dev/plans/workspace-data-and-model-contract.md) and
[implementation specification](.dev/changes/workspace-data-and-model-contract.md),
including its delivery status and remaining acceptance requirements.

This is an independent Rust implementation, not an ongoing port or migration.
Legacy code is a useful reference for scientific conventions, formats and
operational examples; it does not define this application's architecture or
automatically establish required behavior. Resolve behavior against the current
contracts and explicit user decisions. The external MGB executable remains the
numerical engine; qualify its actual behavior rather than inferring it from
legacy callers or filenames.

## Delegation conventions

Proactively delegate read-only investigations of unfamiliar subjects to sub-agents
when summarized findings are sufficient. Parallelize independent investigations
where practical.

Typical use cases include:
- Exploring unfamiliar areas of the codebase.
- Researching external libraries, technologies and documentation.
- Gathering context before planning or making architectural decisions.
- Building a conceptual understanding of the system before writing architectural documentation.

Sub-agents reasoning set: {6.1 Terra high}

## Documentation and validation

Follow the [documentation rules](docs/contracts/rules-exceptions.md#documentation-rules)
and [validation requirements](docs/contracts/rules-exceptions.md#validation-and-evidence).
Follow the [persistence and reproducibility rules](docs/contracts/rules-exceptions.md#persistence-and-reproducibility).
Keep one authoritative home for each fact. The architecture owns module and
lifecycle decisions; the rules document owns cross-cutting requirements and
exceptions. Update the active implementation specification when capabilities,
gaps or acceptance evidence change. Distinguish completed implementation from
direct engine probes and planned behavior; one provider's tests do not qualify
other providers or their registration paths.
Do not weaken `unsafe_code = "forbid"` or extend a C-backed exception implicitly.

## Sources and experiments

Legacy source maps are in `references/`. Check available worktrees and Git refs
before following old paths; `legacy/python` and `legacy/vbnet` identify the
preserved histories, with `origin/legacy/python` and `origin/legacy/vbnet` refs
available in this checkout. Separate legacy worktrees may be absent. Do not
recreate a legacy runtime as an application requirement. The regional runtime is
`/workspace/mgb-ops/target/rs_hydro_forecast/`; frozen regression artifacts are outside Git at
`/workspace/mgb-ops/target/regression-rs-hourly/` (see [the case record](references/regression/rs-hourly/README.md)).
The preserved regional workspace is `/workspace/mgb-ops/target/workspace/`.
The preserved fresh-acquisition workspace is `/workspace/mgb-ops/target/workspace-fresh/`.
The station-NetCDF fresh-run workspace is
`/workspace/mgb-ops/target/workspace-contract-fresh-20261130/`; its scope and
limits are recorded in the [fresh-run evidence](references/regression/registry-storage.md#fresh-station-netcdf-workspace).
The complete-contract regional workspace is
`/workspace/mgb-ops/target/workspace-contract-complete-20261130/`; see the
[complete-contract qualification](references/regression/registry-storage.md#complete-workspace-contract).
The main checkout is `/workspace/mgb-ops/`; distinguish its `target/` from this
worktree's build directory. Create new workspaces rather than reinitializing the
preserved ones. Qualify incompatible storage changes in a new disposable
workspace under `runs/`, or a separately named main-checkout `target/` workspace
when explicitly requested. Keep probe scripts and logs under `runs/`.
Follow the [preservation and experiment rules](docs/contracts/rules-exceptions.md#sources-experiments-and-handoff).
The `target/` directory contains external data as well as build output: never
run an unrestricted `cargo clean` or remove the whole directory.

## Handoff

Preserve debug build artifacts for incremental development. Perform scoped
cleanup only when explicitly requested; never remove the whole `target/` tree.
After finishing the work and required validation, build release versions of both
the operating desktop and CLI:

```sh
cargo build --locked --release --features desktop --bins
```

Verify the release CLI and report the result of desktop startup validation.
Keep platform and graphics limitations explicit. Give the operator the terminal
commands from the repository root; adding the release directory to PATH makes
`mgb-ops` and `mgb-ops-desktop` resolve to these builds:

```sh
export PATH="$PWD/target/release:$PATH"
mgb-ops --help
mgb-ops-desktop /selected/workspace
```

Preserve external data under `target/`, and leave disposable validation outputs
under `runs/`. After merging PRs, reconcile the local checkout and preserve pending
work before reporting the repository state.
