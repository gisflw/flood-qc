# Saved forecast normalization and forcing

Normalize a saved GRIB2 payload using the workspace time zone, spatial bounds
and acquisition buffer.

```sh
mgb-ops forecast normalize --workspace /region --source /region/downloads/ifs.grib2 \
  --provider ecmwf --model ifs --product fc --cycle 2026-07-20T00:00:00Z
```

Use `ecmwf` with `ifs` or `noaa` with `gfs`, product `fc`. The cycle
uses whole seconds in UTC. Workspace and source arguments resolve from the
invocation directory. Registration stores the normalized NetCDF under
`assets/objects/forecast/<asset-id>.nc`; typed rows in
`assets/registry.sqlite` retain identity, coverage and source provenance. Use
[forecast acquisition](acquisition.md#forecast-acquisition) to fetch provider
cycles directly.

## Native values and persistence

Normalization validates the requested cycle and accumulated surface rainfall
metadata. It selects start-zero cumulative fields, checks duplicates before
collapsing them, differences consecutive cumulative fields and clips finite
negative differences to zero. NOAA rolling fields do not participate in that
differencing. ECMWF metres convert to mm; NOAA kg/m2 totals are mm. Lead zero
provides initial cumulative state without creating a zero-duration interval.
Missing operands remain missing; infinities and conflicting duplicates fail.

Native fields retain their original interval lengths and increasing geographic
coordinates. Cropping retains cells whose footprints touch the requested bounds.
Canonical labels use the operation timezone; source cycle remains UTC. Local
axes crossing timezone-offset changes remain unsupported.

Chua owns GRIB semantic validation and uses Terrio for decoding, including CCSDS
packing. Chua checks raw grid sections before decoding because the driver
otherwise pads/crops later fields to the first grid. Declared physical cell
spacing survives one-cell crops; saved regular square grids retain their native
resolution. Ops maps native longitudes to increasing signed canonical coordinates
and preserves the corresponding value permutation. Store owns canonical
NetCDF-4 I/O through the shared Rust HDF5 dependency.
Changed grids, malformed messages and unsupported multi-field messages fail.

A forecast version identifies provider, model, product, UTC cycle, physical
grid, operation timezone and source identity. Forecast and source revision IDs are
assigned independently of metadata. The catalog resolves each version's
[descriptive filename](workspace.md#operating-layout).
Repeated registration with the same typed interpretation and per-file receipts
reuses the verified canonical version. SHA256 values identify actual files.
Revised source data creates a new version and leaves prior versions available. Selection
of a product and cycle uses the newest registered matching version.

Independent file imports assign local revisions. Portable input selections carry
their existing revision IDs and bytes, including when matching data is already
registered under another ID in the receiving workspace.

Canonical files are flat, with no per-file directory or metadata document.
Acquired provider payloads are temporary. Typed child rows retain each data or
index source's identity, actual checksum, byte length, requested bounds, forecast
lead and native intervals. Normalization settings remain in the catalog after download removal;
user-supplied import files remain untouched. Reuse verifies the canonical file.
Import hashes and decodes the same private snapshot under caller-owned scratch
storage. Transient source guards remain alive until canonical publication or
abort; the store records neither guards nor temporary paths.

Derived scenario grids belong to disposable preparation and the active cache.
Ordered edits are [scenario parameters](operations.md#scenarios); the sole run
record in `runs/<id>.toml` retains their values and selected immutable identities.
Portable exports include the selected catalog rows and canonical payloads.

## Pure preparation

Preview and execution apply the [scenario transformation](operations.md#scenarios)
to the selected native base.
Basin interpolation preserves geometry order and supplied numerical settings.
The pure analysis layer has no provider or filesystem access.

`prepare_zero_forecast` constructs valid zero basin forcing on the supplied axis
without a provider artifact. It does not insert a catalog asset.

NetCDF stores unpacked f64 mm values, u8 validity masks, explicit coordinate and
interval-bound arrays, integer mini IDs, scientific provenance and operation
timezone. Invalid rainfall payloads serialize as NaN with mask zero; valid zero
remains distinct. Time is i64 seconds from a recorded local origin, without a UTC
suffix. Readers validate values, masks, coordinate metadata, dimensions, types, units and scientific relationships. No application schema-version
attribute is emitted or required.
Scenario NetCDF materializations are disposable; the working-grid footprint stays fixed.

Linux is the qualification platform for saved normalization and forecast
forcing. See [acquisition](acquisition.md) for the live provider workflow.
