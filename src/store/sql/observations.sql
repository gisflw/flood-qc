-- Canonical stations, series and values, with scientific revision history.
-- A revision selects the last value at or before its ID for each natural key.
CREATE TABLE registry (
    id TEXT PRIMARY KEY,
    time_zone TEXT NOT NULL
);
CREATE TABLE observation_revision (
    id INTEGER PRIMARY KEY CHECK (id > 0)
);
CREATE TABLE station (
    station_id TEXT PRIMARY KEY,
    provider_code TEXT NOT NULL,
    station_code TEXT NOT NULL,
    revision INTEGER NOT NULL REFERENCES observation_revision(id),
    UNIQUE (provider_code, station_code)
);
CREATE TABLE station_metadata (
    station_id TEXT NOT NULL REFERENCES station(station_id),
    revision INTEGER NOT NULL REFERENCES observation_revision(id),
    name TEXT NOT NULL,
    latitude REAL,
    longitude REAL,
    PRIMARY KEY (station_id, revision),
    CHECK ((latitude IS NULL AND longitude IS NULL) OR
           (latitude IS NOT NULL AND longitude IS NOT NULL AND
            latitude BETWEEN -90 AND 90 AND longitude BETWEEN -180 AND 180))
);
CREATE TABLE observation_series (
    series_id TEXT PRIMARY KEY,
    station_id TEXT NOT NULL REFERENCES station(station_id),
    revision INTEGER NOT NULL REFERENCES observation_revision(id),
    variable TEXT NOT NULL CHECK (variable IN ('rain', 'flow', 'level')),
    state TEXT NOT NULL CHECK (state IN ('raw', 'curated', 'approved')),
    unit TEXT NOT NULL,
    interval_seconds INTEGER,
    created_at TEXT NOT NULL,
    CHECK ((variable='rain' AND unit='mm' AND interval_seconds=3600) OR
           (variable='flow' AND unit='m3/s' AND interval_seconds IS NULL) OR
           (variable='level' AND unit='cm' AND interval_seconds IS NULL))
);
CREATE INDEX observation_series_selection ON observation_series(station_id, variable, state, created_at);
CREATE TABLE observation_dataset (
    object_id TEXT PRIMARY KEY,
    series_id TEXT NOT NULL REFERENCES observation_series(series_id),
    revision INTEGER NOT NULL REFERENCES observation_revision(id),
    first_at TEXT NOT NULL,
    last_at TEXT NOT NULL,
    sha256 TEXT NOT NULL CHECK (length(sha256)=64),
    byte_length INTEGER NOT NULL CHECK (byte_length>0),
    CHECK (first_at<=last_at)
);
CREATE INDEX observation_dataset_selection ON observation_dataset(series_id, first_at, last_at, revision);
CREATE TABLE observation_replacement (
    replacement_id TEXT NOT NULL,
    revision INTEGER NOT NULL REFERENCES observation_revision(id),
    deleted INTEGER NOT NULL CHECK (deleted IN (0, 1)),
    position INTEGER NOT NULL CHECK (position >= 0),
    station_id TEXT NOT NULL REFERENCES station(station_id),
    variable TEXT NOT NULL CHECK (variable IN ('rain', 'flow', 'level')),
    kind TEXT NOT NULL CHECK (kind IN ('point', 'period')),
    start_at TEXT NOT NULL,
    end_at TEXT,
    action TEXT NOT NULL CHECK (action IN ('exclude', 'replace')),
    value REAL,
    reason TEXT NOT NULL,
    PRIMARY KEY (replacement_id, revision),
    CHECK ((action='exclude' AND value IS NULL) OR (action='replace' AND value IS NOT NULL)),
    CHECK ((kind='point' AND end_at IS NULL) OR
           (kind='period' AND (end_at IS NULL OR end_at>start_at)))
);
CREATE TABLE station_offset (
    station_id TEXT NOT NULL REFERENCES station(station_id),
    revision INTEGER NOT NULL REFERENCES observation_revision(id),
    mini_id INTEGER NOT NULL CHECK (mini_id > 0),
    offset_m REAL NOT NULL,
    PRIMARY KEY (station_id, revision)
);
CREATE TABLE level_reference (
    station_id TEXT NOT NULL REFERENCES station(station_id),
    kind TEXT NOT NULL CHECK (kind IN ('attention', 'alert', 'flood', 'severe', 'historical')),
    date TEXT NOT NULL,
    level_cm REAL NOT NULL,
    revision INTEGER NOT NULL REFERENCES observation_revision(id),
    deleted INTEGER NOT NULL CHECK (deleted IN (0, 1)),
    PRIMARY KEY (station_id, kind, date, level_cm, revision),
    CHECK ((kind='historical' AND date!='') OR (kind!='historical' AND date=''))
);
CREATE UNIQUE INDEX level_threshold ON level_reference(station_id, kind, revision)
    WHERE kind!='historical' AND deleted=0;
CREATE TABLE station_observed_variable (
    station_id TEXT NOT NULL REFERENCES station(station_id),
    variable TEXT NOT NULL CHECK (variable IN ('rain', 'flow', 'level')),
    revision INTEGER NOT NULL REFERENCES observation_revision(id),
    deleted INTEGER NOT NULL CHECK (deleted IN (0, 1)),
    PRIMARY KEY (station_id, variable, revision)
);
CREATE TABLE precipitation_flag (
    series_id TEXT NOT NULL REFERENCES observation_series(series_id),
    observed_at TEXT NOT NULL,
    reason TEXT NOT NULL CHECK (reason IN ('threshold', 'sequence')),
    revision INTEGER NOT NULL REFERENCES observation_revision(id),
    deleted INTEGER NOT NULL CHECK (deleted IN (0, 1)),
    PRIMARY KEY (series_id, observed_at, reason, revision)
);
-- Request variables are explicit columns rather than opaque variable-set IDs.
CREATE TABLE acquisition_coverage (
    station_id TEXT NOT NULL REFERENCES station(station_id),
    rain INTEGER NOT NULL CHECK (rain IN (0, 1)),
    flow INTEGER NOT NULL CHECK (flow IN (0, 1)),
    level INTEGER NOT NULL CHECK (level IN (0, 1)),
    day TEXT NOT NULL,
    revision INTEGER NOT NULL REFERENCES observation_revision(id),
    PRIMARY KEY (station_id, rain, flow, level, day, revision),
    CHECK (rain+flow+level > 0)
);
CREATE TABLE partial_coverage (
    station_id TEXT NOT NULL REFERENCES station(station_id),
    rain INTEGER NOT NULL CHECK (rain IN (0, 1)),
    flow INTEGER NOT NULL CHECK (flow IN (0, 1)),
    level INTEGER NOT NULL CHECK (level IN (0, 1)),
    day TEXT NOT NULL,
    through_utc INTEGER NOT NULL,
    revision INTEGER NOT NULL REFERENCES observation_revision(id),
    PRIMARY KEY (station_id, rain, flow, level, revision),
    CHECK (rain+flow+level > 0)
);
CREATE TABLE acquisition_source (
    source_id INTEGER PRIMARY KEY,
    revision INTEGER NOT NULL REFERENCES observation_revision(id),
    provider TEXT NOT NULL,
    station_id TEXT NOT NULL REFERENCES station(station_id),
    rain INTEGER NOT NULL CHECK (rain IN (0, 1)),
    flow INTEGER NOT NULL CHECK (flow IN (0, 1)),
    level INTEGER NOT NULL CHECK (level IN (0, 1)),
    request_start TEXT,
    request_end TEXT,
    reference_time TEXT NOT NULL,
    source_kind TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    byte_length INTEGER NOT NULL CHECK (byte_length >= 0),
    CHECK (rain+flow+level > 0),
    CHECK ((request_start IS NULL AND request_end IS NULL) OR
           (request_start IS NOT NULL AND request_end IS NOT NULL AND request_start<=request_end))
);
CREATE TABLE forecast_asset (
    asset_id TEXT PRIMARY KEY,
    source_id TEXT NOT NULL,
    registered_at TEXT NOT NULL,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    product TEXT NOT NULL,
    cycle_utc TEXT NOT NULL,
    file_name TEXT NOT NULL UNIQUE,
    native_sha256 TEXT NOT NULL CHECK(length(native_sha256)=64),
    native_byte_length INTEGER NOT NULL CHECK(native_byte_length>0),
    source_format TEXT NOT NULL CHECK(source_format IN ('grib2','netcdf')),
    operation_timezone TEXT NOT NULL,
    valid_from TEXT NOT NULL,
    valid_to TEXT NOT NULL,
    crop_west REAL NOT NULL,
    crop_south REAL NOT NULL,
    crop_east REAL NOT NULL,
    crop_north REAL NOT NULL,
    grid_resolution REAL NOT NULL CHECK(grid_resolution>0),
    CHECK(valid_from<valid_to),
    CHECK(crop_west<crop_east AND crop_south<crop_north)
);
CREATE INDEX forecast_product_cycle ON forecast_asset(provider,model,product,cycle_utc,registered_at);
CREATE TABLE forecast_source_file (
    asset_id TEXT NOT NULL REFERENCES forecast_asset(asset_id),
    position INTEGER NOT NULL CHECK(position>=0),
    provider TEXT NOT NULL,
    source_id TEXT NOT NULL,
    sha256 TEXT NOT NULL CHECK(length(sha256)=64),
    byte_length INTEGER NOT NULL CHECK(byte_length>0),
    request_start TEXT,
    request_end TEXT,
    lead_hours INTEGER CHECK(lead_hours>=0),
    source_kind TEXT NOT NULL CHECK(source_kind IN ('data','metadata')),
    request_west REAL,
    request_south REAL,
    request_east REAL,
    request_north REAL,
    PRIMARY KEY(asset_id,position),
    CHECK((request_west IS NULL AND request_south IS NULL AND request_east IS NULL AND request_north IS NULL) OR
          (request_west IS NOT NULL AND request_south IS NOT NULL AND request_east IS NOT NULL AND request_north IS NOT NULL AND request_west<request_east AND request_south<request_north)),
    CHECK((request_start IS NULL AND request_end IS NULL) OR (request_start IS NOT NULL AND request_end IS NOT NULL AND request_start<=request_end))
);
CREATE TABLE forecast_source_interval (
    asset_id TEXT NOT NULL,
    source_position INTEGER NOT NULL,
    position INTEGER NOT NULL CHECK(position>=0),
    start_utc TEXT NOT NULL,
    end_utc TEXT NOT NULL,
    PRIMARY KEY(asset_id,source_position,position),
    FOREIGN KEY(asset_id,source_position) REFERENCES forecast_source_file(asset_id,position),
    CHECK(start_utc<=end_utc)
);
CREATE TABLE forecast_coordinate (
    asset_id TEXT NOT NULL REFERENCES forecast_asset(asset_id),
    axis TEXT NOT NULL CHECK(axis IN ('latitude','longitude')),
    position INTEGER NOT NULL CHECK(position>=0),
    value REAL NOT NULL,
    PRIMARY KEY(asset_id,axis,position)
);

CREATE TABLE registered_object (
    object_id TEXT PRIMARY KEY,
    collection TEXT NOT NULL CHECK(collection IN ('observed','model')),
    file_name TEXT NOT NULL,
    kind TEXT NOT NULL,
    provider TEXT,
    variable TEXT,
    units TEXT,
    operation_timezone TEXT,
    first_at TEXT,
    last_at TEXT,
    sha256 TEXT NOT NULL CHECK(length(sha256)=64),
    byte_length INTEGER NOT NULL CHECK(byte_length>0),
    registered_at TEXT NOT NULL,
    UNIQUE(collection,file_name),
    CHECK((first_at IS NULL AND last_at IS NULL) OR first_at<=last_at)
);
CREATE INDEX registered_object_kind ON registered_object(collection,kind,provider,variable,first_at,last_at);
CREATE TABLE registered_object_source (
    object_id TEXT NOT NULL REFERENCES registered_object(object_id),
    position INTEGER NOT NULL CHECK(position>=0),
    provider TEXT NOT NULL,
    source_id TEXT NOT NULL,
    sha256 TEXT NOT NULL CHECK(length(sha256)=64),
    byte_length INTEGER NOT NULL CHECK(byte_length>0),
    request_start TEXT,
    request_end TEXT,
    PRIMARY KEY(object_id,position)
);
-- Populated only in independent portable metadata catalogs. The run record
-- selects and checksums each payload; these rows preserve its dataset identity.
CREATE TABLE dataset_member (
    path TEXT PRIMARY KEY,
    object_id TEXT NOT NULL REFERENCES registered_object(object_id)
);
