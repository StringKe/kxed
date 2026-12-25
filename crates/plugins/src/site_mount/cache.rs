use crate::object_store::ObjectPath;
use crate::site_mount::SiteMountState;
use crate::site_mount::manifest::invalid_release;
use bytes::Bytes;
use kxed_core::AppErr;
use kxed_core::http::StatusCode;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    const_hex::encode(Sha256::digest(bytes))
}

/// 先读本机缓存并按 `release.json` 的 sha256 复核；未命中、缓存损坏或校验失败时从对象存储拉取。
/// 拉取结果不符时删除缓存、不写入新内容并返回 502 `invalid_checksum`。
pub(crate) async fn load_verified_bytes(
    state: &SiteMountState,
    root: &str,
    rel: &str,
    expected: &str,
) -> Result<Bytes, AppErr> {
    let lock_key = format!("{root}/{rel}");
    let lock = state.fetch_lock(&lock_key);
    let _guard = lock.lock().await;
    let cache_path = cache_file_path(state, root, rel);

    if let Ok(cached) = tokio::fs::read(&cache_path).await {
        if sha256_hex(&cached) == expected {
            return Ok(Bytes::from(cached));
        }
        let _ = tokio::fs::remove_file(&cache_path).await;
    }

    let object_key = format!("{root}/{rel}");
    let bytes = match state.stores.get(&ObjectPath::from(object_key)).await {
        Ok(bytes) => bytes,
        Err(error) if error.is_not_found() => {
            return Err(invalid_release(format!(
                "site artifact {root}/{rel} is listed in release.json but missing from the object store"
            )));
        }
        Err(error) => return Err(error.into()),
    };
    let actual = sha256_hex(&bytes);
    if actual != expected {
        return Err(AppErr::new(
            StatusCode::BAD_GATEWAY,
            format!("site artifact {rel} sha256 does not match release.json"),
        )
        .with_code("invalid_checksum"));
    }
    write_cache(&cache_path, &bytes).await;
    Ok(bytes)
}

fn cache_file_path(state: &SiteMountState, root: &str, rel: &str) -> PathBuf {
    let root_dir = sha256_hex(root.as_bytes());
    let mut path = state.cache_dir.join(root_dir).join("files");
    for segment in rel.split('/') {
        path.push(segment);
    }
    path
}

async fn write_cache(path: &Path, bytes: &[u8]) {
    let Some(parent) = path.parent() else {
        return;
    };
    if let Err(error) = tokio::fs::create_dir_all(parent).await {
        tracing::warn!(%error, path = %parent.display(), "site_mount: could not create cache directory");
        return;
    }
    let sequence = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp = parent.join(format!(".tmp-{}-{sequence}", std::process::id()));
    if let Err(error) = tokio::fs::write(&temp, bytes).await {
        tracing::warn!(%error, path = %temp.display(), "site_mount: could not write cache file");
        let _ = tokio::fs::remove_file(&temp).await;
        return;
    }
    if let Err(error) = tokio::fs::rename(&temp, path).await {
        tracing::warn!(%error, path = %path.display(), "site_mount: could not move cache file into place");
        let _ = tokio::fs::remove_file(&temp).await;
    }
}
