# Rainfall collections and input updates

Acquire data with Chua outside Ops, and point the workspace at the existing
collection. Ops does not fetch providers, import provider payloads, manage source
revisions, or maintain a second rainfall catalog for collection selections.
The CLI and desktop run the same preparation and execution workflow.

## Chua station rainfall

Configure an existing collection directory and explicit dataset IDs:

```toml
[run]
time_zone = "America/Sao_Paulo"
reference_time = "now"
lookback_days = 5
forecast_days = 0
historical_rainfall = { kind = "chua_stations", collection = "/data/chua", datasets = ["inmet/automatic/A801/rain"] }
```

Relative collection paths resolve from the selected workspace. The selector
asserts that source labels identify the ends of hourly accumulation intervals.
Each dataset must declare `rain`, `mm`, `total`, `interval = "hourly"` and
`cadence_seconds = "3600"`, carry station coordinates, and have no numeric axes.
If supplied, `timestamp_position` must be `interval_end`; explicit intervals must
be exactly one hour ending at the label. Chua's INMET automatic saved-file parser
produces the supported native shape. This is shape qualification, not live
provider or hydrological qualification.

Offset timestamps and explicitly zoned local clocks align through Chua's time
API. Ambiguous or absent local hours, date-only rainfall, subhourly data, negative
rainfall and conflicting interval declarations fail. Zero and recorded missing
values remain distinct. Select one dataset per station. The first slice supports
station rain; Chua grids and forecasts, resampling, and combined hydraulic
observation/reference selections remain outside this route. Existing canonical
observation, IMERG and forecast workflows remain separately available.

```sh
mgb-ops operation prepare --workspace /region --output /region/prepared
mgb-ops operation run-all --workspace /region
# Override a workspace selection for one operation:
mgb-ops operation run-all --workspace /region \
  --rainfall-collection /data/chua --rainfall-dataset inmet/automatic/A801/rain
```

Desktop **New run** offers Chua collection/dataset fields and an explicit Apply
button. Forecast days accepts zero for historical-only runs. Run All reads the
collection, applies QC and ordered edits, prepares forcing, runs the selected
engine and publishes results. No acquisition action or provider configuration is
part of Ops. The shared Ops catalog may be created for retained model files; no
Chua rainfall station, series, samples, source revision or source file is
registered there.

## QC, edits and recipe replay

Preparation evaluates automatic precipitation QC over the selected interval,
masks flagged values in memory, then applies ordered explicit edits; the last
matching instruction wins. Missing rainfall that remains unfilled cannot become
engine forcing. Chua sources stay untouched.

`edits import --workspace /region --input edits.csv`
saves ordered instructions in `observation-edits.toml` for every rainfall source,
including runtime overrides of workspace defaults. Explicit registered-input
requests may still select stored replacement IDs. `edits export` and the
desktop observation edit controls use that same file. Until the first explicit
save, existing current-layout database edits remain readable; saving an empty
file explicitly clears them. There is one active writer, and runtime rainfall
overrides do not change edit lookup. The CSV columns and edit
semantics are defined in [observations](observations.md#selection-reviews-and-preparation).
Station IDs are `provider:station-code`, and series IDs are the Chua dataset IDs.
The admitted run records the edit values. Typed/scenario inputs can also supply
inline replacements; recipe replay uses its recorded instructions.

`inputs execute --workspace /region --inputs /region/runs/<id>.toml --engine /path/to/engine`
reopens the same collection and dataset selection, and computes QC, edits and
forcing again. Updated collection values can change the new result. Collection
availability is required, and replay is not a guarantee of historical rainfall
identity. A missing collection or invalid selection fails without replacing the
active result. Retaining a recipe retains its selectors and necessary model
files, without copying Chua rain or managing its revisions. Preparation diagnostics
and derived forcing remain disposable products.

## Independent canonical inputs and portable exports

Saved canonical observations, declared scalar/wind/grid inputs and registered
IMERG UTC days remain supported. `workspace imerg register` accepts a canonical
NetCDF day; Ops does not fetch NASA granules. Saved canonical forecasts use
[forecast import](forecasts.md), and scenario selection uses explicit asset IDs.
Provider names and cycle shorthands are not selectors.

Portable exports are separate from ordinary collection replay. Exporting inputs
or a completed-run bundle with a Chua rainfall dependency fails explicitly;
self-contained collection export is not implemented in this slice. No successful
bundle may silently depend on an unavailable external collection. Existing
portable canonical-input workflows keep their selected files and identities.
