use crate::storage_error::StorageError;
use crate::util::{config_util::CONFIG, db, sync};
use rand::RngCore;
use rusqlite::{Connection, OptionalExtension, Row, params};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};

pub const MAX_CHUNK_BYTES: usize = 8 * 1024 * 1024;
const ABANDONED_UPLOAD_MS: i64 = 24 * 60 * 60 * 1_000;
const CLEANUP_INTERVAL_MS: i64 = 15 * 60 * 1_000;
static LAST_CLEANUP: AtomicI64 = AtomicI64::new(0);

// Filesystem writes and their SQLite offsets form one operation. This also
// prevents cleanup/delete from unlinking a blob while a reader opens it.
static ASSET_IO: std::sync::Mutex<()> = std::sync::Mutex::new(());
pub(crate) fn lock_io() -> Result<std::sync::MutexGuard<'static, ()>, StorageError> {
    ASSET_IO
        .lock()
        .map_err(|_| StorageError::Other("asset I/O lock poisoned".into()))
}

#[derive(Debug, Clone)]
pub struct UserAssetMetadata {
    pub id: i64,
    pub user_id: i64,
    pub asset_id: String,
    pub size: i64,
    pub sha256: Vec<u8>,
    pub mime_type: String,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct UploadStatus {
    pub upload_id: String,
    pub asset_id: String,
    pub size: i64,
    pub sha256: Vec<u8>,
    pub mime_type: String,
    pub offset: i64,
    pub state: String,
    pub revision: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub committed_at: Option<i64>,
}

fn asset_dir() -> Result<PathBuf, StorageError> {
    let path = asset_path();
    fs::create_dir_all(&path)?;
    Ok(path)
}

fn asset_path() -> PathBuf {
    iota_util::file_util::storage_directory().join("assets")
}

fn random_file_name() -> String {
    let mut bytes = [0_u8; 24];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn validate(user_id: i64, asset_id: &str, upload_id: Option<&str>) -> Result<(), StorageError> {
    if user_id <= 0 || asset_id.is_empty() || asset_id.len() > 256 {
        return Err(StorageError::Other("invalid asset owner or id".into()));
    }
    if upload_id.is_some_and(|id| id.is_empty() || id.len() > 128) {
        return Err(StorageError::Other("invalid upload id".into()));
    }
    Ok(())
}

fn upload_from_row(row: &Row<'_>) -> rusqlite::Result<(UploadStatus, String)> {
    Ok((
        UploadStatus {
            upload_id: row.get(0)?,
            asset_id: row.get(2)?,
            size: row.get(4)?,
            sha256: row.get(5)?,
            mime_type: row.get(6)?,
            offset: row.get(7)?,
            state: row.get(8)?,
            revision: row.get(9)?,
            created_at: row.get(10)?,
            updated_at: row.get(11)?,
            committed_at: row.get(12)?,
        },
        row.get(3)?,
    ))
}

fn metadata_from_row(row: &Row<'_>) -> rusqlite::Result<UserAssetMetadata> {
    Ok(UserAssetMetadata {
        id: row.get(0)?,
        user_id: row.get(1)?,
        asset_id: row.get(2)?,
        size: row.get(4)?,
        sha256: row.get(5)?,
        mime_type: row.get(6)?,
        revision: row.get(7)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
    })
}

fn load_upload(
    user_id: i64,
    upload_id: &str,
) -> Result<Option<(UploadStatus, String)>, StorageError> {
    db::with_db(|conn| {
        Ok(conn.query_row(
            "SELECT upload_id, user_id, asset_id, file_name, size, sha256, mime_type, received, state, revision, created_at, updated_at, committed_at FROM user_asset_uploads WHERE user_id = ?1 AND upload_id = ?2",
            params![user_id, upload_id],
            upload_from_row,
        ).optional()?)
    })
}

fn quota_override(connection: &Connection, user_id: i64) -> Result<Option<i64>, StorageError> {
    Ok(connection
        .query_row(
            "SELECT max_bytes FROM user_asset_quotas WHERE user_id = ?1",
            [user_id],
            |row| row.get(0),
        )
        .optional()?)
}

fn reconcile_offset(
    user_id: i64,
    mut status: UploadStatus,
    file_name: &str,
) -> Result<UploadStatus, StorageError> {
    if status.state != "uploading" {
        return Ok(status);
    }
    let actual = i64::try_from(fs::metadata(asset_dir()?.join(file_name))?.len())
        .map_err(|_| StorageError::Other("upload file exceeds supported size".into()))?;
    if actual > status.size {
        return Err(StorageError::Other(
            "upload file exceeds declared size".into(),
        ));
    }
    if actual != status.offset {
        let now = sync::now_millis();
        db::with_db(|conn| {
            conn.execute(
                "UPDATE user_asset_uploads SET received = ?3, updated_at = ?4 WHERE user_id = ?1 AND upload_id = ?2 AND state = 'uploading'",
                params![user_id, status.upload_id, actual, now],
            )?;
            Ok(())
        })?;
        status.offset = actual;
        status.updated_at = now;
    }
    Ok(status)
}

pub fn start(
    user_id: i64,
    upload_id: &str,
    asset_id: &str,
    size: i64,
    sha256: &[u8],
    mime_type: &str,
) -> Result<UploadStatus, StorageError> {
    validate(user_id, asset_id, Some(upload_id))?;
    let _io = lock_io()?;
    if size < 0 || sha256.len() != 32 || mime_type.is_empty() || mime_type.len() > 255 {
        return Err(StorageError::Other("invalid asset metadata".into()));
    }
    let config = CONFIG.load();
    let limits = &config.storage_limits;
    cleanup_if_due()?;
    if let Some((status, file_name)) = load_upload(user_id, upload_id)? {
        if status.asset_id != asset_id
            || status.size != size
            || status.sha256 != sha256
            || status.mime_type != mime_type
        {
            return Err(StorageError::Other(
                "upload id already has different metadata".into(),
            ));
        }
        return reconcile_offset(user_id, status, &file_name);
    }

    let file_name = random_file_name();
    let directory = asset_dir()?;
    let outstanding: i64 = db::with_db(|conn| {
        Ok(conn.query_row(
            "SELECT COALESCE(SUM(size-received),0) FROM user_asset_uploads WHERE state='uploading'",
            [],
            |row| row.get(0),
        )?)
    })?;
    let required_free = limits
        .min_free_asset_storage_bytes
        .checked_add(
            u64::try_from(size).map_err(|_| StorageError::Other("invalid asset size".into()))?,
        )
        .and_then(|value| value.checked_add(outstanding as u64))
        .ok_or_else(|| StorageError::Other("filesystem reservation overflow".into()))?;
    if fs2::available_space(&directory)? < required_free {
        return Err(StorageError::AssetResourceLimit(
            "min_free_asset_storage_bytes",
        ));
    }
    let path = directory.join(&file_name);
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?
        .sync_all()?;
    let now = sync::now_millis();
    let inserted = db::with_immediate_transaction(|tx| {
        let committed: i64 = tx.query_row(
            "SELECT COALESCE(SUM(size), 0) FROM user_assets WHERE user_id = ?1 AND deleted = 0",
            [user_id],
            |row| row.get(0),
        )?;
        let (reserved, active): (i64, i64) = tx.query_row(
            "SELECT COALESCE(SUM(size), 0), COUNT(*) FROM user_asset_uploads WHERE user_id = ?1 AND state = 'uploading'",
            [user_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if usize::try_from(active)
            .ok()
            .is_none_or(|count| count >= limits.max_active_asset_uploads_per_user)
        {
            return Err(StorageError::AssetResourceLimit(
                "max_active_asset_uploads_per_user",
            ));
        }
        let proposed = committed
            .checked_add(reserved)
            .and_then(|value| value.checked_add(size))
            .ok_or_else(|| StorageError::Other("asset quota accounting overflow".into()))?;
        if proposed > quota_override(tx, user_id)?.unwrap_or(limits.max_user_asset_bytes) {
            return Err(StorageError::AssetResourceLimit("max_user_asset_bytes"));
        }
        tx.execute(
            "INSERT INTO user_asset_uploads (upload_id, user_id, asset_id, file_name, size, sha256, mime_type, received, state, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, 'uploading', ?8, ?8)",
            params![upload_id, user_id, asset_id, file_name, size, sha256, mime_type, now],
        )?;
        Ok(())
    });
    if let Err(error) = inserted {
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(UploadStatus {
        upload_id: upload_id.into(),
        asset_id: asset_id.into(),
        size,
        sha256: sha256.into(),
        mime_type: mime_type.into(),
        offset: 0,
        state: "uploading".into(),
        revision: None,
        created_at: now,
        updated_at: now,
        committed_at: None,
    })
}

pub fn status(user_id: i64, upload_id: &str) -> Result<Option<UploadStatus>, StorageError> {
    let _io = lock_io()?;
    let Some((status, file_name)) = load_upload(user_id, upload_id)? else {
        return Ok(None);
    };
    reconcile_offset(user_id, status, &file_name).map(Some)
}

pub fn append(
    user_id: i64,
    upload_id: &str,
    offset: i64,
    chunk: &[u8],
) -> Result<UploadStatus, StorageError> {
    if chunk.is_empty() || chunk.len() > MAX_CHUNK_BYTES {
        return Err(StorageError::Other("invalid asset chunk size".into()));
    }
    let _io = lock_io()?;
    let Some((status, file_name)) = load_upload(user_id, upload_id)? else {
        return Err(StorageError::Other("upload not found".into()));
    };
    let status = reconcile_offset(user_id, status, &file_name)?;
    let chunk_len = i64::try_from(chunk.len())
        .map_err(|_| StorageError::Other("asset chunk length overflow".into()))?;
    let end = offset
        .checked_add(chunk_len)
        .ok_or_else(|| StorageError::Other("asset chunk offset overflow".into()))?;
    if status.state != "uploading" || offset != status.offset || end > status.size {
        return Err(StorageError::Other(
            "asset chunk offset does not match acknowledged offset".into(),
        ));
    }
    let path = asset_dir()?.join(file_name);
    let mut file = OpenOptions::new().append(true).open(path)?;
    file.write_all(chunk)?;
    file.sync_data()?;
    let received = end;
    let now = sync::now_millis();
    db::with_db(|conn| {
        conn.execute(
            "UPDATE user_asset_uploads SET received = ?3, updated_at = ?4 WHERE user_id = ?1 AND upload_id = ?2 AND state = 'uploading'",
            params![user_id, upload_id, received, now],
        )?;
        Ok(())
    })?;
    Ok(UploadStatus {
        offset: received,
        updated_at: now,
        ..status
    })
}

pub fn commit(user_id: i64, upload_id: &str) -> Result<(UserAssetMetadata, bool), StorageError> {
    let _io = lock_io()?;
    let Some((status, file_name)) = load_upload(user_id, upload_id)? else {
        return Err(StorageError::Other("upload not found".into()));
    };
    if status.state == "committed" {
        return Ok((
            UserAssetMetadata {
                id: 0,
                user_id,
                asset_id: status.asset_id,
                size: status.size,
                sha256: status.sha256,
                mime_type: status.mime_type,
                revision: status.revision.ok_or_else(|| {
                    StorageError::Other("committed upload has no revision".into())
                })?,
                created_at: status.created_at,
                updated_at: status.committed_at.unwrap_or(status.updated_at),
            },
            false,
        ));
    }
    let status = reconcile_offset(user_id, status, &file_name)?;
    if status.offset != status.size {
        return Err(StorageError::Other("upload is incomplete".into()));
    }
    let path = asset_dir()?.join(&file_name);
    let mut file = File::open(&path)?;
    let mut hash = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
    }
    if hash.finalize().as_slice() != status.sha256 {
        return Err(StorageError::Other("asset SHA-256 mismatch".into()));
    }

    let now = sync::now_millis();
    let (metadata, replaced_file) = db::with_immediate_transaction(|tx| {
        let current: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM user_asset_uploads WHERE user_id=?1 AND upload_id=?2 AND state='uploading' AND file_name=?3 AND received=?4)",params![user_id,upload_id,file_name,status.size],|row|row.get(0))?;
        if !current {
            return Err(StorageError::Other(
                "upload was cancelled before commit".into(),
            ));
        }
        let existing = tx.query_row(
            "SELECT id, file_name, created_at FROM user_assets WHERE user_id = ?1 AND asset_id = ?2",
            params![user_id, status.asset_id],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, i64>(2)?)),
        ).optional()?;
        let id = if let Some(existing) = &existing {
            existing.0
        } else {
            tx.execute(
                "INSERT INTO user_assets (user_id, asset_id, file_name, size, sha256, mime_type, revision, created_at, updated_at, published_upload_id, deleted) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, ?7, ?8, 0)",
                params![user_id, status.asset_id, file_name, status.size, status.sha256, status.mime_type, now, upload_id],
            )?;
            tx.last_insert_rowid()
        };
        let revision = sync::record_event(
            tx,
            user_id,
            sync::EntityType::UserAsset,
            id,
            sync::Operation::Upsert,
        )?;
        let created_at = existing.as_ref().map(|value| value.2).unwrap_or(now);
        tx.execute(
            "UPDATE user_assets SET file_name = ?2, size = ?3, sha256 = ?4, mime_type = ?5, revision = ?6, updated_at = ?7, published_upload_id = ?8, deleted = 0 WHERE id = ?1",
            params![id, file_name, status.size, status.sha256, status.mime_type, revision, now, upload_id],
        )?;
        tx.execute(
            "UPDATE user_asset_uploads SET state = 'committed', revision = ?3, updated_at = ?4, committed_at = ?4 WHERE user_id = ?1 AND upload_id = ?2",
            params![user_id, upload_id, revision, now],
        )?;
        Ok((
            UserAssetMetadata {
                id,
                user_id,
                asset_id: status.asset_id.clone(),
                size: status.size,
                sha256: status.sha256.clone(),
                mime_type: status.mime_type.clone(),
                revision,
                created_at,
                updated_at: now,
            },
            existing
                .map(|value| value.1)
                .filter(|old| old != &file_name),
        ))
    })?;
    if let Some(old) = replaced_file {
        let _ = fs::remove_file(asset_dir()?.join(old));
    }
    Ok((metadata, true))
}

pub fn abort(user_id: i64, upload_id: &str) -> Result<bool, StorageError> {
    let _io = lock_io()?;
    let upload = load_upload(user_id, upload_id)?;
    let Some((status, file_name)) = upload else {
        return Ok(false);
    };
    if status.state == "committed" {
        return Ok(false);
    }
    db::with_db(|conn| {
        conn.execute("DELETE FROM user_asset_uploads WHERE user_id = ?1 AND upload_id = ?2 AND state = 'uploading'", params![user_id, upload_id])?;
        Ok(())
    })?;
    match fs::remove_file(asset_dir()?.join(file_name)) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(error.into()),
    }
}

pub const ASSET_PAGE_SIZE: i64 = 128;

pub struct AccountAssetUsage {
    pub used_bytes: u64,
    pub quota_override: Option<i64>,
}

pub fn account_usage(
    connection: &Connection,
) -> Result<HashMap<i64, AccountAssetUsage>, StorageError> {
    let mut statement = connection.prepare(
        "SELECT r.user_id, COALESCE(SUM(a.size), 0), q.max_bytes
         FROM user_residency r
         LEFT JOIN user_assets a ON a.user_id = r.user_id AND a.deleted = 0
         LEFT JOIN user_asset_quotas q ON q.user_id = r.user_id
         GROUP BY r.user_id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get(0)?,
            AccountAssetUsage {
                used_bytes: row.get::<_, i64>(1)?.max(0) as u64,
                quota_override: row.get(2)?,
            },
        ))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn set_account_quota(user_id: i64, max_bytes: Option<i64>) -> Result<bool, StorageError> {
    if max_bytes.is_some_and(|bytes| bytes <= 0) {
        return Err(StorageError::Other("asset quota must be positive".into()));
    }
    let _io = lock_io()?;
    db::with_immediate_transaction(|tx| {
        let managed: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM user_residency WHERE user_id = ?1 AND lifecycle_state = 'managed')",
            [user_id],
            |row| row.get(0),
        )?;
        if !managed {
            return Ok(false);
        }

        if let Some(max_bytes) = max_bytes {
            tx.execute(
                "INSERT INTO user_asset_quotas (user_id, max_bytes) VALUES (?1, ?2)
                 ON CONFLICT (user_id) DO UPDATE SET max_bytes = excluded.max_bytes",
                params![user_id, max_bytes],
            )?;
        } else {
            tx.execute(
                "DELETE FROM user_asset_quotas WHERE user_id = ?1",
                [user_id],
            )?;
        }
        Ok(true)
    })
}

#[derive(Debug)]
pub struct AssetStorageDiagnostics {
    pub filesystem_available_bytes: u64,
    pub filesystem_reserve_bytes: u64,
    pub asset_bytes: u64,
}

pub fn storage_diagnostics() -> Result<AssetStorageDiagnostics, StorageError> {
    let path = asset_path();
    let (filesystem_available_bytes, asset_bytes) = match fs::read_dir(&path) {
        Ok(entries) => {
            let mut bytes = 0u64;
            for entry in entries {
                match entry?.metadata() {
                    Ok(metadata) if metadata.is_file() => {
                        bytes = bytes.saturating_add(metadata.len());
                    }
                    Ok(_) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error.into()),
                }
            }
            (fs2::available_space(path)?, bytes)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (
            fs2::available_space(iota_util::file_util::storage_directory())?,
            0,
        ),
        Err(error) => return Err(error.into()),
    };

    Ok(AssetStorageDiagnostics {
        filesystem_available_bytes,
        filesystem_reserve_bytes: CONFIG.load().storage_limits.min_free_asset_storage_bytes,
        asset_bytes,
    })
}

pub fn upload_capacity(user_id: i64) -> Result<(u64, u64), StorageError> {
    let _io = lock_io()?;
    cleanup_if_due()?;
    let limits = &CONFIG.load().storage_limits;
    let (used, reserved, outstanding, quota_limit) = db::with_db(|conn| {
        let (used, reserved, outstanding): (i64, i64, i64) = conn.query_row(
            "SELECT (SELECT COALESCE(SUM(size),0) FROM user_assets WHERE user_id=?1 AND deleted=0), COALESCE(SUM(size),0), (SELECT COALESCE(SUM(size-received),0) FROM user_asset_uploads WHERE state='uploading') FROM user_asset_uploads WHERE user_id=?1 AND state='uploading'",
            [user_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        let quota_limit = quota_override(conn, user_id)?.unwrap_or(limits.max_user_asset_bytes);
        Ok((used, reserved, outstanding, quota_limit))
    })?;
    let quota = quota_limit
        .saturating_sub(used)
        .saturating_sub(reserved)
        .max(0) as u64;
    let disk = fs2::available_space(asset_dir()?)?
        .saturating_sub(limits.min_free_asset_storage_bytes)
        .saturating_sub(outstanding.max(0) as u64);
    Ok((quota, disk))
}

pub fn list_page(
    user_id: i64,
    after_id: Option<i64>,
) -> Result<(Vec<UserAssetMetadata>, Option<i64>), StorageError> {
    let _io = lock_io()?;
    if user_id <= 0 || after_id.is_some_and(|id| id <= 0) {
        return Err(StorageError::Other("invalid asset list cursor".into()));
    }
    cleanup_if_due()?;
    db::with_db(|conn| {
        let mut statement = conn.prepare(&format!("SELECT id, user_id, asset_id, file_name, size, sha256, mime_type, revision, created_at, updated_at FROM user_assets WHERE user_id = ?1 AND deleted = 0 AND id < ?2 AND {} ORDER BY id DESC LIMIT ?3",crate::util::files::ASSET_ACCESS))?;
        let mut items = statement
            .query_map(
                params![user_id, after_id.unwrap_or(i64::MAX), ASSET_PAGE_SIZE + 1],
                metadata_from_row,
            )?
            .collect::<Result<Vec<_>, _>>()?;
        let next = if items.len() > ASSET_PAGE_SIZE as usize {
            items.pop();
            items.last().map(|asset| asset.id)
        } else {
            None
        };
        Ok((items, next))
    })
}

pub fn list(user_id: i64) -> Result<Vec<UserAssetMetadata>, StorageError> {
    let _io = lock_io()?;
    cleanup_if_due()?;
    db::with_db(|conn| {
        let mut statement = conn.prepare(&format!("SELECT id, user_id, asset_id, file_name, size, sha256, mime_type, revision, created_at, updated_at FROM user_assets WHERE user_id = ?1 AND deleted = 0 AND {} ORDER BY updated_at DESC",crate::util::files::ASSET_ACCESS))?;
        statement
            .query_map([user_id], metadata_from_row)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::from)
    })
}

pub fn read_chunk(
    user_id: i64,
    asset_id: &str,
    offset: i64,
    amount: usize,
) -> Result<Option<(UserAssetMetadata, Vec<u8>)>, StorageError> {
    let _io = lock_io()?;
    validate(user_id, asset_id, None)?;
    if offset < 0 || amount == 0 || amount > MAX_CHUNK_BYTES {
        return Err(StorageError::Other("invalid asset chunk range".into()));
    }
    let value = db::with_db(|conn| {
        Ok(conn.query_row(
            &format!("SELECT id, user_id, asset_id, file_name, size, sha256, mime_type, revision, created_at, updated_at FROM user_assets WHERE user_id = ?1 AND asset_id = ?2 AND deleted = 0 AND {}",crate::util::files::ASSET_ACCESS),
            params![user_id, asset_id],
            |row| Ok((metadata_from_row(row)?, row.get::<_, String>(3)?)),
        ).optional()?)
    })?;
    let Some((metadata, file_name)) = value else {
        return Ok(None);
    };
    if offset > metadata.size {
        return Err(StorageError::Other("asset offset exceeds size".into()));
    }
    let mut file = File::open(asset_dir()?.join(file_name))?;
    file.seek(SeekFrom::Start(offset as u64))?;
    let mut bytes = vec![0; amount.min((metadata.size - offset) as usize)];
    file.read_exact(&mut bytes)?;
    Ok(Some((metadata, bytes)))
}

pub fn delete(user_id: i64, asset_id: &str) -> Result<Option<UserAssetMetadata>, StorageError> {
    let _io = lock_io()?;
    validate(user_id, asset_id, None)?;
    let deleted = db::with_immediate_transaction(|tx| {
        let value = tx.query_row(
            "SELECT id, user_id, asset_id, file_name, size, sha256, mime_type, revision, created_at, updated_at FROM user_assets WHERE user_id = ?1 AND asset_id = ?2 AND deleted = 0",
            params![user_id, asset_id],
            |row| Ok((metadata_from_row(row)?, row.get::<_, String>(3)?)),
        ).optional()?;
        let Some((mut metadata, file_name)) = value else {
            return Ok(None);
        };
        metadata.revision = sync::record_event(
            tx,
            user_id,
            sync::EntityType::UserAsset,
            metadata.id,
            sync::Operation::Delete,
        )?;
        metadata.updated_at = sync::now_millis();
        tx.execute(
            "UPDATE user_assets SET deleted = 1, revision = ?2, updated_at = ?3 WHERE id = ?1",
            params![metadata.id, metadata.revision, metadata.updated_at],
        )?;
        Ok(Some((metadata, file_name)))
    })?;
    let Some((metadata, file_name)) = deleted else {
        return Ok(None);
    };
    let _ = fs::remove_file(asset_dir()?.join(file_name));
    Ok(Some(metadata))
}

pub fn purge_user(user_id: i64) -> Result<(), StorageError> {
    let _io = lock_io()?;
    let files = db::with_immediate_transaction(|tx| {
        crate::util::files::purge_in_tx(tx, user_id)?;
        let mut files = HashSet::new();
        for query in [
            "SELECT file_name FROM user_assets WHERE user_id = ?1",
            "SELECT file_name FROM user_asset_uploads WHERE user_id = ?1",
        ] {
            let mut statement = tx.prepare(query)?;
            for file in statement.query_map([user_id], |row| row.get::<_, String>(0))? {
                files.insert(file?);
            }
        }
        tx.execute("DELETE FROM user_assets WHERE user_id = ?1", [user_id])?;
        tx.execute(
            "DELETE FROM user_asset_uploads WHERE user_id = ?1",
            [user_id],
        )?;
        Ok(files)
    })?;
    let directory = asset_dir()?;
    for file in files {
        match fs::remove_file(directory.join(file)) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

pub(crate) fn cleanup_abandoned() -> Result<(), StorageError> {
    let _io = lock_io()?;
    cleanup_if_due()
}

fn cleanup_if_due() -> Result<(), StorageError> {
    let now = sync::now_millis();
    let previous = LAST_CLEANUP.load(Ordering::Relaxed);
    if now - previous < CLEANUP_INTERVAL_MS
        || LAST_CLEANUP
            .compare_exchange(previous, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_err()
    {
        return Ok(());
    }
    let cutoff = now - ABANDONED_UPLOAD_MS;
    let abandoned = db::with_db(|conn| {
        let mut statement = conn.prepare("SELECT file_name FROM user_asset_uploads WHERE state = 'uploading' AND updated_at < ?1")?;
        let files = statement
            .query_map([cutoff], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        conn.execute(
            "DELETE FROM user_asset_uploads WHERE state = 'uploading' AND updated_at < ?1",
            [cutoff],
        )?;
        Ok(files)
    })?;
    let dir = asset_dir()?;
    for file in abandoned {
        let _ = fs::remove_file(dir.join(file));
    }
    let referenced = db::with_db(|conn| {
        let mut files = HashSet::new();
        for query in [
            "SELECT file_name FROM user_assets WHERE deleted = 0",
            "SELECT a.file_name FROM user_assets a JOIN file_managed_assets m ON m.storage_user_id=a.user_id AND m.asset_id=a.asset_id",
            "SELECT file_name FROM user_asset_uploads WHERE state = 'uploading'",
        ] {
            let mut statement = conn.prepare(query)?;
            for file in statement.query_map([], |row| row.get::<_, String>(0))? {
                files.insert(file?);
            }
        }
        Ok(files)
    })?;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_file()
            && !referenced.contains(&entry.file_name().to_string_lossy().into_owned())
        {
            let _ = fs::remove_file(entry.path());
        }
    }
    Ok(())
}
