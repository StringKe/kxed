use kxed_core::http::HeaderValue;
use kxed_core::http::header::CONTENT_TYPE;
use kxed_core::http::response::{IntoResponse, Response};
use minijinja::AutoEscape;

/// 一次渲染的结果；作为响应返回时 `Content-Type` 与转义方式取自同一个按模板名的判定。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    pub(crate) body: String,
    pub(crate) format: Format,
}

impl Rendered {
    pub fn body(&self) -> &str {
        &self.body
    }

    pub fn into_body(self) -> String {
        self.body
    }

    /// `.html`、`.htm` 是 `text/html`，`.xml` 是 `application/xml`，其余是 `text/plain`，都带 `charset=utf-8`。
    pub fn content_type(&self) -> &'static str {
        self.format.content_type()
    }
}

impl IntoResponse for Rendered {
    fn into_response(self) -> Response {
        let content_type = HeaderValue::from_static(self.content_type());
        ([(CONTENT_TYPE, content_type)], self.body).into_response()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    Html,
    Xml,
    Text,
}

impl Format {
    /// 与 MiniJinja 默认回调相同：先去掉 `.j2`、`.jinja`、`.jinja2` 后缀再取扩展名，另外不区分大小写。
    pub(crate) fn of(name: &str) -> Self {
        let name = [".j2", ".jinja", ".jinja2"]
            .iter()
            .find_map(|suffix| strip_suffix_ignore_case(name, suffix))
            .unwrap_or(name);
        match name
            .rsplit('.')
            .next()
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("html" | "htm") => Self::Html,
            Some("xml") => Self::Xml,
            _ => Self::Text,
        }
    }

    pub(crate) fn auto_escape(self) -> AutoEscape {
        match self {
            Self::Html | Self::Xml => AutoEscape::Html,
            Self::Text => AutoEscape::None,
        }
    }

    pub(crate) fn content_type(self) -> &'static str {
        match self {
            Self::Html => "text/html; charset=utf-8",
            Self::Xml => "application/xml; charset=utf-8",
            Self::Text => "text/plain; charset=utf-8",
        }
    }
}

fn strip_suffix_ignore_case<'a>(name: &'a str, suffix: &str) -> Option<&'a str> {
    let split = name.len().checked_sub(suffix.len())?;
    let tail = name.get(split..)?;
    name.get(..split)
        .filter(|_| tail.eq_ignore_ascii_case(suffix))
}
