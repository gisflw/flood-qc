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
CREATE TABLE observation_sample (
    series_id TEXT NOT NULL REFERENCES observation_series(series_id),
    observed_at TEXT NOT NULL,
    revision INTEGER NOT NULL REFERENCES observation_revision(id),
    value NUMERIC CHECK (value IS NULL OR typeof(value) IN ('integer', 'real')),
    PRIMARY KEY (series_id, observed_at, revision)
);
CREATE INDEX observation_sample_time ON observation_sample(observed_at, series_id, revision);
CREATE TABLE observation_replacement (
    replacement_id TEXT NOT NULL,
    revision INTEGER NOT NULL REFERENCES observation_revision(id),
    deleted INTEGER NOT NULL CHECK (deleted IN (0, 1)),
    position INTEGER NOT NULL CHECK (position >= 0),
    station_id TEXT NOT NULL REFERENCES station(station_id),
    variable TEXT NOT NULL CHECK (variable IN ('rain', 'flow')),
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
    source_path TEXT NOT NULL,
    sha256 TEXT NOT NULL,
    byte_length INTEGER NOT NULL CHECK (byte_length >= 0),
    CHECK (rain+flow+level > 0),
    CHECK ((request_start IS NULL AND request_end IS NULL) OR
           (request_start IS NOT NULL AND request_end IS NOT NULL AND request_start<=request_end))
);
