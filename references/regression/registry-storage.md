# Regional storage qualification

This record owns the November 28, 2026 Linux evidence for typed storage, a new
regional workspace, numerical preservation and retention costs. Current behavior
belongs to the [storage rules](../../docs/contracts/rules-exceptions.md#persistence-and-reproducibility)
and [operations contract](../../docs/contracts/operations.md). The
[earlier cutover](../registry-cutover.md) and all frozen RS evidence remain
preserved separately. Workspace locations are in [AGENTS.md](../../AGENTS.md#sources-and-experiments).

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
