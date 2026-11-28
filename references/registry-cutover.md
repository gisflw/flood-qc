# Preserved regional registry cutover

This record preserves provenance for the regional workspace created on
2026-11-27. It is historical evidence, not a supported conversion workflow.
The application no longer contains storage conversion commands or readers for
that layout. The [storage rules](../docs/contracts/rules-exceptions.md#persistence-and-reproducibility)
own the current requirements.

The cutover preserved the original directory as
`/workspace/mgb-ops/target/workspace.pre-registry-20261127`. Before preservation,
all 2,098 original entries were checked for unchanged bytes, modes,
modification times and symlink targets. The resulting workspace remains separately preserved at
`/workspace/mgb-ops/target/workspace`; its original ledger is
`source/legacy-records/conversion.toml`. These artifacts remain outside Git.
They must not be opened for writing or upgraded by the current application.

The independent comparison covered 2,001,960 samples, including 1,116,615 valid
zeros, 440 stations, 414 series, six replacements, 101 offsets and 810 inventory
entries. SQLite integrity and foreign-key checks passed. The source did not
have acquisition coverage or complete response provenance; that unknown state
was preserved. Existing run outcomes and unchanged flood masks retained indexed
original-manifest evidence. The cutover took 66.8 seconds and reached a
1,390,816 KiB child peak RSS on that host; this single measurement is not a
performance benchmark.

Release preparation and the zero, ECMWF and NOAA scenarios completed. After the
disposable source workspace was removed, an independent portable replay matched
all twelve engine flow and level streams byte-for-byte. This was a same-host
repeat. The separate [historical engine qualification](regression/rs-hourly/rust-qualification.md)
records the frozen-environment limitation and remains authoritative for it.

The subsequent fresh-workspace qualification starts with an empty registry and
live acquisitions. It inherits none of this database, history, selections,
results or conversion records.
