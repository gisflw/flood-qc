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
