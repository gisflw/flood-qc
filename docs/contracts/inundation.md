# Inundation masks

MGB Ops can produce a modeled inundation mask for a successful scenario from
the mgb-core river engine layout. The input rasters are regional workspace files. Processing
uses the chosen run, scenario, and raster paths directly.

## Required rasters

- A single-band HAND GeoTIFF with heights in decimetres above the floodplain
  reference.
- A single-band integer catchments GeoTIFF on the same pixel grid and CRS.
  Positive pixel values are model MINI IDs. Zero and NoData provide no coverage.

Both grids must be north-up and declare SAD69 (`EPSG:4618`) or WGS84
(`EPSG:4326`). Dimensions and affine alignment must match. An unknown positive
catchment ID fails validation. Use `0` or a NoData value below `2^53` in magnitude
for 64-bit integer catchment grids. Provision these static rasters once per regional
model. See [RS raster provisioning](../../references/regression/rs-hourly/inundation.md)
for the sources and assumptions used for RS Hydro.

## Produce a mask

The standard CLI build includes the processor.
See the [build prerequisites](../../README.md#development).

```sh
mgb-ops inundation process \
  --run /region/cache --scenario <scenario-id> \
  --hand /region/data/source/HAND_Flood.tif \
  --catchments /region/data/source/catchments.tif
```

Use `--workspace /region --scenario <scenario-id>` to process the active run
using paths from `config.toml`. When `spatial.catchment_raster` is omitted,
rasterize the GeoPackage's `mini_catchments.mini_id` polygons by pixel centre
on the HAND grid. Cache the aligned raster under `work/.spatial/` for reuse
with the same inputs. An explicit run uses its selected raster pair.

The chosen scenario must be complete and have `<scenario>/flood_source.nc`
inside the active cache or explicitly exported bundle. Each source comes from
that scenario's single full-interval ordinary HAND-relative output. It preserves the
simulation's time and MINI axes and selected geometry, without historical-prefix
stitching. Runs without depth support remain usable for their other results.

The processor writes `<scenario>/flood_mask.nc` beside that source. Add `--json`
for the structured processing result. Repeating the same inputs reuses the
existing product. Use `--replace` to publish a product from changed inputs.
Failed or cancelled processing leaves any existing product available.

## Mask and display

`inundation_mask(time, y, x)` is a categorical NetCDF-4 variable on the original
grid. `0` is eligible and dry, `1` is wet, and `255` is excluded or unavailable.
Wet cells must have valid coverage and a modeled stage strictly above their
HAND height converted from decimetres to metres, including zero and negative
HAND heights. The stage in this comparison is signed `flooded_level.bin`, stored as
`hand_relative_level` in the flood source. It is already relative to HAND; no
channel-depth subtraction or clipping is applied. NoData and cells without a valid catchment remain
excluded. Time coordinates use
the run's local valid times. The desktop shows the timezone in the bottom strip. The
product records the input identities and threshold method. Coarser display
overviews represent wet area as a fraction of each block.

Open **Map → Modeled inundation** in the desktop and choose a scenario from
the active run. Use the arrows to step one hour, drag the slider, or enter a local
valid hour as `YYYYMMDD-HH` and press Enter or **Go**. The controls show the
selected hour and the forecast boundary. The display reads the mask independently
of the source rasters. Both NetCDF files are included in a shared bundle when
present at export.
When the workspace replaces the active run, it retires its old masks and flood
sources. The run record retains the input identities and digests for reprocessing.

Readers validate required variables, dimensions, types, coordinate and time units,
mask ranges, CRS and provenance relationships directly. No application
schema-version field is emitted or required. Pixel validation remains lazy and
bounded to requested windows; timeline and coordinate buffers must have exact
lengths. Mask provenance binds to the authoritative run record.
