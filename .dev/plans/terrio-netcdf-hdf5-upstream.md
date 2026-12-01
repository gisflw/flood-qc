# Terrio NetCDF/HDF5 contribution plan

## One upstream PR

Deliver the complete incremental NetCDF/HDF5 capability in one Terrio PR:
creation, compressed window writes, supported reopen/append, streaming file
output, applicable bindings, documentation and tests. These are parts of one
usable feature, not a sequence of prerequisite PRs.

Use the local application implementation to establish the required behavior and
identify integration problems. Its delivery status and evidence remain in the
[workspace implementation specification](../changes/workspace-data-and-model-contract.md#station-file-management-and-netcdf-consolidation).
The implementation is open in [Terrio PR #1443](https://github.com/opengeos/terrio/pull/1443),
based on release 0.11.0. Upstream review and merge remain pending. Its description
and Terrio's tests document the completed validation; application adoption remains
the follow-up described below.

## Scope

Extend Terrio's existing `multidim` interface rather than introduce another data
model or replace working readers. The contribution should:

- Declare dimensions, numeric arrays, typed attributes, fill, chunks and lossless
  compression without allocating full array payloads.
- Create NetCDF-4 files and write arbitrary windows, including out-of-order
  writes, overlapping chunks, partial edges and regions left as fill. Keep memory
  proportional to active chunks and documented index metadata.
- Reopen supported files for window updates and append batches along an
  unlimited record dimension. Validate types, shapes and shared coordinate/value/
  mask extents before mutation. Preserve old values and dimension references.
- Stream native `Dataset::write` and relevant conversion output through the
  writer while retaining create-only/no-clobber behavior. Keep explicit byte
  exports and existing classic NetCDF, remote, Zarr and WASM capabilities intact.
- Expose applicable behavior consistently through Rust, Python and CLI/MCP.
  Preserve JavaScript/WASM byte APIs and make native filesystem requirements
  explicit. Include bindings and tests in this same PR.

Use `rust-hdf5` for native incremental writes; it owns HDF5 encoding and chunk
mechanics. Terrio owns NetCDF dimensions/scales, typed metadata and its public
API. Station revisions, SQLite transactions, application locking, retention and
recovery policy remain in the application.

## Lessons from the local implementation

Keep schema declaration separate from in-memory array construction. Verify
actual dimension-scale relationships, not just matching lengths or optional
NetCDF dimension IDs. Preserve numeric widths, signed values, zero, NaN fill and
attribute types without converting integers through f64.

The direct HDF5 adapter needs a narrow reference-resolution bridge because its
backend lacks high-level queries. Terrio already has capable NetCDF/HDF5 readers;
reuse their metadata handling rather than copy that workaround upstream or make
a backend redesign a prerequisite.

Distinguish buffer flushing, metadata finalization and durable close. Specify
what a failed update or interrupted append leaves readable; prevalidating a
batch does not make it an atomic transaction. Keep these guarantees concrete
rather than introduce a general recovery framework.

## Parallel work

Implementation can proceed while independent fixtures, native-reader comparisons
and memory/performance measurements are prepared. Once the public API is settled,
bindings and documentation can be developed alongside the core implementation.
They land together in the same PR. No separate upstream PR is currently required.

## Acceptance

- Independent netCDF-C/h5py or GDAL reads confirm dimensions/scales, dtypes,
  attributes, coordinates, fill and exact small-fixture values. Include integer
  values beyond f64 precision and the grouped HDF5 input used by IMERG.
- Compressed mask fixtures cover scalar CRS, time bounds, three resolutions,
  cross-chunk windows, partial edges, skipped fill, overlap and write order.
- Append fixtures cover empty and nonempty starts, partial trailing chunks,
  reopen, preserved prefixes and rejection before mutation. Test the actual
  promised failure/interruption behavior.
- Measurements submit enough data to expose whole-array or whole-output
  buffering. Record peak RSS, source I/O, output size and runtime. Keep regional
  scientific qualification separate from portable upstream tests.
- Run Terrio's [contribution checks](https://github.com/opengeos/terrio/blob/cb7c7099078be92e72a3ac197d7da5fb7d72148e/docs/contributing.md),
  relevant binding tests and feature/platform checks. Existing read and snapshot
  behavior must continue to work.

After the upstream feature is accepted and qualified, replace the application's
local adapter and direct HDF5 dependency with Terrio's public API. That adoption
retains the requirement of one application dependency for NetCDF/HDF5 I/O.
