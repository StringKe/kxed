use super::ConfinedBackend;
use kxed_core::http::header::{IF_NONE_MATCH, VARY};
use kxed_core::http::{HeaderMap, HeaderValue};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const MAX_ETAG_CACHE_ENTRIES: usize = 4096;

/// 进程内按 `(path, len, mtime)` 缓存 blake3 内容哈希 ETag，避免每次请求重读磁盘且跨副本 mtime 不同时 ETag 保持一致。
pub(super) struct EtagCache {
    entries: Mutex<HashMap<PathBuf, CachedEtag>>,
}

struct CachedEtag {
    len: u64,
    mtime: Option<SystemTime>,
    etag: HeaderValue,
}

impl EtagCache {
    pub(super) fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }

    pub(super) async fn get_or_compute(&self, path: &Path) -> std::io::Result<HeaderValue> {
        let metadata = tokio::fs::metadata(path).await?;
        let len = metadata.len();
        let mtime = metadata.modified().ok();
        if let Some(cached) = self.entries.lock().get(path)
            && cached.len == len
            && cached.mtime == mtime
        {
            return Ok(cached.etag.clone());
        }
        let owned = path.to_path_buf();
        let etag = tokio::task::spawn_blocking(move || hash_file_etag(&owned))
            .await
            .map_err(std::io::Error::other)??;
        let mut cache = self.entries.lock();
        if cache.len() >= MAX_ETAG_CACHE_ENTRIES {
            cache.clear();
        }
        cache.insert(
            path.to_path_buf(),
            CachedEtag {
                len,
                mtime,
                etag: etag.clone(),
            },
        );
        Ok(etag)
    }
}

fn hash_file_etag(path: &Path) -> std::io::Result<HeaderValue> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let hex = hasher.finalize().to_hex();
    let tag = format!("W/\"{}\"", &hex.as_str()[..32]);
    Ok(HeaderValue::from_str(&tag).expect("hex etag is a valid header value"))
}

pub(super) enum ResolvedPath {
    File(PathBuf),
    EscapedSymlink,
    Missing,
}

pub(super) async fn resolve_file(root: &Path, uri_path: &str) -> ResolvedPath {
    let Some(relative) = decode_relative_path(uri_path) else {
        return ResolvedPath::Missing;
    };
    let candidate = root.join(relative);
    match ConfinedBackend::confine(root, candidate.clone()).await {
        Ok(resolved) => match tokio::fs::metadata(&resolved).await {
            Ok(meta) if meta.is_file() => ResolvedPath::File(resolved),
            _ => ResolvedPath::Missing,
        },
        Err(_) => {
            if tokio::fs::symlink_metadata(&candidate).await.is_ok() {
                ResolvedPath::EscapedSymlink
            } else {
                ResolvedPath::Missing
            }
        }
    }
}

fn decode_relative_path(uri_path: &str) -> Option<PathBuf> {
    let trimmed = uri_path.strip_prefix('/')?;
    if trimmed.is_empty() {
        return None;
    }
    let mut out = PathBuf::new();
    for segment in trimmed.split('/') {
        let decoded = percent_decode(segment)?;
        if decoded.is_empty()
            || decoded == "."
            || decoded == ".."
            || decoded.contains('/')
            || decoded.contains('\\')
            || decoded.contains('\0')
        {
            return None;
        }
        out.push(decoded);
    }
    Some(out)
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = hex_val(bytes[i + 1])?;
            let lo = hex_val(bytes[i + 2])?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub(super) fn matches_if_none_match(headers: &HeaderMap, etag: &HeaderValue) -> bool {
    let Ok(tag) = etag.to_str() else {
        return false;
    };
    let ours = tag.strip_prefix("W/").unwrap_or(tag);
    headers
        .get_all(IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .any(|candidate| {
            candidate == "*" || candidate.strip_prefix("W/").unwrap_or(candidate) == ours
        })
}

pub(super) fn append_vary_accept(headers: &mut HeaderMap) {
    let existing = headers
        .get(VARY)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    match existing {
        Some(value)
            if value
                .split(',')
                .any(|part| part.trim().eq_ignore_ascii_case("accept")) => {}
        Some(value) if !value.trim().is_empty() => {
            if let Ok(merged) = HeaderValue::from_str(&format!("{value}, Accept")) {
                headers.insert(VARY, merged);
            }
        }
        _ => {
            headers.insert(VARY, HeaderValue::from_static("Accept"));
        }
    }
}
