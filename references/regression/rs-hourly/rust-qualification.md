# Rust saved-path qualification

The comparisons below describe the qualified implementation and correction rules
at the time of each capture. Current work and acceptance gaps are tracked in the
[implementation specification](../../../.dev/changes/workspace-data-and-model-contract.md).

The accepted reference and its scientific limits are described in the
[case record](README.md). Qualification used independent disposable copies;
the external frozen bundle and legacy/runtime inputs were preserved.

## Driver and source identity

GRIB2 and NetCDF/HDF5 use Terrio 0.8.0 at Git revision
`29fd6e78ba290e37e58aac16df61883e8ed4aed3`, default features disabled, features
`grib` and `netcdf-hdf5`. `Cargo.lock` retains the complete dependency identity.
No GDAL runtime is used by the Rust path.

| Saved source | SHA256 | Decoded bands | Cropped cells per band | Peak RSS, KiB |
| --- | --- | ---: | ---: | ---: |
| ECMWF | `6a46222b3d1ca77009b397f8b995792442b2ba70b07fbe55621b7e001ce58893` | 85 | 33,292 | 402,164 |
| NOAA | `2c01f36868b35d92c1aa1b8a04cd0b9bdd6135cdc9a27c8dcc2c5ec10d57f7c4` | 162 | 32,724 | 80,344 |

Every cropped source value, mask and adjacent difference matched ecCodes exactly;
maximum absolute, relative and adjacent-difference errors were zero. Cycle,
parameter codes, surfaces, statistical method, time units and start/end leads
were checked for every band. ECMWF local parameter 193 requires the explicit
qualified table interpretation. The adapter requires meteorological discipline 0,
the qualified local-table token, supported single statistical range and surface.
Synthetic bitmap coverage keeps valid zero separate from missing rainfall.

The driver applies the first grid to later bands and can silently pad/crop a
changed grid. The adapter therefore validates GRIB2 framing and equal raw grid
sections before decoding. Changed-grid, malformed/truncated and unsupported
multi-field messages fail. Regression mutations also reject foreign discipline
and local-table/product metadata.

## Scientific comparisons

Full normalized native arrays matched exactly: ECMWF `84×163×203` and NOAA
`81×162×202`. Raw ECMWF, raw NOAA and corrected ECMWF each matched the reference
working grid `121×83×102` and basin array `121×8649`. All 41 transformed corrected
ECMWF frames matched. The correction uses +8 latitude pixels, −12 longitude
pixels, 45° rotation, multiplier 1.5 and hours 0–126, before hourly splitting.

Observed preparation matched all working-grid `241×83×102` and basin
`241×8649` values, validity masks, coordinates, ordered mini IDs, decoded local
labels and bounds. All 2,415 selected raw/effective rows, six QC findings and six
ordered NULL instructions matched. The saved case had no unresolved ranking ties
or packed-grid readback difference. General forcing remains unpacked f64.

Power-two IDW uses direct multiplication for the squared distance; `powf(2.0)`
introduced small rounding differences. The retained synthetic bit-pattern test
protects the qualified arithmetic. Comparisons did not relax numerical tolerance.
Time origins may differ between files; decoded labels and bounds must agree.
Rust source IDs and processing records describe Rust normalization and are not
expected to reproduce Python implementation metadata.

The captured observations fixture had 31 creation labels using a space separator.
A disposable copy changed only those separators to `T` for the canonical reader.
The source SHA256 was
`f0c25466e38afcd95d8087bffe8436e89ca75d52a683b2ff95fc136197502f4b`;
the canonical copy SHA256 was
`12c52684ae666239b501dc9c9745b94b154606e0d14a413e74ea631878d9db73`.
The frozen converter SHA256 was
`995224ee916045b31432d6f956134896384ea372c33fed6de93647b088e3883d`.
Its separate level conversion recorded 91,063 changes with maximum change
0.5 cm, using nearest integer centimetres with ties to even.

## Execution and source-independent repeat

The public Rust normalization, preparation and execution workflows ran the real
retained engine for zero, raw ECMWF, raw NOAA and corrected ECMWF, then repeated
execution from the same prepared input after the disposable original observation
and forecast catalogs, forecast artifacts, baseline Input and executable were
removed. Both executions completed all four scenarios. Each run used a shared
history-only execution to recover the overwritten historical level prefix.
The workspace keeps one active execution. To inspect both repeats after the
second execution, save the first active result in a user-owned location before
starting the second.

An independent comparison checked every joined f64 forcing value, full basin
results `362×8649`, station results `362×101`, all variable masks, mini IDs,
coordinates, offsets, ordered station identities, decoded local times and rainfall
bounds. Every comparison was exact. CHUVABIN and each of the four original
scenario streams matched the frozen capture byte for byte, in both runs. The
engine SHA256 was
`263381e450484e5bc345e269f21c54e84d89afdff97ca2d9752eb951907f88eb`.
Canonical raw and station levels were compared as signed i32 centimetres.

Rust metadata edits preserve baseline whitespace/comments and replace numeric
tokens; the Python capture rewrites whole numeric rows. Qualified timing fields
agree, but metadata file bytes and their derived snapshot hashes can differ.
Each Rust snapshot hash was independently recomputed using the five-file recipe
in the case record. Rust's geometry hash identifies serialized canonical geometry;
the capture's geometry hash identifies the original MINI.gtp bytes. Ordered IDs
and coordinates matched, and the original geometry identity is retained among
manifest input references. Implementation-specific artifact names, source IDs
and processing metadata are not numerical comparisons.

The current Linux regression test loads the fixed scientific fixture
`capture/fixtures/observations.sqlite` read-only into a disposable typed registry.
The case-specific test reader preserves its values and ordering and parses the
recorded creation labels without changing their meaning. No application storage
converter is used. The executable and forecast GRIBs come from the original
frozen bundle. The test exercises the unchanged zero, ECMWF and NOAA scenarios.

```sh
  MGB_RS_REFERENCE=/workspace/mgb-ops/target/regression-rs-hourly \
  cargo test --locked --release --test rs_saved -- --ignored --nocapture
```

It fails on missing prerequisites rather than skipping, and retains its disposable
qualification directory for inspection. Remove that directory after review.
The equivalent debug command is supported but slower.

## Retained checks and limits

Synthetic tests retain driver-independent contracts for f64 rainfall, i64
labels/bounds/IDs, u8 masks, integer centimetre results and metadata. They reject
contradictory masks and invalid integer payloads. Tiny generated GRIB fixtures
include reproducible generation commands and hashes in their fixture README.
Routine tests need no provider, regional workspace, Python or MGB installation.

These checks establish Linux numerical equivalence for the stated saved case.
They do not establish acquisition, Windows support, new-state compatibility or
hydrological validity. The saved state remains an empirical regression input.

## Canonical forcing, state, calibration, and bulletin probes

The supplied Linux engine has SHA-256
`263381e450484e5bc345e269f21c54e84d89afdff97ca2d9752eb951907f88eb`.
The saved-path release regression still matches complete forcing and result
arrays and raw engine streams, including a repeat from the retained preparation
with original sources removed. The final saved-case release test completed in 81.79 seconds.

Disposable runs traced the engine reading `QOBS_hora.PRN`, `QSUBST_hora.PRN`,
`vento.txt`, and case-sensitive `DATA.hot`. A malformed QOBS field failed inside
the observed-flow reader. The tested QOBS change did not affect the qualified
engine outputs. Changing reservoir releases and the first wind block changed
numerical output. A short wind block failed. Changes to the second wind block
had no effect in this build.

A Rust zero-scenario trial with 37 historical and 12 forecast hourly labels
read frozen canonical wind and disabled reservoir substitutions after its
original inputs were moved. It saved six finite, dimensionally valid files at
July 11, 2026 01:00 local time and recorded matching sizes and digests. The
history-only worker published no state. Controlled variants with `HOT.HOT`
set or unset, and valid, missing, or deliberately corrupted input `CI` files,
produced the same engine streams. The executable never opened those input files.
The executable dispatches to inertial routing. Warm-state chaining and alternate
routing require a compatible build and separate qualification.

A separate 241+121 hour zero-scenario trial used edited mini 1 channel width and
watershed 1 soil parameters. Its two Fortran processes opened their private
`Cell.hig` and `paruso.hig`. The prepared geometry aliases and soil files matched
the selected digests after the original selections were moved. The run decoded
successfully. Read-only checks preserved the frozen originals.

A regional report from the retained corrected ECMWF case rendered PDF, HTML,
Markdown, CSV, and figures. An independent traversal of 454 upstream minis
covering 26,582.508470 km² gave 1.547342862 mm of observed 24-hour rain and
24.662107032 mm of forecast 24-hour rain. The report displayed 1.5 and 24.7 mm.
Independent SQLite and NetCDF reads matched the PCH Autódromo stage of 27,845 cm,
changes of −8 cm over one hour and −49 cm over 24 hours, and bias-adjusted +6 h
and +12 h values of 27,845 cm. The frozen database lacks threshold rows. A
separate synthetic report exercises threshold classification.

## Current execution environment

On 2026-11-25, the Parquet input-set pipeline produced two byte-identical
zero-scenario executions. Their prepared rainfall matched the frozen CHUVABIN
identity, but the strict frozen-stream check failed. A separate direct execution
of the frozen binary, with all 51 scenario input files verified against their
frozen SHA-256 values and the original three-variable environment, reproduced
the difference without using the Rust application. Each of its four output
streams matched both Rust executions byte for byte.

| Stream | Values differing from the frozen capture | Maximum absolute difference |
| --- | ---: | ---: |
| `QTUDO_Inercial_Atual.MGB` | 119,325 | 0.00048828125 |
| `QTUDO_Inercial_Prev.MGB` | 102,535 | 0.00048828125 |
| `YTUDO.MGB` | 1,695 | 0.00006103515625 |
| `YTUDO_prev.MGB` | 1,169 | 0.00006103515625 |

The executable SHA-256 remains
`263381e450484e5bc345e269f21c54e84d89afdff97ca2d9752eb951907f88eb`.
The current host uses an Intel Xeon w3-2535 and Debian glibc 2.41; the frozen
capture records glibc 2.36. The executable dynamically links libgfortran, libm,
libmvec, libc and libgcc. The probe establishes a current-environment
reproducibility difference, without identifying which runtime or CPU change
caused it. The frozen evidence and strict byte-comparison requirement remain unchanged. Matching the
executable alone does not freeze the numerical runtime, and this probe does not
establish hydrological validity.

## Complete-scenario engine contract

The preserved regional executable has SHA-256
`263381e450484e5bc345e269f21c54e84d89afdff97ca2d9752eb951907f88eb`.
Its entry point overwrites `ICALIB` with `2` immediately before calling
`flood_previsao_`. Disassembly and a runtime breakpoint confirm that a configured
`ICALIB = 0` reaches that routine as `2`. The file's mode setting does not disable
forecast execution in this particular binary.

`Previsao.meta` is opened and parsed unconditionally. Removing it causes an open
failure; an empty file causes an EOF failure. Those failures establish a startup
requirement, not an inability to produce a complete ordinary simulation.

Controlled runs used independent copies of the frozen engine and captured
inputs, the full 362-label forcing interval beginning July 10, 2026 00:00 local
time, and a state-save request outside the simulation interval. With configured
`ICALIB = 0`, the results were:

| Metadata selection | Ordinary flow/level/depth rows | Forecast flow/level rows |
| --- | ---: | ---: |
| First forecast July 20 01:00; horizon 121 | 241 each | 121 each |
| First forecast July 25 02:00, immediately after the interval; horizon 0 | 362 each | 0 each |

The ordinary-only run completed in one invocation. Each ordinary stream held
12,523,752 bytes: 362 rows by 8,649 mini-basins by four-byte values, all finite.
Its first 241 flow rows matched the active-forecast run exactly. Its last 120 historical level and HAND rows matched the unaffected suffix of
that run; the overwritten prefix differed, as expected. Short consistent controls also
produced identical streams with configured modes 0 and 2. Changing ordinary
rainfall from zero to 100 mm changed flow, level and depth, confirming that the
ordinary forcing was consumed. Inconsistent metadata dates and horizons are not
qualified; a zero horizon alone must not be paired with a start inside the
simulation interval.

The existing executable can therefore supply complete ordinary outputs if its
adapter generates valid inert startup metadata from the complete simulation
axis. The engine still requires that file in its private Input directory; it
cannot simply be omitted or left empty. No replacement executable has been
shown necessary for this route. The application workflow still needs to be
adapted and qualified separately; these probes do not establish hydrological
validity or complete the workspace-contract implementation.

Reproduce the startup, configured-mode and full-interval checks with the ignored
[engine contract tests](../../../tests/engine_contract.rs):

```sh
MGB_RS_REFERENCE=/path/to/regression-rs-hourly \
  cargo test --locked --release --test engine_contract -- --ignored --nocapture
```
