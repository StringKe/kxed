use kxed_core::AppErr;
use kxed_core::http::StatusCode;
use percent_encoding::percent_decode_str;

/// 校验并解码后的请求路径；`directory` 为真时优先取 `<rel>/index.html`。
pub(crate) struct ParsedPath {
    segments: Vec<String>,
    directory: bool,
}

impl ParsedPath {
    /// 按顺序尝试的产物相对路径：目录请求只有 `<rel>/index.html`，其余先试精确文件再试 `<rel>/index.html`。
    pub(crate) fn candidates(&self) -> Vec<String> {
        let base = self.segments.join("/");
        if base.is_empty() {
            return vec!["index.html".to_owned()];
        }
        if self.directory {
            return vec![format!("{base}/index.html")];
        }
        vec![base.clone(), format!("{base}/index.html")]
    }
}

pub(crate) fn parse_path(raw: &str) -> Result<ParsedPath, AppErr> {
    if !raw.starts_with('/') || raw.contains('\\') || raw.contains('\0') {
        return Err(invalid_path());
    }
    let mut rest = &raw[1..];
    let mut directory = rest.is_empty();
    if let Some(stripped) = rest.strip_suffix('/') {
        directory = true;
        rest = stripped;
    }
    let mut segments = Vec::new();
    if !rest.is_empty() {
        for raw_segment in rest.split('/') {
            if raw_segment.is_empty() {
                return Err(invalid_path());
            }
            let decoded = percent_decode_str(raw_segment)
                .decode_utf8()
                .map_err(|_| invalid_path())?;
            if decoded.is_empty()
                || decoded == "."
                || decoded == ".."
                || decoded.contains('/')
                || decoded.contains('\\')
                || decoded.contains('\0')
                || decoded.chars().any(char::is_control)
            {
                return Err(invalid_path());
            }
            segments.push(decoded.into_owned());
        }
    }
    Ok(ParsedPath {
        segments,
        directory,
    })
}

fn invalid_path() -> AppErr {
    AppErr::new(StatusCode::BAD_REQUEST, "invalid request path").with_code("invalid_path")
}

pub(crate) fn valid_manifest_key(key: &str) -> bool {
    !key.is_empty()
        && !key.starts_with('/')
        && !key.ends_with('/')
        && !key.contains('\\')
        && !key.contains('\0')
        && key.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && !segment.chars().any(char::is_control)
                && !segment.contains('\\')
        })
}
