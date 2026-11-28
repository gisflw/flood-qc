//! Authenticate the membership of every immutable sample delta, including empty
//! revisions. Row digests separately authenticate the values on access.
use super::{Db, ObservationError, error, io_error};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::SystemTime,
};

fn begin(revision: i64) -> Sha256 {
    let mut hash = Sha256::new();
    hash.update(b"observations/revision");
    hash.update(revision.to_be_bytes());
    hash
}
fn field(hash: &mut Sha256, value: &str) {
    hash.update((value.len() as u64).to_be_bytes());
    hash.update(value.as_bytes());
}
fn text(row: &turso::Row, index: usize) -> Result<String, ObservationError> {
    match row.get_value(index).map_err(io_error)? {
        turso::Value::Text(v) => Ok(v),
        _ => Err(error("invalid revision digest field")),
    }
}
fn integer(row: &turso::Row, index: usize) -> Result<i64, ObservationError> {
    match row.get_value(index).map_err(io_error)? {
        turso::Value::Integer(v) => Ok(v),
        _ => Err(error("invalid revision count")),
    }
}
pub(super) async fn finish(
    conn: &turso::Connection,
    revision: i64,
) -> Result<(), ObservationError> {
    let mut hash = begin(revision);
    let mut count = 0i64;
    let mut rows=conn.query("SELECT series_id,observed_at,row_sha256 FROM observation_sample WHERE revision=?1 ORDER BY series_id,observed_at",[revision]).await.map_err(io_error)?;
    while let Some(row) = rows.next().await.map_err(io_error)? {
        for index in 0..3 {
            field(&mut hash, &text(&row, index)?);
        }
        count = count
            .checked_add(1)
            .ok_or_else(|| error("sample count overflow"))?;
    }
    drop(rows);
    conn.execute(
        "UPDATE observation_revision SET sample_count=?1,samples_sha256=?2 WHERE id=?3",
        (count, format!("{:x}", hash.finalize()), revision),
    )
    .await
    .map_err(io_error)?;
    Ok(())
}

#[derive(Clone, PartialEq, Eq)]
struct Stamp {
    data: (u64, SystemTime),
    wal: Option<(u64, SystemTime)>,
}
fn member(path: &Path) -> Result<Option<(u64, SystemTime)>, ObservationError> {
    match fs::metadata(path) {
        Ok(m) => Ok(Some((m.len(), m.modified().map_err(io_error)?))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_error(e)),
    }
}
fn stamp(path: &Path) -> Result<Stamp, ObservationError> {
    let mut wal = path.as_os_str().to_os_string();
    wal.push("-wal");
    Ok(Stamp {
        data: member(path)?.ok_or_else(|| error("missing registry file"))?,
        wal: member(Path::new(&wal))?,
    })
}
static VERIFIED: Mutex<BTreeMap<PathBuf, (Stamp, i64)>> = Mutex::new(BTreeMap::new());

/// Caller holds the registry guard. Cache only an unchanged database/WAL pair;
/// a later acquisition or an external SQL write invalidates the cached check.
pub(super) fn validate(path: &Path, revision: i64) -> Result<(), ObservationError> {
    let before = stamp(path)?;
    if VERIFIED
        .lock()
        .map_err(io_error)?
        .get(path)
        .is_some_and(|(s, upper)| *s == before && *upper >= revision)
    {
        return Ok(());
    }
    let db = Db::open(path, false)?;
    pollster::block_on(async {
        let mut identity = db
            .conn
            .query(
                "SELECT base_revision,head_revision FROM registry_identity",
                (),
            )
            .await
            .map_err(io_error)?;
        let row = identity
            .next()
            .await
            .map_err(io_error)?
            .ok_or_else(|| error("missing registry revision bounds"))?;
        let base = integer(&row, 0)?;
        let head = integer(&row, 1)?;
        if base <= 0
            || revision < base
            || revision > head
            || identity.next().await.map_err(io_error)?.is_some()
        {
            return Err(error("invalid registry revision bounds"));
        }
        drop(identity);
        let mut history = db
            .conn
            .query("SELECT id FROM observation_revision ORDER BY id", ())
            .await
            .map_err(io_error)?;
        let mut next = base;
        while let Some(row) = history.next().await.map_err(io_error)? {
            if integer(&row, 0)? != next || next > head {
                return Err(error("registry revision history is incomplete"));
            }
            next = next
                .checked_add(1)
                .ok_or_else(|| error("revision overflow"))?;
        }
        if next
            != head
                .checked_add(1)
                .ok_or_else(|| error("revision overflow"))?
        {
            return Err(error("registry revision history is incomplete"));
        }
        drop(history);
        let mut expected = BTreeMap::new();
        let mut rows=db.conn.query("SELECT id,sample_count,samples_sha256 FROM observation_revision WHERE id<=?1 ORDER BY id",[revision]).await.map_err(io_error)?;
        while let Some(row) = rows.next().await.map_err(io_error)? {
            let id = integer(&row, 0)?;
            expected.insert(id, (integer(&row, 1)?, text(&row, 2)?, 0i64, begin(id)));
        }
        drop(rows);
        let mut rows=db.conn.query("SELECT revision,series_id,observed_at,row_sha256 FROM observation_sample WHERE revision<=?1 ORDER BY revision,series_id,observed_at",[revision]).await.map_err(io_error)?;
        while let Some(row) = rows.next().await.map_err(io_error)? {
            let state = expected
                .get_mut(&integer(&row, 0)?)
                .ok_or_else(|| error("sample has no revision"))?;
            for index in 1..4 {
                field(&mut state.3, &text(&row, index)?);
            }
            state.2 = state
                .2
                .checked_add(1)
                .ok_or_else(|| error("sample count overflow"))?;
        }
        for (id, (count, digest, actual, hash)) in expected {
            if count != actual || digest != format!("{:x}", hash.finalize()) {
                return Err(error(format!(
                    "sample revision {id} membership checksum mismatch"
                )));
            }
        }
        Ok::<_, ObservationError>(())
    })?;
    drop(db);
    let after = stamp(path)?;
    if before != after {
        return Err(error("registry changed while verifying sample revisions"));
    }
    let mut cache = VERIFIED.lock().map_err(io_error)?;
    if cache.len() >= 128 {
        cache.clear();
    }
    cache.insert(path.into(), (after, revision));
    Ok(())
}
