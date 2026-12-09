use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use walkdir::WalkDir;

/// 静态资源 blake3 内容指纹表，记录规范化公网路径到 8 位小写十六进制哈希的映射。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssetManifest {
    entries: BTreeMap<String, String>,
}

impl AssetManifest {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn entries(&self) -> &BTreeMap<String, String> {
        &self.entries
    }

    /// 注册单条静态资源路径与指纹（自动补全前导 `/`）。
    pub fn insert(&mut self, path: impl Into<String>, fingerprint: impl Into<String>) {
        let normalized = normalize_asset_path(&path.into());
        self.entries.insert(normalized, fingerprint.into());
    }

    /// 合并另一张指纹表；路径冲突时以 `other` 为准。
    pub fn merge(&mut self, other: Self) {
        self.entries.extend(other.entries);
    }

    /// 递归扫描本地静态目录，按文件内容计算 8 位十六进制 `blake3` 指纹，绑定到 `route_prefix` 下。
    pub fn scan_dir(route_prefix: &str, dir: impl AsRef<Path>) -> io::Result<Self> {
        let mut manifest = Self::new();
        manifest.extend_dir(route_prefix, dir)?;
        Ok(manifest)
    }

    /// 递归扫描本地静态目录并将结果追加到当前指纹表；指向目录外的符号链接会被跳过。
    pub fn extend_dir(&mut self, route_prefix: &str, dir: impl AsRef<Path>) -> io::Result<()> {
        let root = std::fs::canonicalize(dir.as_ref())?;
        if !root.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                format!("{} is not a directory", root.display()),
            ));
        }
        let prefix = normalize_route_prefix(route_prefix);
        for entry in WalkDir::new(&root).follow_links(false) {
            let entry = entry.map_err(io::Error::other)?;
            if entry.file_type().is_dir() {
                continue;
            }
            let Ok(resolved) = std::fs::canonicalize(entry.path()) else {
                continue;
            };
            if !resolved.starts_with(&root) || !resolved.is_file() {
                continue;
            }
            let Ok(relative) = entry.path().strip_prefix(&root) else {
                continue;
            };
            let Some(rel_url) = relative_url_path(relative) else {
                continue;
            };
            let bytes = std::fs::read(&resolved)?;
            let hash = blake3::hash(&bytes);
            let short = hash.to_hex()[..8].to_owned();
            let public_path = if prefix.is_empty() {
                format!("/{rel_url}")
            } else {
                format!("{prefix}/{rel_url}")
            };
            self.entries.insert(public_path, short);
        }
        Ok(())
    }

    /// 查询指定路径对应的 8 位十六进制指纹（忽略路径中可能携带的查询串与片段）。
    pub fn fingerprint(&self, path: &str) -> Option<&str> {
        let (base, _, _) = split_url_parts(path);
        let normalized = normalize_asset_path(base);
        self.entries.get(&normalized).map(String::as_str)
    }

    /// 为已登记的静态资源生成带 `?h=<8hex>` 指纹参数的 URL；未命中时安全原样返回。
    pub fn url(&self, path: &str) -> String {
        let (base, query, fragment) = split_url_parts(path);
        let Some(hash) = self.fingerprint(base) else {
            return path.to_owned();
        };
        let suffix = fragment.map_or("", |frag| frag);
        match query {
            None | Some("") => format!("{base}?h={hash}{suffix}"),
            Some(q) if has_hash_query_param(q) => path.to_owned(),
            Some(q) => format!("{base}?{q}&h={hash}{suffix}"),
        }
    }

    /// 校验请求路径与查询串中的 `h=<hash>` 是否与当前文件指纹完全匹配。
    pub fn matches_query(&self, path: &str, query: Option<&str>) -> bool {
        let Some(expected) = self.fingerprint(path) else {
            return false;
        };
        let Some(query) = query else {
            return false;
        };
        query
            .split('&')
            .filter_map(|pair| pair.strip_prefix("h="))
            .any(|candidate| candidate == expected)
    }
}

fn normalize_route_prefix(prefix: &str) -> String {
    let trimmed = prefix.trim().trim_matches('/');
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("/{trimmed}")
    }
}

fn normalize_asset_path(path: &str) -> String {
    if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("/{path}")
    }
}

fn relative_url_path(relative: &Path) -> Option<String> {
    let mut segments = Vec::new();
    for component in relative.components() {
        let std::path::Component::Normal(part) = component else {
            return None;
        };
        segments.push(part.to_str()?);
    }
    if segments.is_empty() {
        return None;
    }
    Some(segments.join("/"))
}

fn split_url_parts(path: &str) -> (&str, Option<&str>, Option<&str>) {
    let (without_frag, fragment) = match path.find('#') {
        Some(index) => (&path[..index], Some(&path[index..])),
        None => (path, None),
    };
    let (base, query) = match without_frag.find('?') {
        Some(index) => (&without_frag[..index], Some(&without_frag[index + 1..])),
        None => (without_frag, None),
    };
    (base, query, fragment)
}

fn has_hash_query_param(query: &str) -> bool {
    query.split('&').any(|pair| pair.starts_with("h="))
}

#[cfg(test)]
mod tests {
    use super::AssetManifest;

    #[test]
    fn scan_dir_computes_eight_hex_blake3_fingerprints_and_builds_urls() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("js")).expect("create js dir");
        std::fs::write(dir.path().join("app.css"), "body { color: #111; }").expect("write css");
        std::fs::write(dir.path().join("js/main.js"), "console.log('hi');").expect("write js");

        let manifest = AssetManifest::scan_dir("/static", dir.path()).expect("scan_dir");
        assert_eq!(manifest.len(), 2);

        let expected_css = &blake3::hash(b"body { color: #111; }").to_hex()[..8];
        assert_eq!(manifest.fingerprint("/static/app.css"), Some(expected_css));
        assert_eq!(
            manifest.url("/static/app.css"),
            format!("/static/app.css?h={expected_css}")
        );
        assert_eq!(
            manifest.url("/static/app.css#top"),
            format!("/static/app.css?h={expected_css}#top")
        );
        assert_eq!(
            manifest.url("/static/app.css?v=1"),
            format!("/static/app.css?v=1&h={expected_css}")
        );
        assert_eq!(manifest.url("/static/missing.css"), "/static/missing.css");
        assert!(manifest.matches_query("/static/app.css", Some(&format!("h={expected_css}"))));
        assert!(manifest.matches_query(
            "/static/app.css",
            Some(&format!("foo=bar&h={expected_css}"))
        ));
        assert!(!manifest.matches_query("/static/app.css", Some("h=00000000")));
        assert!(!manifest.matches_query("/static/app.css", None));
        assert!(!manifest.matches_query("/static/missing.css", Some(&format!("h={expected_css}"))));
    }
}
