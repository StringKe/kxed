use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;

/// 前端产物的来源：运行期目录或编译期内嵌字节。两种来源都拒绝绝对路径、`..`、反斜杠、冒号与 NUL。
#[derive(Clone)]
pub struct FrontendAssets {
    source: Source,
}

#[derive(Clone)]
enum Source {
    Dir(Arc<PathBuf>),
    Embedded(Arc<Vec<(&'static str, &'static [u8])>>),
}

/// 一次静态文件读取的结果：字节、内容类型与缓存策略。
pub struct FrontendFile {
    pub bytes: Cow<'static, [u8]>,
    pub content_type: &'static str,
    pub cache_control: &'static str,
}

impl FrontendFile {
    fn new(bytes: Cow<'static, [u8]>, relative: &str) -> Self {
        Self {
            bytes,
            content_type: content_type(relative),
            cache_control: if relative.ends_with("index.html") {
                "no-cache"
            } else {
                "public, max-age=3600"
            },
        }
    }
}

impl FrontendAssets {
    /// 从运行期目录读取前端产物。请求路径逐段校验，符号链接解析后仍须落在目录内。
    pub fn dir(path: impl Into<PathBuf>) -> Self {
        Self {
            source: Source::Dir(Arc::new(path.into())),
        }
    }

    /// 编译期内嵌的前端产物：键是相对路径（如 `"index.html"`、`"assets/app.js"`），值是静态字节。
    pub fn embedded(files: impl IntoIterator<Item = (&'static str, &'static [u8])>) -> Self {
        let files = files
            .into_iter()
            .map(|(path, bytes)| (path.trim_start_matches('/'), bytes))
            .collect();
        Self {
            source: Source::Embedded(Arc::new(files)),
        }
    }

    /// 读取精确路径的文件；空路径与以 `/` 结尾的路径读取该目录下的 `index.html`。
    pub fn file(&self, path: &str) -> Option<FrontendFile> {
        let relative = relative_path(path)?;
        match &self.source {
            Source::Dir(root) => {
                let root = root.canonicalize().ok()?;
                let candidate = root.join(&relative);
                let target = candidate.canonicalize().ok()?;
                if !target.starts_with(&root) || !target.is_file() {
                    return None;
                }
                let bytes = std::fs::read(&target).ok()?;
                Some(FrontendFile::new(Cow::Owned(bytes), &relative))
            }
            Source::Embedded(files) => files
                .iter()
                .find(|(name, _)| *name == relative)
                .map(|(_, bytes)| FrontendFile::new(Cow::Borrowed(bytes), &relative)),
        }
    }

    /// 先按精确路径查找；没有扩展名的路由路径回落到 `index.html`，交给前端路由接管。
    pub fn spa_file(&self, path: &str) -> Option<FrontendFile> {
        if let Some(file) = self.file(path) {
            return Some(file);
        }
        let trimmed = path.trim_start_matches('/');
        if trimmed.is_empty() || trimmed.ends_with('/') {
            return None;
        }
        let last = trimmed.rsplit('/').next().unwrap_or(trimmed);
        if last.contains('.') {
            return None;
        }
        self.file("index.html")
    }
}

fn relative_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim_start_matches('/');
    if trimmed.is_empty() {
        return Some("index.html".to_string());
    }
    let mut normalized = String::with_capacity(trimmed.len() + 10);
    if let Some(directory) = trimmed.strip_suffix('/') {
        if !directory.is_empty() {
            for segment in directory.split('/') {
                valid_segment(segment)?;
                normalized.push_str(segment);
                normalized.push('/');
            }
        }
        normalized.push_str("index.html");
        return Some(normalized);
    }
    for (index, segment) in trimmed.split('/').enumerate() {
        valid_segment(segment)?;
        if index > 0 {
            normalized.push('/');
        }
        normalized.push_str(segment);
    }
    Some(normalized)
}

fn valid_segment(segment: &str) -> Option<()> {
    if segment.is_empty()
        || segment == "."
        || segment == ".."
        || segment.contains('\\')
        || segment.contains(':')
        || segment.contains('\0')
    {
        return None;
    }
    Some(())
}

fn content_type(relative: &str) -> &'static str {
    let extension = relative
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase());
    match extension.as_deref() {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json" | "map") => "application/json; charset=utf-8",
        Some("webmanifest") => "application/manifest+json; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("avif") => "image/avif",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        Some("txt") => "text/plain; charset=utf-8",
        Some("xml") => "application/xml; charset=utf-8",
        Some("pdf") => "application/pdf",
        _ => "application/octet-stream",
    }
}
