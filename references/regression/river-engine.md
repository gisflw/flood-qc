# MGB Core river protocol qualification

The supported definition is `mgb-core-river`, targeting committed source
`d0d82d91cd116ffc5e1d7a774e699aeb9e927ebe`. Regional engine recipes are
incompatible and have no conversion or fallback. The preserved regional
[numerical expectations](rs-hourly/README.md) remain historical evidence.
They establish neither numerical equivalence nor scientific validity for this engine.

## Source and binary identity

The source was obtained with `git archive` of that exact commit, then built in a
fresh directory without building or modifying the active engine development tree.
The archive SHA256 was
`7bca7d2b7278b0c835b4f47195aaf909fdf37befa00dad8081356467576c32eb`.
Uncommitted development changes, including correction decay and changed checkpoint
formats, were excluded. This committed engine holds the preceding correction
through missing instantaneous observations and writes three- or four-field
assimilation companions.

The 2026-12-04 Linux x86_64 build used GNU Fortran 13.3.0
(`conda-forge gcc 13.3.0-2`), CMake 4.2 and the locked shared Pixi toolchain.
Configuration selected `CMAKE_BUILD_TYPE=Release` and `CMAKE_Fortran_COMPILER=gfortran`.
The generated flags were:

```text
-march=nocona -mtune=haswell -ftree-vectorize -fPIC -fstack-protector-strong
-fno-plt -O2 -ffunction-sections -pipe -isystem <pixi-env>/include
-I<pixi-env>/include -ffree-line-length-none -O3 -fopenmp
```

The executable SHA256 was
`04115cf0565b4571cda57b38ac4945126356ed954aa07ed0c0d08024078a243b`.
Its dynamic dependencies include GNU OpenMP and GNU Fortran, with an RPATH to
the selected Pixi environment's library directory. The executable is an external
process, separate from Rust application-library dependency policy.

## Direct engine evidence

The modern RS fixture archive SHA256 is
`d9b46c0e7f52480c07999efa72be11ebe54c3c821b451a0ad63d7cb5521c3746`.
Its extracted contents were used in separate disposable runs. The committed
`tests/regression/rs_inertial/verify.py` passed against the binary above:
six hourly intervals, a three-hour checkpoint/split run, selected field values,
local and outlet volume ledgers, lateral connection momentum, missing observation
correction retention and proportional–integral state restoration.
The discharge comparisons use relative tolerance `2e-5` and absolute tolerance
`0.03 m³/s`; the principal level comparison uses `0.001 m`.

This is direct engine evidence. It does not qualify Ops capture, timestamp
translation, generated forcing, result decoding or checkpoint consumption.
Ops restart remains explicitly disabled until its own continuous/split execution
qualification passes with the same frozen scientific inputs and settings.

## Byte and time interpretation

The checked Linux binary reads direct-access catchment vectors in input order.
Precipitation and ordinary output words are little-endian f32 on this qualified
platform. The filename extension alone establishes no portable encoding.
`flood_stage.bin` contains one int32 bottom elevation per catchment;
`flood_area.bin` contains 100 f64 areas per catchment. Climatology comprises
60 f32 catchment vectors ordered by variable, then month.

Each inclusive engine label advances one interval. Ops maps canonical rainfall
intervals `(start,end]` to engine labels at `start` and associates each resulting
row with `end`. Boundary series keep their original instantaneous timestamps;
interpolated series need valid closing coverage at the final physical end.
`discharge.bin` represents the final routing endpoint/last hydraulic substep,
`level.bin` represents raw metre elevation, and `flooded_level.bin` is signed
HAND-relative stage. The latter is compared directly with HAND, preserving zero
and negative values. Reconstructing it from the rounded level stream requires
a float-precision tolerance because the engine rounds the two outputs at different points.

Windows, other compilers, operator graphics hardware, new long regional runs,
and the former two-year native/legacy forcing inputs are not qualified by these checks.

## Checkpoint label qualification

The committed timestep loop writes mode-3 checkpoints before refreshing the
calendar from the current Julian date (`src/simulation/runner.f90`, lines
198–211). After the first interval it overwrites the initial filename; later
intermediate filenames lag their payload's physical time by one hour. The final
mode-1 call refreshes the calendar and writes the correct closing label
(`src/io/hotstart_io.f90`, lines 309–330). Ops rejects initial capture, maps
intermediate native labels once during capture, and publishes canonical physical
filenames. Retained checkpoint validation uses those canonical names directly.

A 2026-12-04 probe used the modern RS static fixture above, cold initialization,
and the same frozen six-hour Ops rainfall used for runtime qualification. It ran
one six-hour invocation with mode 3 and a separate three-hour invocation with
mode 1. All four six-hour native `2026022002` payloads were byte-for-byte identical
to the independent three-hour closing `2026022003` payloads:

| Payload | Bytes | SHA256 of both copies |
| --- | ---: | --- |
| Runoff | 1,463,336 | `a070f32112542f9ce885a342ed5d8117e096b23d7ff93ba3312d3190259945f5` |
| Inertial | 622,728 | `5855314515e238bdeb0d2885b55187f57887ae99b39c2b7b64344891696901c8` |
| Connection | 150,438 | `55b8cb9e0487f25554d902caf2934f4ef049111daa587ba2ff1170fa9b1c917d` |
| Assimilation | 946 | `89c55e17fba0fc7de9cefec6ca32d492f475688ff3a281f0a701e3f076ff2a24` |

Probe inputs, native outputs, comparison script and logs are preserved under this
worktree's `runs/river-state-timing-x02jpd0v`,
`runs/probe-river-state-timing.py` and `runs/river-state-timing.log`. This qualifies
the committed filename mapping, including the complete companion set; it does
not qualify restart consumption. Operational scenarios still invoke the model
once. Date arithmetic has separate day/month-boundary tests.

The six-vector little-endian f32 rainfall file SHA256 was
`bf43ce50e5a129b26ed68b87c94eb66de5e2627b876097981f841d4c69fa19e9`.
The synthetic station's successive interval totals were
`[0.125, 3.5, 0, 8, 0, 1.25]` mm; nearest-station interpolation supplied the same
value to each catchment. This is a timing probe, not observed-rain validation.

## Ops runtime evidence

The ignored Ops integration test passed on 2026-12-04 in 248.22 seconds with the
exact binary above, 8,649 catchments and six hourly intervals. Its cold-start
historical-only window spans physical `2026-02-20 00:00` through `06:00`, with
canonical output labels `01:00` through `06:00`. It checks the complete timeline,
precipitation and historical segment flags, and confirms one engine invocation
for the operational scenario.

A separate six-hour engine invocation consumed the frozen modern inputs and
identical rainfall bytes. Independent little-endian decoding matched every flow,
raw level and signed HAND-relative value exactly. Negative HAND-relative values
were present. Station charts at catchment 8649 matched
`(raw_level_m - 12.34) * 100` without prior rounding. A separate three-hour mode-1
control matched all four Ops-captured physical `03:00` checkpoint payloads
byte-for-byte, including the connection and assimilation companions.

The test exported the complete selected input set, deleted its original model
folder and observation database, then executed the portable selection in a new
receiver workspace. Flow and raw levels matched exactly. The fixture supplied
regional static geometry, parameters and hydraulic extensions; the rainfall was
synthetic. This qualifies the tested Ops execution, timestamp translation,
decoding, checkpoint capture and portable replay paths, without establishing
hydrological validity for a new regional forecast or qualifying Ops restart
consumption. Restart remains disabled.

The log is `runs/river-ops-qualification.log`; the preserved workspace is
`runs/river-ops-qualification-CUCoyQ`. Complete combined default/desktop checks
and release/graphics handoff belong to the final integrated source validation.

## Reproducing the Ops execution check

The ignored integration test requires an explicitly selected executable and an
extracted modern fixture. From this worktree root, the local qualification command
is:

```sh
MGB_RIVER_ENGINE="$PWD/runs/river-engine-build-d0d82d9/mgb_model" \
MGB_RIVER_FIXTURE="$PWD/runs/river-fixture/rs_inertial" \
CARGO_BUILD_JOBS=1 \
pixi run --locked --manifest-path /run/media/rb/DATA/projs/pixi.toml \
  cargo test --locked --test river_engine -- --ignored --nocapture --test-threads=1
```

It preserves its disposable workspace under `runs/river-ops-qualification-*`.
The test copies the fixture, changes only its copy to cold initialization and
explicit controller response settings, and supplies the synthetic rainfall above.
The source fixture and active engine development tree remain untouched.

## Routing capability limit

At the committed source identity above, `src/simulation/runner.f90` lines 49–56
sets every catchment's routing method from the global `routing_mode`, overriding
the retained `Hdr` input column. Ops stage, signed-flow and wind eligibility use
that global decision; they do not infer a mixed routing network from `Hdr`.

The Muskingum-Cunge path updates outgoing discharge in `inertial_q`
(`src/hydrology/river/muskingum_cunge.f90`, lines 567–568). It does not update
`water_surface_elevation`. Initialization calls `initialize_inertial_routing`
only when inertial catchments exist (`src/simulation/runner.f90`, lines 125–126),
while `src/io/output_io.f90`, lines 34–40, packs the elevation array regardless
of routing. A finite byte value from that uncomputed array is not a valid
hydraulic elevation. Ops therefore accepts the namelist syntax but rejects
Muskingum-Cunge execution before spawning the model: its canonical
simulation product requires hydraulic levels. The adapter supplies no invented
levels or automatic routing replacement. This is source-based capability
qualification; a future flow-only product would need its own contract and tests.
