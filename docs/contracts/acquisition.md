# Acquisition and input updates

Acquire ANA observations, ECMWF IFS precipitation, and NOAA GFS precipitation in a
selected workspace. Chua is the direct Rust acquisition dependency for these
providers and the supported BNDMET rain/wind, ONS hourly and IMERG Early routes.
The catalogs feed the existing observation and forecast
selection workflows.

```sh
mgb-ops observation acquire --workspace /regional/workspace --json
mgb-ops observation import-ana-csv --workspace /regional/workspace --input saved/observed.csv --json
mgb-ops forecast acquire --workspace /regional/workspace --json
mgb-ops operation run-all --workspace /regional/workspace --json
```

In desktop Processing, **Acquire inputs** exposes the first three actions and
**New run → Run All** acquires the configured inputs and executes the run. Jobs shows provider
progress, committed results, and failures. Leave the reference blank to use
`run.reference_time`. When that setting is `now`, acquisition uses the current
local hour. Supply a local, hour-aligned `YYYY-MM-DDTHH:00:00` value with
`--reference-time` to override it. Cancellation stops after
the current bounded request or write and preserves committed data. NOAA spacing
is interruptible.

Workspace commands read `config.toml`. Set the enabled providers under
`[acquisition]` and the forecast bounds under `[spatial]`. Defaults are 90
observation days, 30 days per request window, a 15-second timeout, four forecast
cycles, and a 2.0 buffer fraction. The adapters aggregate rain by sum and level
and flow by mean.

```sh
mgb-ops observation import-inventory --workspace /regional/workspace --input /regional/workspace/source/history_station_inventory.csv
```

Import the ANA station inventory before acquisition. Use `observation
export-inventory --workspace /regional/workspace --output inventory.csv` to
export the saved inventory for editing. Per-station variables are
stored with the station inventory in `assets/registry.sqlite`. Acquisition
updates the canonical assets. ANA downloads are discarded after registration;
forecast and additional provider registration are described below. CLI JSON reports
station or provider outcomes.
Standalone acquisition keeps successful sibling results on failure or cancellation.

## CLI download progress

For `observation acquire`, `forecast acquire`, and the download phase of
`operation run-all`, the CLI shows live progress on stdout in text mode and
stderr with `--json`. A terminal shows the active ANA station, request window,
row count, and a requesting or loading spinner. Redirected output and
`TERM=dumb` use one completion line per station. Forecast output lists each
attempted cycle and the provider's outcome. A terminal also shows the current
forecast lead. Completion lines report whether the station had data and whether
each forecast asset was registered or reused.

The forecast buffer expands each edge by its axis span times the configured
fraction. The expanded bounds must fit within geographic limits. Forecast
providers are unique and processed in configured order. ANA reads station
selection and enabled variables from the canonical inventory.

## ANA observations

ANA is the integrated workspace station-acquisition path. BNDMET/INMET and ONS
use [additional source acquisition](#additional-source-acquisition)
for later ingestion.

```mermaid
flowchart TD
    accTitle: ANA station acquisition and downstream preparation
    accDescr: Inventory and settings select stations and uncovered dates. ANA responses are normalized into immutable hourly station datasets and their catalog and coverage publish together. Review and forcing preparation follow acquisition.
    inventory[Import inventory CSV] --> stations[Canonical stations and enabled variables]
    stations --> plan[Select stations and uncovered dates]
    settings[Settings and reference hour] --> plan
    coverage[Saved full-day and partial-day coverage] --> plan
    plan --> fetch[Request ANA XML in bounded date windows]
    fetch --> raw[Temporarily capture XML and normalize readings]
    raw --> hourly[Convert to canonical hourly samples]
    hourly --> commit[Publish raw-series updates]
    commit --> record[Record successful request coverage]
    record --> coverage
    commit --> review[Later: review and QC]
    review --> freeze[Freeze run inputs and prepare forcing]
```

### Inventory and request selection

| Inventory column | Role |
| --- | --- |
| `provider_code`, `station_code` | Provider identity; acquisition selects ANA rows from a mixed-provider inventory |
| `station_name` | Display name, updated for known stations |
| `latitude`, `longitude` | Station coordinates, updated for known stations |
| `observed_variables` | Enabled `rain`, `level`, and/or `flow`; `none` disables requests for that station |

Station codes match after trimming whitespace and leading zeros. Import retains
existing station identities. Acquisition reads the saved canonical inventory;
editing the original CSV takes effect after another inventory import.

For each selected station, acquisition considers São Paulo calendar dates in
the configured lookback window. Coverage is keyed by station and the selected
variable set. Stations are processed sequentially; consecutive uncovered dates
are grouped into requests bounded by the configured window size.

| Coverage or request condition | Action |
| --- | --- |
| Historical date has no successful coverage record | Fetch the date |
| Historical date was successfully requested, including an empty response | Reuse coverage and skip the date |
| Current provider day is covered through the requested reference hour | Reuse partial-day coverage |
| A later current-day hour is requested | Fetch that day again |
| `--force` is supplied | Request all dates in the configured window again |

Missing measurements alone do not invalidate successful historical coverage.
Use `--force` to retrieve revisions or retry a previously empty historical day.
Full-day and partial-day coverage are stored in typed relational tables with
station dataset references in `assets/registry.sqlite`, in the same acquisition
transaction as response provenance. Immutable station sample files are installed
before that transaction commits. Future and incomplete-hour
readings are excluded using the current completed-hour cutoff.

### Source provenance and normalization

Requests use the [ANA ServiceANA operation](https://telemetriaws1.ana.gov.br/serviceana.asmx?op=DadosHidrometeorologicos).
XML downloads are temporary. Registration preserves the response checksum,
byte length, provider, station, requested variables and dates, reference time and
source format, without retaining a path to a discarded response. Chua native
batches pass directly to canonical registration; station sample files register
automatically.
Successful registration reports its `canonical_revision` rather than download
paths; failed or skipped station outcomes may have no revision.
CSV imports preserve the user's original file and create no permanent copy.

The CSV columns are `provider_code`, `station_code`, `observed_at`,
`variable_code`, and `value`. Source timestamps are reduced to minutes and
normalized to São Paulo local time for CSV. Import converts them to the
observation store's declared timezone and groups readings into hour-ending
buckets: readings at 10:15 and 10:45 contribute to the sample labelled 11:00;
a reading exactly at 11:00 also belongs to that bucket.

| Variable | Hourly aggregation | Canonical value |
| --- | --- | --- |
| Rain | Sum | Finite f64 millimetres |
| Level | Mean, then nearest integer with ties to even | Signed i32 centimetres |
| Flow | Mean | Finite f64 cubic metres per second |

Empty source values yield no sample. Numeric zero is valid. The
[observation contract](observations.md#data-model) defines canonical schemas
and missing-value semantics.

### Publication, failures and downstream use

Incoming values revise the station's unambiguous raw series in one transaction;
a raw series is created when needed. The station samples and their complete and
partial acquisition coverage publish in the same revision. Higher-ranked series, manual replacements, and already
frozen run inputs retain their values. The regular
[canonical JSON intake](saved-data.md#canonical-data-and-review) still rejects
conflicting raw samples.

| Outcome | Retained data |
| --- | --- |
| Station succeeds | Immutable raw observation files, catalog, source provenance and coverage |
| Station fails | Previously committed data; the failure is reported and other stations can continue |
| Acquisition is cancelled | Committed station data; temporary downloads are removed |

Acquisition stores raw canonical measurements. Revising a rainfall value clears
its stale automatic flags in the new revision; frozen historical revisions retain
their values and flags. Automatic precipitation flags,
ordered manual replacements and interpolation belong to later
[review and preparation](observations.md#selection-reviews-and-preparation).
Run All completes acquisition before [registering its selected inputs](inputs.md).

Chua owns HTTP orchestration, provider parsing, native semantic interpretation,
and reusable temporal normalization. Ops validates the typed native metadata and
applies its canonical schemas, publication, QC and operator corrections. It does
not create a mutable Chua collection as a replay authority. Additional Chua
providers require qualification against an Ops schema before exposure.

Each successful independent source supplies its actual byte checksum and length,
request bounds and native interval/cycle metadata. Forecast leads and ECMWF index
responses retain separate typed child receipts. No concatenated source checksum
is invented. Private source guards survive through canonical commit or abort;
imports hash and decode the same bounded private snapshot while preserving the
user's original. Cancellation is checked around decoding and before publication.
Unavailable, invalid, authentication, cancelled, local and sink failures remain
distinct; only unavailable forecast cycles trigger fallback. A later failure
preserves published independent siblings and their precise report outcomes.

## Forecast acquisition

- ECMWF IFS Open Data 0.25° `fc` surface `tp` uses 00 and 12 UTC cycles, with
  0–144 h every three hours and 150–360 h every six hours. Acquire individual
  fields using the published index and ranges, then crop locally.
  [ECMWF product schedules](https://confluence.ecmwf.int/spaces/DAC/pages/272310539/ECMWF%2Bopen%2Bdata%2Breal-time%2Bforecasts%2Bfrom%2BIFS%2Band%2BAIFS),
  [ECMWF byte-range protocol](https://confluence.ecmwf.int/spaces/DAC/pages/738041083/ECMWF%2Bopen%2Bdata%2Bgetting%2Bthe%2Bdata)
- NOAA NOMADS GFS 0.25° surface APCP uses 00, 06, 12, and 18 UTC cycles, with
  3–240 h every three hours and 252–384 h every twelve hours. Request the
  buffered region with at least ten seconds between requests. A fresh cycle
  takes at least 15 minutes before transfer and processing time.
  [NOAA GRIB Filter guidance](https://nomads.ncep.noaa.gov/info.php?page=gribfilter)

Start with the latest scheduled cycle at or before the reference. An unavailable
cycle falls back within the configured lookback. Invalid GRIB2, conflicting
assets, and local persistence errors are reported for that provider. Reuse
verifies the normalized grid, complete native schedule, requested crop, and
timezone. It works after removal of the original download. Use `--force` to fetch
again and publish a verified replacement for the same logical asset in the [forecast catalog](forecasts.md#native-values-and-persistence).
A failed provider leaves successfully registered sibling forecasts available.

## Run All

Run All resolves the reference once, then acquires and registers inputs before
[selecting scenarios](operations.md#scenarios) and freezing the run. Forecasts
that remain unavailable appear in the acquisition report. Automatic selection
uses the usable catalog cycles. Explicit selections require their chosen cycle
and coverage. A failed or cancelled run leaves the previous active generation
available.

## Registered IMERG

IMERG acquisition automatically publishes complete regional UTC days as flat
`assets/objects/observed/<id>.nc` objects in the typed catalog. Select those IDs
with `run.historical_rainfall = { kind = "imerg", object_ids = [...] }` or its typed
run/scenario override. Selected days must cover the complete historical axis;
missing coverage does not fall back to stations. Revisions coexist and replay
pins the selected versions.

`register_workspace_imerg` and the explicit registration command also accept a
user-supplied canonical day. The original import stays untouched and its checksum
is recorded as canonical-import provenance; it is not represented as an acquired
NASA granule. Normal acquisition needs no promotion command.

## Additional source acquisition

These commands acquire, normalize and register directly in the workspace:

```sh
mgb-ops acquisition bndmet --workspace /region --product rain --station A801 --start 2026-11-21 --end 2026-11-22
mgb-ops acquisition bndmet --workspace /region --product wind --station A801 --start 2026-11-21 --end 2026-11-22
mgb-ops acquisition ons --workspace /region --reservoir GRFURN --start 2026-11-21 --end 2026-11-22
mgb-ops acquisition imerg --workspace /region --start 2026-11-21T00:00:00Z --end 2026-11-22T00:00:00Z --bbox=-59,-35,-48,-26
```

The Rust API accepts `SourceAcquisitionRequest { workspace, source, time_zone }`.
The output timezone defaults to America/Sao_Paulo in the CLI and must match an
existing station registry before downloading. Source UTC labels are converted
explicitly. Downloads occupy private temporary directories under `downloads/`
and are discarded on completion, failure or cancellation; a later acquisition
removes abandoned owned staging directories. User-supplied import files are
never used as disposable downloads.

Reports identify registered paths and station revisions, independent issues,
terminal errors and cancellation. A sibling failure or cancellation preserves
already committed datasets and their reported identities. Credentials do not
enter reports or scientific files. BNDMET/ONS source hashes, byte lengths,
product/request identity and date bounds are retained with station revisions;
meteorological/grid source rows use typed catalog columns.

- BNDMET requires `INMET_API_KEY`. Inclusive provider calendar-date requests are
  bounded to 30 days per station/product. I175 rain becomes hour-ending sums in
  mm. Identical duplicates count once; conflicting duplicates reject that station
  contribution. Failed request/parse windows are reported rather than marked
  covered. Successful sparse samples preserve explicit missing values and zero.
  I111 speed (m/s) and I113 direction (degrees clockwise from north, indicating
  the direction from which wind comes) pair at the same instant. An absent
  component makes the whole vector missing. No scalar averaging of directions
  occurs. Acquired wind is canonical paired NetCDF, reusable as an additional
  forcing input. [BNDMET access](https://ajuda.decea.mil.br/base-de-conhecimento/como-solicitar-e-preencher-o-formulario-da-api-bndmet/)
- ONS downloads monthly hourly CSVs and registers separate reservoir inflow and
  outflow station/series identities in m³/s. Signed inflow, zero and explicit
  missing values are preserved. São Paulo 23:59 labels become next midnight;
  unexpected non-hourly labels and conflicting hours are reported and omitted.
  Successful monthly contributions retain their actual monthly source bounds.
  Measured outflow does not become an operator release schedule.
  [ONS hydraulic observations](https://dados.ons.org.br/dataset/dados_hidrologicos_ho)
- IMERG requires `EARTHDATA_TOKEN` with GES DISC access. Each UTC day discovers
  Early Run V07 half-hours via CMR, crops HDF fields and publishes independently.
  The requested range is complete UTC days, at most 31 days, with bounded area
  and output size. A complete acquired day requires 48 distinct source IDs,
  hashes, byte lengths and matching UTC half-hour intervals on one grid. Hourly
  depth is half the sum of both mm/h rates. Either half missing at a cell makes
  the hour missing; missing granules or a changed grid prevent publication of
  that day. Earlier successful days survive later-day failure. Canonical grids
  have explicit UTC bounds, coordinates and masks; processing provenance also
  records the requested operation timezone.
  [IMERG documentation](https://gpm.nasa.gov/resources/documents/imerg-v07-technical-documentation)

The common application intake API also registers declared meteorological scalar
station data, including signed temperature, through canonical NetCDF and the
same catalog publication path. Its declaration specifies variable, units,
instantaneous or interval-ending support, optional valid range, timezone,
ordered labels and validity masks. Interval samples include explicit bounds.
Paired wind declares its angular convention and enforces matching component
missingness. Repeated native values with changed source provenance receive an
independent immutable provenance revision. These schemas and fixtures do not
claim a live temperature provider. New provider-specific normalization and
interpolation choices remain separate work.

### Declared meteorological grids

`register_meteorological_grid` accepts a `MeteorologicalGridDataset` with an
explicit scalar variable name, units, optional valid range, operation timezone,
regular grid and interval bounds. The declared statistic is mean, accumulation,
minimum or maximum, recorded as CF `cell_methods`. Every interval must match the
declared interval-ending duration. Instantaneous grids require their own schema
and are rejected by this API.

Values are f64 with explicit masks; signed temperature, valid zero and missing
cells remain distinct. Registration validates the native file and typed catalog
metadata before publication. Revised provenance creates another immutable object
even if its numerical payload is identical. These common station/grid APIs do
not add a live temperature provider or temperature interpolation and forcing.
