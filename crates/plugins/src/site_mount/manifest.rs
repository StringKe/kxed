use crate::object_store::ObjectPath;
use crate::site_mount::SiteMountState;
use crate::site_mount::path::valid_manifest_key;
use kxed_core::AppErr;
use kxed_core::http::StatusCode;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::Arc;

const MANIFEST_FILE: &str = "release.json";
const NOT_FOUND_FILE: &str = "404.html";

/// `release.json`：`files` 把产物相对路径映射到 64 位小写十六进制 sha256。
pub(crate) struct SiteMountManifest {
    files: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct RawManifest {
    files: BTreeMap<String, String>,
}

impl SiteMountManifest {
    fn parse(bytes: &[u8]) -> Result<Self, AppErr> {
        let raw: RawManifest = serde_json::from_slice(bytes).map_err(|error| {
            invalid_release(format!("site mount release.json is not valid: {error}"))
        })?;
        let mut files = BTreeMap::new();
        for (key, digest) in raw.files {
            if !valid_manifest_key(&key) {
                return Err(invalid_release(format!(
                    "release.json lists an invalid file path {key:?}"
                )));
            }
            if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err(invalid_release(format!(
                    "release.json entry {key:?} is not a sha256 hex digest"
                )));
            }
            files.insert(key, digest.to_ascii_lowercase());
        }
        Ok(Self { files })
    }

    pub(crate) fn checksum(&self, rel: &str) -> Option<&str> {
        self.files.get(rel).map(String::as_str)
    }

    pub(crate) fn contains(&self, rel: &str) -> bool {
        self.files.contains_key(rel)
    }

    pub(crate) fn not_found_page(&self) -> Option<&str> {
        self.contains(NOT_FOUND_FILE).then_some(NOT_FOUND_FILE)
    }
}

pub(crate) async fn load_manifest(
    state: &SiteMountState,
    root: &str,
) -> Result<Arc<SiteMountManifest>, AppErr> {
    if let Some(manifest) = state.manifests.lock().get(root).cloned() {
        return Ok(manifest);
    }
    let key = format!("{root}/{MANIFEST_FILE}");
    let bytes = match state.stores.get(&ObjectPath::from(key)).await {
        Ok(bytes) => bytes,
        Err(error) if error.is_not_found() => {
            return Err(invalid_release(format!(
                "site mount manifest {root}/{MANIFEST_FILE} is missing"
            )));
        }
        Err(error) => return Err(error.into()),
    };
    let manifest = Arc::new(SiteMountManifest::parse(&bytes)?);
    state
        .manifests
        .lock()
        .insert(root.to_owned(), manifest.clone());
    Ok(manifest)
}

pub(crate) fn invalid_release(message: impl Into<String>) -> AppErr {
    AppErr::new(StatusCode::BAD_GATEWAY, message.into()).with_code("invalid_release")
}
