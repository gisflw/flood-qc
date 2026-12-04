# Saved-data workflows

These workflows are available in the shared Rust library, the CLI, and the optional desktop. The desktop keeps the map open while its workers run. Each command that accepts `--request` reads an explicit JSON file unless its existing contract specifies TOML. New destinations are explicit.

| To work with | Go to |
| --- | --- |
| Observation and forecast intake, availability, or spatial QC | [Canonical data and review](#canonical-data-and-review) |
| Reservoir releases, wind, state capture, or geometry and soil edits | [Forcing, state, and calibration](#forcing-state-and-calibration) |
| Hydrographs, bulletin exports, or return-period maps | [Analysis and bulletins](#analysis-and-bulletins) |
| Run bundles, scheduled jobs, or email delivery | [Sharing and automation](#sharing-and-automation) |

## Canonical data and review

Provider acquisition and provider-payload normalization happen outside Ops.
[Chua rainfall collections](acquisition.md) feed ordinary run preparation directly;
the canonical import interfaces below remain available for independently prepared
scientific inputs.

- `mgb-ops workspace init --workspace /region` initializes the canonical assets. `observation import --assets /region/assets/registry.sqlite --input batch.json` accepts the serialized `ObservationBatch`. An identical row is a safe retry. Conflicting raw series or samples reject the batch. `observation inventory` accepts an array of `Station` records and updates metadata for existing provider and station identities.
- Point and period edits target a station and variable. Selected instructions apply in order, with the last matching instruction winning. An explicit exclusion edit removes availability. Effective flow uses exact hourly labels and shows unchanged off-hour observations in series views.
- `forecast import-canonical --workspace /region --source forecast.nc --provider ecmwf --model ifs --product fc --cycle 2026-07-20T00:00:00Z` registers a canonical native NetCDF grid in the workspace catalog. In desktop **Import**, enter the cycle as a local `YYYY-MM-DDTHH:MM:SS` value.
- `mgb-ops observation availability --request review.json` accepts an `ObservationReviewRequest`. Select the observation registry database, station IDs or provider codes, variable, local `end`, and `window.kind` (`recent72_hours`, `month`, or `explicit` with `start`). The month query uses the calendar month containing `end`. Select series and ordered replacement IDs or inline instruction values when needed. The result distinguishes missing rows, nulls, exclusions, and valid values.
- `mgb-ops observation spatial-qc --request review.json --interpolation idw.json` compares each target station's raw rainfall to IDW from other stations' effective rainfall. Use `--station` for one target. Totals and residuals use matching valid hourly pairs. The report includes expected, observed, and matched hours. Findings do not change stored measurements.


Export and edit the workspace's ordered instructions as CSV.

```sh
mgb-ops edits export --workspace /region --output replacements.csv
mgb-ops edits import --workspace /region --input replacements.csv
```

Import replaces the observation edit list in a single transaction and preserves
row order. A header-only CSV clears the list. An empty observation value excludes
the measurement. Export writes to a new path.

## Forcing, state, and calibration

Use the **Forcing and state** form or pass the optional run parameters
`--forcing`, `--hot-start`, `--calibration`, `--geometry` and `--routing`.
The forcing, hot-start and calibration flags accept structured values.
Resource paths resolve from the workspace.

- Canonical schedules contain `time_zone` and `samples` with `series_id`, `at`, and `flow_m3s`. User-authored wind tables replace `flow_m3s` with `wind` containing `speed_mps` and `direction_degrees`. The `at` labels are local hours. Use `null` for missing values. `mgb-ops forcing import --kind reservoirs|wind --input ... --output ...` validates a JSON import and stores the validated user table as TOML. Acquired paired wind is canonical NetCDF. Select them in **Forcing and state** or through `--forcing`.
- `forcing.mappings.sites` contains explicit river sites: `id`, `mini_id`, `role` (`local` or `outlet`), `quantity` (`flow` or `stage`), `sampling` (`instantaneous` or `interpolated`), `response_seconds`, `kp`, and `source`. An observed source has `kind="observed"` and `series_id`; a schedule source has `kind="schedule"` and `series_id`. There is one local target per catchment; a distinct outlet condition may coexist. A supplied site selection defines the local target set while inheriting the reviewed baseline outlet hydraulics. An explicit outlet mapping replaces the baseline condition for that outlet catchment. Site IDs and generated series must not collide with inherited outlets or their references. Sources retain their observation/schedule identity. No automatic precedence or QOBS/substitution mapping is applied. Local controllers use the explicit response and gain; outlet records use their hydraulic condition and optional `fallback` (`bankfull` with `offset_m`, or `slope` with `metres_per_km`).
- Flow observations are instantaneous m³/s. Inertial flow may be signed; Muskingum flow must be nonnegative. Stage observations are centimetres in the station reference; their observed source must supply `stage_offset_m`, including an explicit zero when appropriate. Ops converts `cm/100 + offset` into the geometry datum. Unknown offsets fail. Selected point/period instructions apply in order before serialization, retaining exclusions, zero and missing values. Instantaneous missing observations hold the committed engine's previous correction; they never become zeros.
- Wind mappings select `catchments`, `series_id`, `river_azimuth_degrees`, `stress_coefficient` and `missing_policy="reject"`. Every run-start sample and the closing direction sample must be present. Ops writes the modern per-catchment speed vector, wind parameter table and timestamped direction files; there is no negative missing sentinel. Unselected catchments keep their reviewed speed, stress parameters and direction references. Generated direction IDs cannot overwrite retained references.
- State capture selects a whole-hour physical scenario boundary after at least one interval and retains a dynamically sized paired checkpoint with required companions. Initial-state capture is rejected because the committed engine overwrites it. Native intermediate checkpoint labels lag one interval; retained filenames and the manifest identify the actual physical time. `hot_start.use_bundle` is rejected pending Ops restart qualification. The reviewed namelist chooses routing; a conflicting run routing override fails. See [execution](operations.md#engine-and-canonical-results) and [qualification](../../references/regression/river-engine.md).
- `calibration geometry` accepts `--input`, an optional `--edits` JSON array or `--channel-table`, and `--output`. The channel table uses `mini;width;depth`. `calibration soil` accepts `--geometry`, `--hrc`, optional `--input`, optional `--edits`, and `--output`. Save to a new file. The desktop **Geometry editor** and **Soil editor** expose the same edits and can select the saved version for the current run. The corresponding CLI parameters are `--geometry` and `--calibration's use_edited_geometry value`. Preparation stages the validated files in the engine's private input and records their integrity references.

## Analysis and bulletins

- `mgb-ops series analyze --request hydrograph.json [--output graph.csv|graph.png]` accepts a regular series request in `series`, an optional `comparison_station`, `adjustment`, and `thresholds`. The request may include multiple retained runs and scenarios. Bias kinds are `none`, `recent` with `max_age_hours`, and `ar1` with optional `alpha` (0.97 by default). The adjustment may contain an additive `offset`, `band_percent`, and `rating_curve` points (`level_cm`, `flow_m3s`). Thresholds have `name` and `value`. Series exports include raw and analyzed values, dates, identity, and reported gaps. `series export-batch` accepts an array of `{name, request}` entries and publishes a new directory with CSV and PNG per entry.
- `mgb-ops report generate --request bulletin.json` accepts `trial`, `scenario_id`, `observations`, `geometry` (MINI topology), `profile` (TOML), `output`, and optional `map_geometry` (vector source). The profile selects `title`, `basin`, `outlet_mini_id`, `history_hours`, `forecast_hours`, `forecast_lead_hours`, signed `rainfall_windows`, and `[[stations]]`. Set `comparison_scenarios` to include min/max forecasts and coverage at each requested lead. Each station supplies `station_id` and can specify `mini_id`, labels, observation series, and adjustment. Set `catchment_layer` with `map_geometry` to include a catchment map. The new output directory holds PDF, offline HTML, Markdown, PNG figures, and relevant CSVs. The desktop **Bulletins** page can preview the tables and figures before export.
- `mgb-ops report return-period --request map.json` accepts `trial`, `scenario_id`, `topology` (MINI), `geometry` (vector source), `layer`, threshold TOML `thresholds`, `forecast_day` (first day is 1), and `.geojson` `destination`. Each `[[mini]]` sets `mini_id` and nested `[[mini.thresholds]]` set `years` and `flow_m3s`. The export uses 24 exact hourly forecast cells. Incomplete coverage omits the return-period class.

## Sharing and automation

- `mgb-ops run export --run ... --output ... [--inputs INPUT_SET]` writes a verified directory bundle. Export before replacing the active run to keep charts, canonical results, and inundation products. Managed workspace results automatically include their matching registered [input selection](inputs.md). A detached result can take an explicit matching input set. Regeneration requires a matching installed executable. The bundle excludes the executable.
- `mgb-ops run import --workspace ... --bundle ... --output ...` verifies a bundle and copies it to an explicitly selected location outside the managed cache. Open that directory as a comparison run in the desktop. `run regenerate --workspace ... --bundle ... --engine ...` republishes the active run after successful execution with a matching local executable.
- `mgb-ops automation validate --workspace ... --config ...` checks a scheduler TOML. Define jobs with an ID, timezone, hour, optional minute, and steps. Step kinds are `prepare`, `execute`, and `run_all`. Prepare and Run All use workspace defaults and automatic scenarios at the scheduled reference. Execute takes `prepared` to select a frozen preparation. Execution steps require `replacement = "retain"` or `"discard"` for the active experiment. Retention preserves recipes and inputs; results remain disposable. Report, export and email actions can follow execution.
- Run `automation serve --workspace ... --config ...` in a foreground process or start scheduling in the desktop. `automation status --workspace ...` lists durable per-slot outcomes. `automation run-now --workspace ... --config ... --job ...` runs an explicit job. The scheduler uses the workspace lock and records interrupted or missed slots without automatically rerunning them. An elapsed slot is not replayed on startup.
- Configure a local `[smtp]` table with `host`, `tls` (`implicit` or `starttls`), `from`, `to`, optional `port`, and paired `username` and `password_env` when authentication is required. Keep the password in the named environment variable. Configured execution steps send their attachments after successful production. `automation send` takes a subject, body file, and optional repeated attachment paths to deliver existing files. SMTP delivery has its own recorded outcome.
