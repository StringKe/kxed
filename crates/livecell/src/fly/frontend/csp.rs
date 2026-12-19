/// 前端页面的 CSP：脚本与连接只允许同源，预览 iframe 默认只允许同源，外层只允许同源后台嵌入。
/// `frame-ancestors` 固定为 `'self'`，任意外站都不能把后台或前端页面嵌进去。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrontendCsp {
    frame_src: Vec<String>,
}

impl Default for FrontendCsp {
    fn default() -> Self {
        Self::new()
    }
}

impl FrontendCsp {
    /// 默认 `frame-src 'self'`：可嵌入同源预览路径。
    pub fn new() -> Self {
        Self {
            frame_src: vec!["'self'".to_string()],
        }
    }

    /// 替换 `frame-src` 来源列表。接受 `'self'`、`'none'` 或 `http(s)://host[:port]`（含 `*.example.com` 子域通配），拒绝 `*`、协议源与非法字符。
    pub fn frame_src(mut self, sources: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.frame_src = sources
            .into_iter()
            .map(|source| source.into().trim().to_string())
            .collect();
        self
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        let has_none = self.frame_src.iter().any(|source| source == "'none'");
        if has_none && self.frame_src.len() > 1 {
            return Err("frame-src cannot mix 'none' with other sources".to_string());
        }
        for source in &self.frame_src {
            if !valid_frame_source(source) {
                return Err(format!(
                    "frame-src source `{source}` must be 'self', 'none' or an http(s) origin such as https://preview.example.com"
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn policy(&self) -> String {
        let frame_src = if self.frame_src.is_empty() {
            "'none'".to_string()
        } else {
            self.frame_src.join(" ")
        };
        format!(
            "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; frame-src {frame_src}; form-action 'self'; base-uri 'none'; frame-ancestors 'self'"
        )
    }
}

fn valid_frame_source(source: &str) -> bool {
    if matches!(source, "'self'" | "'none'") {
        return true;
    }
    if source.is_empty()
        || !source
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && !matches!(byte, b';' | b','))
    {
        return false;
    }
    let Some((scheme, rest)) = source.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    let authority = rest.split('/').next().unwrap_or("");
    let host = authority.split(':').next().unwrap_or("");
    !host.is_empty() && host != "*"
}
