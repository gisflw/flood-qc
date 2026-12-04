# Canonical forecast inputs and forcing

Ops imports already prepared canonical rainfall grids; provider acquisition,
GRIB decoding, temporal normalization and unit conversion belong outside Ops.

```sh
mgb-ops forecast import-canonical --workspace /region --source /data/forecast.nc \
  --provider example --model model --product hourly --cycle 2026-07-20T00:00:00Z
```

The source must satisfy the canonical grid schema, including interval bounds,
f64 rainfall in mm, validity masks, regular geographic coordinates and the
workspace operation timezone. Zero and missing cells remain distinct. Import
preserves the original file and retains a validated immutable copy in the shared
catalog under `assets/objects/forecast/`. The returned asset ID selects that exact
canonical input. Repeated equivalent import reuses the verified registered asset;
changed source files receive distinct identities.

## Native values and persistence

Typed rows in `assets/registry.sqlite` retain provider/model/product labels,
source UTC cycle, coverage and file identity. These labels describe provenance;
they do not enable provider requests or shorthand cycle selection. Explicit
asset IDs must cover the operation's interval and match its timezone. Automatic
scenario defaults contain only zero future rainfall. Existing registered canonical
assets remain selectable by ID, including assets created before this refactor.

Derived scenario grids belong to disposable preparation and the active cache.
Ordered edits are [scenario parameters](operations.md#scenarios); the run record
in `runs/<id>.toml` retains their values and selected immutable identities.
Portable exports include selected canonical catalog rows and payloads.
Direct Chua forecast selection remains unimplemented.

## Pure preparation

Preview and execution apply the [scenario transformation](operations.md#scenarios)
to the selected native base. Basin interpolation preserves geometry order and
supplied numerical settings. The pure analysis layer has no provider or
filesystem access. `prepare_zero_forecast` constructs valid zero basin forcing
without inserting a catalog asset.

Canonical NetCDF stores unpacked f64 mm, u8 validity masks, explicit coordinate
and interval-bound arrays, integer mini IDs, provenance and operation timezone.
Invalid payloads serialize as NaN with mask zero. Time is i64 seconds from a
recorded local origin. Readers validate actual dimensions, types, units, values
and scientific relationships, without an application schema-version attribute.
Scenario materializations are disposable; the working-grid footprint stays fixed.
