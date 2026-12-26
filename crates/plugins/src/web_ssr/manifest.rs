use crate::web_ssr::error::WebSsrError;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

const DEFAULT_SSR_ENTRY: &str = "server/ssr.js";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildIdManifest {
    build_id: String,
    ssr_sha256: String,
    #[serde(default)]
    entry: Option<String>,
    #[serde(default)]
    files: BTreeMap<String, String>,
}

/// 启动期校验 `web/` 与 `server/` 产物完整性与 SHA-256 一致性。
#[derive(Clone, Debug)]
pub struct VerifiedBuild {
    pub build_id: String,
    pub index_html: String,
    pub ssr_source: String,
    pub ssr_sha256: String,
    pub ssr_entry: PathBuf,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    const_hex::encode(Sha256::digest(bytes))
}

/// 根据 `dir/server/build-id` 清单解析 SSR 入口相对路径，约束其位于 `server/` 目录下。
pub(crate) fn resolve_ssr_entry_path(dir: &Path) -> Result<PathBuf, WebSsrError> {
    let raw = std::fs::read_to_string(dir.join("server").join("build-id"))?;
    let trimmed = raw.trim();
    if trimmed.starts_with('{') {
        let manifest: BuildIdManifest = serde_json::from_str(trimmed).map_err(|err| {
            WebSsrError::BuildMismatch(format!("invalid server/build-id JSON: {err}"))
        })?;
        return select_manifest_entry(&manifest);
    }
    Ok(PathBuf::from(DEFAULT_SSR_ENTRY))
}

fn select_manifest_entry(manifest: &BuildIdManifest) -> Result<PathBuf, WebSsrError> {
    if let Some(entry) = manifest.entry.as_deref() {
        return validate_server_entry_path(entry);
    }
    let server_entries: Vec<&str> = manifest
        .files
        .iter()
        .filter(|(rel, hash)| {
            rel.starts_with("server/")
                && rel.as_str() != "server/build-id"
                && hash.eq_ignore_ascii_case(&manifest.ssr_sha256)
        })
        .map(|(rel, _)| rel.as_str())
        .collect();
    match server_entries.as_slice() {
        [only] => validate_server_entry_path(only),
        [] => Ok(PathBuf::from(DEFAULT_SSR_ENTRY)),
        _ => Err(WebSsrError::BuildMismatch(
            "server/build-id has multiple server entry candidates without an explicit entry field"
                .to_owned(),
        )),
    }
}

fn validate_server_entry_path(rel: &str) -> Result<PathBuf, WebSsrError> {
    let path = Path::new(rel);
    if path.components().any(|c| {
        matches!(
            c,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return Err(WebSsrError::BuildMismatch(format!(
            "unsafe SSR entry path in build-id: {rel}"
        )));
    }
    let mut comps = path.components();
    let first_is_server = matches!(comps.next(), Some(Component::Normal(s)) if s == "server");
    let has_file = comps.next().is_some();
    if !first_is_server || !has_file {
        return Err(WebSsrError::BuildMismatch(format!(
            "SSR entry path must live under server/: {rel}"
        )));
    }
    Ok(path.to_path_buf())
}

/// 启动期读取并校验 `dir/web/index.html`、清单指定的 SSR 入口文件与 `dir/server/build-id` 的 SHA-256。
pub fn verify_dist_artifacts(dir: &Path) -> Result<VerifiedBuild, WebSsrError> {
    let web_dir = dir.join("web");
    let server_dir = dir.join("server");
    let index_bytes = std::fs::read(web_dir.join("index.html"))?;
    let build_id_raw = std::fs::read_to_string(server_dir.join("build-id"))?;
    let trimmed = build_id_raw.trim();

    let (ssr_entry, manifest) = if trimmed.starts_with('{') {
        let manifest: BuildIdManifest = serde_json::from_str(trimmed).map_err(|err| {
            WebSsrError::BuildMismatch(format!("invalid server/build-id JSON: {err}"))
        })?;
        let entry = select_manifest_entry(&manifest)?;
        (entry, Some(manifest))
    } else {
        (PathBuf::from(DEFAULT_SSR_ENTRY), None)
    };

    let entry_display = ssr_entry.display().to_string();
    let ssr_bytes = std::fs::read(dir.join(&ssr_entry))?;

    let index_html = String::from_utf8(index_bytes.clone())
        .map_err(|err| WebSsrError::BuildMismatch(format!("web/index.html is not UTF-8: {err}")))?;
    let ssr_source = String::from_utf8(ssr_bytes.clone()).map_err(|err| {
        WebSsrError::BuildMismatch(format!("{entry_display} is not UTF-8: {err}"))
    })?;
    if ssr_source.trim().is_empty() {
        return Err(WebSsrError::BuildMismatch(format!(
            "{entry_display} must not be empty"
        )));
    }

    let ssr_sha256 = sha256_hex(&ssr_bytes);
    let build_id = if let Some(manifest) = manifest {
        if !manifest.ssr_sha256.eq_ignore_ascii_case(&ssr_sha256) {
            return Err(WebSsrError::BuildMismatch(format!(
                "{entry_display} SHA-256 mismatch: expected {}, got {ssr_sha256}",
                manifest.ssr_sha256
            )));
        }
        for (rel, expected) in &manifest.files {
            verify_relative_file_hash(dir, rel, expected)?;
        }
        manifest.build_id
    } else {
        if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(WebSsrError::BuildMismatch(
                "server/build-id must be a 64-char SHA-256 hex digest or JSON manifest".to_owned(),
            ));
        }
        let combined = {
            let mut hasher = Sha256::new();
            hasher.update(&ssr_bytes);
            hasher.update([0]);
            hasher.update(&index_bytes);
            const_hex::encode(hasher.finalize())
        };
        if !trimmed.eq_ignore_ascii_case(&combined) && !trimmed.eq_ignore_ascii_case(&ssr_sha256) {
            return Err(WebSsrError::BuildMismatch(format!(
                "build-id SHA-256 mismatch: expected {trimmed}, got combined={combined} ssr={ssr_sha256}"
            )));
        }
        trimmed.to_owned()
    };

    Ok(VerifiedBuild {
        build_id,
        index_html,
        ssr_source,
        ssr_sha256,
        ssr_entry,
    })
}

fn verify_relative_file_hash(root: &Path, rel: &str, expected: &str) -> Result<(), WebSsrError> {
    let rel_path = Path::new(rel);
    if rel_path.components().any(|c| {
        matches!(
            c,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return Err(WebSsrError::BuildMismatch(format!(
            "unsafe file path in build-id: {rel}"
        )));
    }
    let bytes = std::fs::read(root.join(rel_path)).map_err(|err| {
        WebSsrError::BuildMismatch(format!("missing build-id artifact {rel}: {err}"))
    })?;
    let actual = sha256_hex(&bytes);
    if !actual.eq_ignore_ascii_case(expected) {
        return Err(WebSsrError::BuildMismatch(format!(
            "SHA-256 mismatch for {rel}: expected {expected}, got {actual}"
        )));
    }
    Ok(())
}
