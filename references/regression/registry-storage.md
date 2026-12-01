# Regional storage qualification

This record owns the November 28–30, 2026 Linux evidence for typed storage, fresh
regional workspaces, numerical preservation and retention costs. Current behavior
belongs to the [storage rules](../../docs/contracts/rules-exceptions.md#persistence-and-reproducibility)
and [operations contract](../../docs/contracts/operations.md). The
[earlier cutover](../registry-cutover.md) and all frozen RS evidence remain
preserved separately. Workspace locations are in [AGENTS.md](../../AGENTS.md#sources-and-experiments).

Earlier sections record the layouts and execution paths used at their stated
qualification dates. The [complete-contract qualification](#complete-workspace-contract)
below covers the current flat workspace and ordinary full-scenario workflow.

## Numerical preservation

The pre-change release was preserved before implementation. Its CLI SHA-256 is
`d5d35f7df3154598306c020c91a0d896cc1db4058296a1456f348b9b166c79b0`.
A driver linked against its preserved release library prepared and executed the
same frozen RS inputs through its public domain APIs. The current implementation
executed the zero, ECMWF and NOAA cases twice, including after disposable source
inputs were removed.

All twelve complete engine flow/level streams agree byte-for-byte with the
pre-change execution and repeat. An independent system netCDF-C reader found
exact types, shapes and binary values for 142 variables across eighteen files:
nine canonical result products and nine prepared forcing/native-grid products.
The result products also agree with the repeat. The standalone
[comparison source](../../tests/support/compare_rs_storage.py) is outside the
application and ordinary test prerequisites. Its decoder was netCDF-C 4.9.3
(build identity: February 14, 2025); NumPy supplied the native numeric buffers.

Run the explicit saved-case workflow using the environment in the
[RS instructions](rs-hourly/rust-qualification.md), then compare selected case
workspaces with:

```sh
python3 tests/support/compare_rs_storage.py \
  --baseline /qualification/before \
  --candidate /qualification/after \
  --repeat /qualification/after/repeat \
  --output /qualification/comparison.json
```

The strict historical frozen-stream assertion still fails in the separately
recorded [current execution environment](rs-hourly/rust-qualification.md#current-execution-environment).
It has not been weakened. Same-host agreement qualifies this storage change;
it does not resolve that historical discrepancy.

The explicit regional mask regression passed all 4,344 decoded native/overview
frame digests: 362 times, three resolutions and four scenarios. It took 673.80
seconds on this host. The expected pixels and external reference identifiers
were unchanged; application schema-version fields were absent from the new masks.

## Fresh regional inputs

The new workspace started with a new configuration and an empty observation
registry. Provisioning reviewed fifteen files individually: twelve engine
geometry/calibration/climatology/support templates, the executable, regional
geometry and station inventory. Generated forcing, backups, prior databases,
history, selections, outputs and conversion records were excluded.

| Reviewed baseline | Purpose | Bytes | SHA-256 |
| --- | --- | ---: | --- |
| `PARHIG.hig` | Engine controls and table-column layout; run timing is rewritten | 3,669 | `15b3d6dc96294a06b634e9b17c2675c7fa9bdbd8f032a44ce55af73ff7f2b670` |
| `Previsao.meta` | Forecast layout template; run horizon/timing is rewritten | 251,135 | `1aa74055530a3b359bb0792201dbdd75a47798f00f8fb0dc0446c74adfac7dfb` |
| `MINI.gtp` | Mini-basin geometry and topology | 2,482,550 | `01db043559f6593160085cc243f6e1b1627f6b8ec291dd02845fac8132d43282` |
| `Cell.hig` | Engine geometry alias and hydraulic parameters | 2,482,550 | `01db043559f6593160085cc243f6e1b1627f6b8ec291dd02845fac8132d43282` |
| `paruso.hig` | Soil/response-unit calibration | 104,787 | `489de0f650c4a1d3c1f226ff7665c6daafb1e47124f6273c73220b25d1827d65` |
| `albiaf.hig` | Monthly vegetation and albedo parameters | 2,998 | `d3e82f7c1563ad38c83b95e75710d41d452f85bc4199332f2b19feb0499bf0a6` |
| `COTA_AREA.FLP` | Static floodplain elevation/area relationships | 36,325,866 | `32469e195c354512d828a96ba049ff7bf96ff0bb7e3ea26af31af52aa14e3153` |
| `face.con` | Hydraulic face connectivity | 72,556 | `7593945349553d4050b983934a04d9e2bf89b25381e76b840a9af28de1203b0b` |
| `Azimute_Mini.txt` | Channel azimuth and wind coefficients | 144,061 | `5d5b943e50b427b83cf9fa7606cd3a117541244994483e07590fa670d8f0b0cd` |
| `medias.cli` | Climatological reference values | 34,379 | `d6014e47c18693f0ec3eb4fa268a45e14de1639863c33faa318d01f4ed685e5e` |
| `FCORPLU.txt` | Subbasin rainfall correction factors | 1,819 | `bd7240b7c43d8608f4c55d06e1b985c7d0551e40e2927018fe32fdc2701f97a2` |
| `curvas_chave_parametros.txt` | Mini-basin rating-curve parameters | 390,262 | `2f52e6e8b6304ac845e0df1fdcae99d209a14942e7b9ca066fa805891af2ff86` |

The executable SHA-256 is
`263381e450484e5bc345e269f21c54e84d89afdff97ca2d9752eb951907f88eb`.
The geometry SHA-256 is
`1ad7ca2da13d1e4417291d3634ce5cdbd8bfe80101c7327463aeef6cc871ac03`;
the inventory SHA-256 is
`07b3f20ac54d161f8ec6d7d3e8a8d8d40503503b312b405a17566c55c99d748f`.

Fresh ANA intake covered the 389-station inventory. Ten initial request timeouts
succeeded on retry. Intake registered 109,094 distinct measurements and retained
389 response sources across 391 data revisions. Preparation added a QC revision.
There are nineteen typed relational tables; independent SQLite integrity and
foreign-key checks passed. This session's intake was normalized into the final
reviewed table constraints before the first retained run, with every original
typed field, sample and data revision independently compared. No production
conversion path was added.

Fresh ECMWF IFS/fc and NOAA GFS/fc acquisitions selected the November 28 12:00Z
cycles. Native coverage ended December 13 and December 14 respectively, at
09:00 São Paulo time. Both original GRIB streams were normalized into the fresh
workspace's own catalog. Configuration uses a 10-day lookback, 5-day forecast,
São Paulo timezone and one engine thread. The selected reference is November 28
16:00 local time, giving 257 history labels and 121 forecast labels.

Observed-flow and wind inputs are explicitly missing; reservoir substitution is
disabled. The engine's mandatory `DATA.hot` instruction is generated outside the
worker timeline when no state save is requested. A controlled minimal-baseline
run first established that its absence causes the engine's EOF failure; the
corrected baseline completed history and forecast execution. No historical
forcing file or dated state-save request was inherited. The supplied engine does
not consume a warm-state bundle. These executions qualify pipeline behavior,
not hydrological validity or an initial state's temporal suitability.

## Retention and replay measurements

Five executions of the same retained preparation completed all three scenarios.
All twelve engine streams and 84 decoded result variables matched exactly on
every repeat. The first result was explicitly kept. Every later publication
retired its unkept predecessor; two generations remained while the first was
kept. Run IDs were `20261128-16` through `20261128-16-05`.

Logical bytes count file entries; allocated bytes count each inode once. The
measurements include the whole fresh workspace, including its reviewed static
files and archival provider captures. Disposable preparation/portable exports and
the separate replay receiver are outside these totals.

| Checkpoint | Logical bytes | Allocated bytes | Result generations |
| --- | ---: | ---: | ---: |
| Before executions | 279,046,695 | 280,936,448 | 0 |
| After run 1, explicitly kept | 817,504,477 | 819,638,272 | 1 |
| After run 2 | 1,313,362,083 | 1,315,635,200 | 2 |
| After run 3 | 1,313,671,841 | 1,315,950,592 | 2 |
| After run 4 | 1,313,981,599 | 1,316,265,984 | 2 |
| After run 5 | 1,314,291,357 | 1,316,581,376 | 2 |
| After acquisition update and pruning | 1,313,562,608 | 1,315,835,904 | 2 |
| After retained-run replay | 1,313,872,378 | 1,316,151,296 | 2 |
| After releasing the first result | 818,324,525 | 820,469,760 | 1 |

After the second execution, each repeat added 309,758 logical bytes of history
and selection metadata, while superseded result payloads were reclaimed.
Identical input objects were reused. This is a measured workload, not a general
performance or disk-capacity guarantee.

The final single result generation contains the following representations:

| Representation | Purpose | Logical bytes |
| --- | --- | ---: |
| Twelve original engine streams | Exact executable output and decoder qualification | 78,463,728 |
| Nine decoded NetCDF products | Scientific axes, masks, units, station results and flood sources | 266,188,713 |
| Rainfall cache | Grid/forcing inspection for the active result | 150,127,231 |
| Result references, diagnostics and logs | Result access and execution diagnostics | 768,299 |

Separate persistent costs were 54,471,916 bytes for the two original GRIB
streams, 52,138,237 for their native grids, 42,451,965 for shared registered
inputs, 55,629,510 for archival ANA captures, and 32,248,920 for the observation
registry and its coordination/WAL files. The final three run records occupied
468,888 bytes; their selections and current pointer occupied 460,321 bytes.

After capture, re-registering one actual fresh ANA response through the public
intake workflow advanced acquisition provenance to revision 393. Its
measurements were unchanged; this was a provenance update, not a new-value
claim. The retained preparation pinned revision 392. Separate registry tests
cover later sample-value changes and immutable earlier revisions.

A cutoff preview and explicit apply removed three unkept run records and their
unused selections, reclaiming 929,274 bytes. The first kept run and current run
were protected, and the archival registry's identity, revision and sample count
were unchanged by pruning. All selected scientific file objects were shared and
remained referenced; the separate pruning regression reclaims an unused unique
input version and an older forecast cycle.

The first input selection replayed after that update and pruning, with exact
agreement in all twelve streams and 84 decoded variables. Its independently
saved input set then replayed in a separate workspace with no configuration,
with the same exact agreement. Releasing the original kept result reclaimed it
immediately. The final fresh workspace has one active result; retained history
still pins its original inputs.

These checks establish Linux storage/pipeline behavior and same-host repeatability.
They do not qualify Windows, operator graphics hardware, physical power loss,
unrestricted concurrent external database writes, hydrological validity or the
historical frozen-environment discrepancy.

## Storage simplification follow-up

The preceding workspace and measurements remain preserved. The follow-up uses
the legacy Python station/series/value organization and the earlier Rust SQL
schema as its starting point. Fourteen plain domain/history tables replace the
nineteen-table design. Natural keys replace hashed row keys; database row,
metadata and revision membership digests and their verification cache are gone.
Ordinary SQL numbers and NULL retain numeric precision and missingness; positive
and negative zero are equivalent. Source-file checksums remain provenance.
The [schema](../../src/store/sql/observations.sql) owns the physical layout.

A new disposable database was populated through supported intake from the 389
retained ANA CSVs, registering 109,094 distinct measurements. No old database or
run history was copied. Reviewed static regional files and independently
normalized ECMWF/NOAA streams supplied the remaining inputs. Three executions
matched the preserved fresh-workspace results exactly in all twelve engine
streams and 84 decoded variables.

A copied CSV then changed one rainfall value at station 79400000, November 28
15:00 local time, by 0.25 mm. Supported intake reported one changed sample,
advancing revision 273 to 274 and retaining the earlier value. Explicit pruning
removed one unkept run and its unused selection, reclaiming 311,430 bytes while
protecting the kept and active runs. The retained revision-273 selection replayed
exactly after that change and pruning. Its portable export also replayed exactly
in a separate workspace without configuration. Releasing the kept result
immediately reclaimed it.

The final registry held 109,095 sample versions in 19,779,584 bytes, with a
zero-byte WAL. The intake experiment exposed an accumulating 400 MB WAL that
fresh handles repeatedly scanned. Ordinary checkpointing after successful writes
keeps that log bounded; checkpoint maintenance cannot turn a committed revision
into an acquisition failure. A regional selection read returned 99,556 values in
0.387 seconds after compaction. A repeated-acquisition regression checks bounded
log growth and retained earlier values.

The same-host frozen-case comparison was repeated after the simplification:
all twelve complete engine streams and 142 variables across eighteen NetCDF
files remained exact. The historical frozen-engine discrepancy described above
remains unchanged. No frozen files or expectations were modified.

After debug cleanup, the final desktop-enabled release CLI replayed the retained
selection again with the same exact scientific results and passed workspace
inspection. No debug build followed cleanup.

## Station NetCDF foundation

The station-file implementation was compared on the same Linux host with the
preserved pre-change release CLI (SHA-256
`bb04981f99736d66d086c8c3b923df562b5fc7b0ad28ae71f98151c670ea2b14`)
and its library (SHA-256
`20249a3845aa862dce652267b7429e137878a6fb7224420711e50c2a867748c9`).
The same explicit saved-case test was linked against that library to capture
its original outputs, then executed against the station-file implementation.
Both captures completed all three scenarios and their repeats after removal
of the original observation database, engine and editable baseline inputs.

All twelve complete flow/level engine streams and 142 typed variables across
eighteen existing NetCDF products matched exactly between the preserved release,
the station-file implementation and its repeat. The independent comparison used
netCDF-C 4.9.3 (February 14, 2025 build) and NumPy 2.2.4. Every existing prepared
scientific product remained in the comparison; newly introduced station files
under the prepared observation object's directory have no pre-change NetCDF
counterpart. Separate tests inspect their types, bounds, masks, exact values,
partition sizes, historical selection and independent snapshots.

The strict historical frozen-stream assertion was retained and failed for both
captures at `zero/Output/QTUDO_Inercial_Atual.MGB`, consistent with the previously
recorded execution-environment discrepancy. No frozen data, expectations or
comparison source were changed. This evidence qualifies numerical preservation
of the station-storage foundation in the existing forecast workflow; it does
not qualify the proposed complete-scenario execution contract, regional resource
limits, Windows or hydrological validity. The
[engine compatibility investigation](rs-hourly/rust-qualification.md#complete-scenario-engine-contract)
describes the startup metadata required for that execution cutover.

## Fresh station NetCDF workspace

On November 30, a new workspace under the main checkout's `target/` was
initialized with an empty registry and exercised using the worktree's release
CLI. The workspace location is recorded in
[AGENTS.md](../../AGENTS.md#sources-and-experiments). The CLI SHA-256 was
`8e8a95c73cde240d244566080f366d65ab2236758b025c41b50e6884f1438f52`.
This probe used live ANA observations, not imported measurement fixtures.

Inputs were independent copies from the preserved regional runtime:

| Input | Source within the regional runtime | Selection / identity |
| --- | --- | --- |
| Executable | `mgb_runner/MGB_Inercial_Prev_RSH` | SHA-256 `263381e450484e5bc345e269f21c54e84d89afdff97ca2d9752eb951907f88eb` |
| Baseline | `mgb_runner/Input/` | Direct files excluding `CHUVABIN.hig` and `HAND_Flood.asc`; includes backups, observed PRNs, wind and historical state files |
| Spatial geometry | `data/source/rs_hydro.gpkg` | SHA-256 `1ad7ca2da13d1e4417291d3634ce5cdbd8bfe80101c7327463aeef6cc871ac03` |
| Station inventory | `data/source/history_station_inventory.csv` | Header plus first five records; selected CSV SHA-256 `9b3139cbc1380b89b9ac996a5b3844f8aef2cc47c45d8dcb14ac6121f831b4f7` |

Configuration selected `America/Sao_Paulo`, reference November 29 12:00 local,
one lookback day, one forecast day, hourly steps, four engine threads, ANA only
and no forecast providers. ANA requested November 28–29 in two-day windows with
a 15-second timeout. Inspection passed. The supported commands, from the
worktree root with `W` set to the new workspace, were:

```sh
target/release/mgb-ops workspace inspect --workspace "$W" --json
target/release/mgb-ops workspace init --workspace "$W"
target/release/mgb-ops observation import-inventory \
  --workspace "$W" --input "$W/source/inventory.csv"
target/release/mgb-ops observation acquire --workspace "$W" --json
target/release/mgb-ops operation prepare --workspace "$W" \
  --output "$W/prepared" --scenario zero --json
target/release/mgb-ops operation execute --workspace "$W" \
  --prepared "$W/prepared" --json
```

Four of the five stations returned 184 normalized hourly rain samples:
48 each for stations 2650035, 2752032 and 2752035, and 40 for 2753029.
Station 2751066 returned no readings and published successful request coverage.
There were no reported acquisition errors. The registry contained seven
revisions, five stations, four raw series, four dataset references, ten full-day
coverage rows, no partial-day coverage rows and five ANA source records.
SQLite integrity and foreign-key checks passed. No permanent ANA XML/CSV copies
were required by preparation or execution.

Preparation produced 37 observed forcing labels and 62 combined labels for the
zero scenario, each over 8,649 mini-basins. The current shared-history worker
and scenario worker both exited successfully, publishing attempt `20261129-12`.
Independent metadata inspection found the expected station `time/value/valid`
arrays and basin precipitation/flow/raw-level masks. Basin and flood-source
products had 62 × 8,649 cells. `station.nc` had zero stations because this subset
contained rainfall stations without level-reference offsets.

Availability review over the 72 hours ending at the reference returned valid /
absent counts of 37/35, 0/72, 37/35, 37/35 and 32/40 in inventory order, with no
explicit null samples. Inspection used netCDF-C 4.9.3, build identity
`Feb 14 2025 11:24:29`, through an independent metadata reader. This probe checked
dimensions and variable metadata, not independent numerical output equality.

This establishes fresh registry intake, review, preparation and real engine
execution in the current workflow. It does not qualify ECMWF/NOAA, BNDMET, ONS,
IMERG, temperature, station-offset charts, the planned flat cache or ordinary-only
Rust execution. The broad copied baseline includes historical state and forcing
files: it is not a minimal-baseline or clean-state qualification. No numerical
equivalence or hydrological validity is asserted. Frozen sources and existing
workspaces were preserved.


## Complete workspace contract

The November 30 qualification used this branch's release implementation and a
new main-checkout workspace, separate from the preserved station-foundation
experiment. Its location is recorded in [AGENTS.md](../../AGENTS.md#sources-and-experiments).
The initial CLI SHA-256 was
`7d417c20c53327891b0686ffdaf289f1e9a559171c45cd252651ab5e38fbd51d`.
The numerical engine remained
`263381e450484e5bc345e269f21c54e84d89afdff97ca2d9752eb951907f88eb`.

Provisioning copied only the ten declared static engine roles, one installed
engine, map geometry and a five-station inventory. No old database, forcing,
state, generated startup controls or result cache was inherited. A first attempt
without additional-forcing selections failed because these regional controls
expect observed-flow tables. The subsequent preparations explicitly selected
`missing_qobs`, `missing_wind` and `disable_reservoirs`; no observations or
reservoir schedules were invented. The adapter generated all full-axis forcing,
geometry aliases and inert startup/state instructions itself.

Live ANA intake returned 184 hourly rain samples: 48 each from 2650035, 2752032
and 2752035, and 40 from 2753029. Station 2751066 returned no samples. The new
registry had five stations, four raw series, four station NetCDF datasets, ten
full-day coverage rows, no partial-day rows and five source records. Preparation
pinned revision 7. Independent SQLite integrity and foreign-key checks passed.
There were ten registered model objects and no retained provider originals.

A zero-future-rain scenario used 37 observed labels and 25 future labels over
8,649 minis, publishing `20261129-12-02`. Historical-only execution used the same
37 observed labels without a forecast reference, publishing `20261129-12-03`.
Each scenario invoked MGB once; the ordinary streams covered its complete axis.
The active directory contained flat `simulation.nc`, `flood_source.nc`, selected
scientific inputs and logs. Raw engine streams, adjusted station products and
nested results/checkpoints trees were absent.

The simulation's time, interval bounds and MINI identifiers were i64;
coordinates, rainfall, flow and raw metre levels were f64; masks and segment
labels were u8. Rainfall units were mm, flow m³/s and raw level metres. Flood
source and channel depths retained f32 precision. The independent reader used
netCDF-C 4.9.3 through Python ctypes, outside the application dependency graph.

For numerical verification, generated worker inputs were copied during replay
into a separate probe. The same verified engine then executed those complete
inputs independently. Python `struct` decoded the ordinary little-endian f32
streams, while netCDF-C read the published products. All 536,238 values
(62 × 8,649) agreed exactly for each of flow, raw level and depth. This directly
checks ordinary-stream conversion, rather than comparing with the former
forecast-prefix stitching. Historical frozen expectations were not changed;
the previously recorded execution-environment discrepancy remains unresolved.

Portable inputs replayed in independent receivers. One replay temporarily moved
the newly provisioned mutable model and map-source folders out of lookup while
preserving the archival registry, and restored them afterward. Both
`simulation.nc` and `flood_source.nc` were byte-identical to the original run.
An additional full-axis execution saved state at November 29 01:00, publishing
`20261129-12-04`: all six declared state files and `state.toml` were directly in
the scenario directory. This qualifies capture, not restart consumption.

Retain/discard decisions protected `20261129-12-02` and the active state run.
Explicit pruning removed the failed first attempt and unretained historical
attempt, reclaiming 52,755 bytes. It preserved archival observations and the
referenced model inputs. Independent synthetic scenarios additionally exercise
different observation revisions, corrections and model selections, deletion of
the entire original workspace, receiver replay, pruning and another export.

| Operation | Seconds | Reported child peak RSS, KiB |
| --- | ---: | ---: |
| ANA acquisition | 2.88 | 47,816 |
| Prepare observed plus zero future | 1.81 | 75,856 |
| Execute complete scenario | 6.03 | 233,436 |
| Prepare historical only | 2.35 | 63,600 |
| Execute historical only | 4.90 | 228,740 |
| Execute with state capture | 6.76 | 233,264 |
| Portable replay | 7.28 | 233,240 |

After pruning, assets occupied 39,787,383 logical bytes, including a 196,608-byte
registry and 39,590,775 bytes of registered objects. The active cache with state
occupied 82,329,394 logical / 82,399,232 allocated bytes; two remaining run
records occupied 63,694 logical bytes. Installed model and user-provisioned map
sources are separate from these costs. These are bounded five-station,
short-window measurements, not a regional capacity or aggregate-memory limit.

BNDMET, ONS, IMERG, ECMWF/NOAA publication and signed scalar/grid schemas have
fixture and lifecycle coverage; this fresh experiment does not claim live
qualification of those providers. Flow/wind measurements, hydrological validity,
new regional inundation masks, operator graphics hardware and Windows were not
qualified by this run. Existing frozen data and preserved workspaces remained
untouched.

The final release CLI SHA-256 was
`f3374745cf5073323341cfe93f6ad69bd5c85860b6ba326781df0cc2eb8028c9`.
It successfully exported the active state run using an explicitly supplied
matching portable input export, and replayed the retained zero inputs in a new
receiver after pruning. That replay took 5.93 seconds with reported child peak
RSS 232,880 KiB. Its simulation SHA-256 was
`30da819cb1f8fc28c9df4435d09ab0a684c23b10634114ad1556ae0834e0ab6c`;
flood source was
`15d21f366644b03073fcc9a23388585e2b04b2ade63714dd0b287ad271b5af82`.
Both matched the initial execution and previous replays byte-for-byte.

## Rust NetCDF/HDF5 I/O consolidation

On November 30, the local I/O implementation was exercised in disposable copies
of the complete-contract workspace, with the preserved workspace and regional
rasters unchanged. The native baseline and Rust candidate processed the same
`zero` flood source on the 12,589 × 10,610 EPSG:4618 grid, covering 37 historical
and 25 forecast times. This qualifies an I/O implementation change, not another
engine run or a new observed flood-footprint comparison.

| Measurement | Native mask writer | Rust mask writer |
| --- | ---: | ---: |
| Processing, validation and publication | 17.71 s | 23.38 s |
| Peak process RSS | 376,176 KiB | 206,044 KiB |
| Published mask size | 57,887,787 bytes | 87,101,419 bytes |

These are individual Linux x86-64 release runs on a shared host, with workspace
copying excluded from the timers. They are not a controlled throughput benchmark
or a hardware-independent performance guarantee. The candidate used about 45%
less peak memory, took about 32% longer, and produced a file about 50.5% larger.
Allocated chunk counts and compression settings matched; the larger Rust DEFLATE
payloads explain the storage increase. Compression settings and scientific rules
were held constant.

Independent netCDF-C readback compared all 8,831,497,124 pixels: 8,281,295,980 at
native resolution, 517,801,928 at 4× and 32,399,216 at 16×. Every pixel matched.
The comparison also checked dimensions, times/bounds, coordinate values,
scientific metadata, typed fill/range attributes, chunks and DEFLATE level 1
without shuffle. h5py checked actual dimension-scale relationships and fill.
This is decoded equality; the files' byte encodings and physical sizes differ.

The separate release-mode frozen inundation test also passed all 4,344 frame
checks: four scenarios × 362 times × three resolutions, using unchanged source
identities, capture-script identity and expected pixel hashes. It completed in
1,000.14 seconds on the shared host. Frozen engine depths were the inputs; this
test neither executed MGB nor changed the recorded historical engine discrepancy.

A separate producer used the application's public store APIs to write grid
series, a grid frame, basin forcing, simulation and station-result fixtures.
Independent native reads checked all five layouts, including exact i64 mini ID
`9007199254740993`, f64 precision, signed flow and levels, zero, NaN/masks, i32
extremes, times and dimension-scale relationships. These are synthetic format
fixtures, not live provider acquisition or a return to persistent station-result
products.

The application reader also loaded the four archived ANA station files from a
disposable copy of the complete-contract workspace. All 184 sample labels,
missingness and f64 values matched independent netCDF-C decoding of those
existing files. This checks retained data through the new reader without another
provider request.

The candidate used rust-hdf5 0.7.16 with Rust compression and thread sharing,
under the locked application graph and Rust 1.99.1. External oracles were
netCDF4-python 1.7.5.1.post1 using netCDF-C 4.10.1, and h5py 3.16.0 using HDF5
2.0.0. Native Python decoders are isolated qualification tools, not application
or ordinary Rust-test dependencies. Resolved graphs and final Linux CLI/desktop
dynamic linkage no longer include native NetCDF/HDF5/zlib paths or their former
network/filter closure. Remaining native crypto paths are governed by the
[dependency deviations](../../docs/contracts/rules-exceptions.md#existing-deviations-without-approval).

The local adapter covers the application's flat canonical NetCDF-4 profile,
including compact/dense root links and bounded continuation metadata. It is not
a general replacement for every HDF5 layout or classic CDF format. IMERG's raw
grouped HDF5 decoding and each provider's registration retain their own tests;
the mask and synthetic-format checks do not establish live provider acceptance.
Windows runtime and operator graphics are separate, unverified qualifications.
The [implementation specification](../../.dev/changes/workspace-data-and-model-contract.md#station-file-management-and-netcdf-consolidation)
records final suite status and remaining work.
