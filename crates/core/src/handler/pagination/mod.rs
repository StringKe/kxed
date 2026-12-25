//! 列表接口的分页参数与响应外壳：`PageQuery`（页码）、`CursorQuery`（游标）与 `Collection<T>`。
//! 参数错误统一是 400 `invalid_page`，`parameter` 字段指出是哪个参数，查询串本身解不开（如重复键）时是 `query`。

mod collection;
mod cursor;
mod filter;
mod openapi;
#[cfg(test)]
mod tests;

pub use collection::{Collection, PageLinks, PageMeta};
pub use cursor::{Cursor, MAX_CURSOR_BYTES};
pub use filter::{FilterMatch, FilterOp};

use crate::handler::AppErr;
use crate::http::extract::{FromRequestParts, OriginalUri};
use crate::http::request::Parts;
use crate::http::{StatusCode, Uri};
use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};

/// 列表查询的排序方向。
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum SortDirection {
    #[default]
    #[serde(alias = "ascending")]
    Asc,
    #[serde(alias = "descending")]
    Desc,
}

impl SortDirection {
    /// 升序的语义别名常量（兼容 `Ascending` 写法）。
    #[allow(non_upper_case_globals)]
    pub const Ascending: Self = Self::Asc;
    /// 降序的语义别名常量（兼容 `Descending` 写法）。
    #[allow(non_upper_case_globals)]
    pub const Descending: Self = Self::Desc;

    /// URL 与 wire 上的写法（`"asc"` / `"desc"`）。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Asc => "asc",
            Self::Desc => "desc",
        }
    }

    /// `aria-sort` 的取值（`"ascending"` / `"descending"`）。
    pub const fn aria_sort(self) -> &'static str {
        match self {
            Self::Asc => "ascending",
            Self::Desc => "descending",
        }
    }

    /// 返回相反的排序方向。
    pub const fn reversed(self) -> Self {
        match self {
            Self::Asc => Self::Desc,
            Self::Desc => Self::Asc,
        }
    }

    /// 无法识别的方向返回 `None`，调用方保留原状态而不是猜一个。
    pub fn parse(text: &str) -> Option<Self> {
        let trimmed = text.trim();
        if trimmed.eq_ignore_ascii_case("asc") || trimmed.eq_ignore_ascii_case("ascending") {
            Some(Self::Asc)
        } else if trimmed.eq_ignore_ascii_case("desc") || trimmed.eq_ignore_ascii_case("descending")
        {
            Some(Self::Desc)
        } else {
            None
        }
    }
}

/// 一页死信与下一页游标；JSON 形态为 `{"letters", "next"}`。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeadLetterPage<L, C = String> {
    pub letters: Vec<L>,
    /// 后面还有死信时下一页的起点；为 `None` 时已读完。
    pub next: Option<C>,
}

impl<L, C> Default for DeadLetterPage<L, C> {
    fn default() -> Self {
        Self {
            letters: Vec::new(),
            next: None,
        }
    }
}

/// 分页参数错误的 `error` 码；游标里的列值与排序列类型不符时也用它。
pub const INVALID_PAGE: &str = "invalid_page";

/// 未传 `per_page` 或 `limit` 时每页条数。
pub const DEFAULT_PER_PAGE: u64 = 15;

/// `per_page` 与 `limit` 的上限，超过是 400，不静默截断。
pub const MAX_PER_PAGE: u64 = 100;

/// `?page=2&per_page=20`。`page` 从 1 开始，缺省 1；`per_page` 取 `1..=MAX_PER_PAGE`，缺省 [`DEFAULT_PER_PAGE`]。
/// 超过最后一页不是错误，[`Collection::paged`] 返回空 `data`。
/// ```
/// use kxed_core::{AppErr, Collection, PageQuery};
///
/// async fn notes(page: PageQuery) -> Result<Collection<String>, AppErr> {
///     let total = 42;
///     let rows = vec![format!("offset {}", page.offset())];
///     Ok(Collection::paged(rows, total, &page))
/// }
/// # let _ = kxed_core::http::Router::<()>::new().route("/notes", kxed_core::http::get(notes));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageQuery {
    page: u64,
    per_page: u64,
    base: LinkBase,
}

/// `?after=<token>&limit=20`。没有 `after` 是第一页；`limit` 的范围与缺省同 `per_page`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorQuery {
    after: Option<Cursor>,
    limit: u64,
    base: LinkBase,
}

#[derive(Deserialize)]
struct RawPage {
    page: Option<String>,
    per_page: Option<String>,
}

#[derive(Deserialize)]
struct RawCursor {
    after: Option<String>,
    limit: Option<String>,
}

impl PageQuery {
    /// 从请求 URI 解析；`from_request_parts` 用的就是它，Livecell 页面与测试可直接调用。
    pub fn from_uri(uri: &Uri) -> Result<Self, AppErr> {
        let raw = crate::http::extract::Query::<RawPage>::try_from_uri(uri)
            .map_err(|rejection| invalid("query", rejection.to_string()))?
            .0;
        let page = match raw.page {
            None => 1,
            Some(text) => parse_count("page", &text, u64::MAX)?,
        };
        let per_page = per_page("per_page", raw.per_page)?;
        let max_offset = i64::MAX.unsigned_abs();
        if (page - 1)
            .checked_mul(per_page)
            .is_none_or(|offset| offset > max_offset)
        {
            return Err(invalid("page", format!("page {page} is out of range")));
        }
        Ok(Self {
            page,
            per_page,
            base: LinkBase::of(uri, "page"),
        })
    }

    pub fn page(&self) -> u64 {
        self.page
    }

    pub fn per_page(&self) -> u64 {
        self.per_page
    }

    /// 本页第一条的偏移，即 SQL 的 `OFFSET`；解析时已保证不超过 `i64::MAX`。
    pub fn offset(&self) -> u64 {
        (self.page - 1) * self.per_page
    }

    pub(crate) fn link(&self, page: u64) -> String {
        self.base.with(&page.to_string())
    }
}

impl CursorQuery {
    pub fn from_uri(uri: &Uri) -> Result<Self, AppErr> {
        let raw = crate::http::extract::Query::<RawCursor>::try_from_uri(uri)
            .map_err(|rejection| invalid("query", rejection.to_string()))?
            .0;
        let after = raw.after.as_deref().map(Cursor::parse).transpose()?;
        Ok(Self {
            after,
            limit: per_page("limit", raw.limit)?,
            base: LinkBase::of(uri, "after"),
        })
    }

    /// 上一页最后一条的位置；`None` 是第一页。
    pub fn after(&self) -> Option<&Cursor> {
        self.after.as_ref()
    }

    pub fn limit(&self) -> u64 {
        self.limit
    }

    pub(crate) fn first_link(&self) -> String {
        self.base.without()
    }

    pub(crate) fn next_link(&self, cursor: &Cursor) -> String {
        self.base.with(cursor.token())
    }
}

impl<S: Send + Sync> FromRequestParts<S> for PageQuery {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, AppErr> {
        Self::from_uri(request_uri(parts))
    }
}

impl<S: Send + Sync> FromRequestParts<S> for CursorQuery {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, AppErr> {
        Self::from_uri(request_uri(parts))
    }
}

/// 路由组经 `nest` 挂载时 `parts.uri` 已去掉前缀，链接要用客户端请求的原始路径。
fn request_uri(parts: &Parts) -> &Uri {
    parts
        .extensions
        .get::<OriginalUri>()
        .map_or(&parts.uri, |original| &original.0)
}

fn per_page(parameter: &'static str, text: Option<String>) -> Result<u64, AppErr> {
    text.map_or(Ok(DEFAULT_PER_PAGE), |text| {
        parse_count(parameter, &text, MAX_PER_PAGE)
    })
}

fn parse_count(parameter: &'static str, text: &str, max: u64) -> Result<u64, AppErr> {
    match text.parse::<u64>() {
        Ok(value) if (1..=max).contains(&value) => Ok(value),
        _ => Err(invalid(
            parameter,
            format!("{parameter} must be an integer between 1 and {max}"),
        )),
    }
}

pub(super) fn invalid(parameter: &'static str, message: impl Into<String>) -> AppErr {
    AppErr::new(StatusCode::BAD_REQUEST, message)
        .with_code(INVALID_PAGE)
        .with_detail("parameter", parameter)
}

/// 生成翻页链接用的路径与其余查询参数；只替换本分页方式的位置参数，筛选、排序与 `per_page` 原样保留。
#[derive(Debug, Clone, PartialEq, Eq)]
struct LinkBase {
    path: String,
    kept: String,
    param: &'static str,
}

impl LinkBase {
    fn of(uri: &Uri, param: &'static str) -> Self {
        let kept = uri
            .query()
            .unwrap_or_default()
            .split('&')
            .filter(|segment| {
                let key = segment.split_once('=').map_or(*segment, |(key, _)| key);
                !segment.is_empty() && percent_decode_str(key).decode_utf8_lossy() != param
            })
            .collect::<Vec<_>>()
            .join("&");
        Self {
            path: uri.path().to_owned(),
            kept,
            param,
        }
    }

    fn without(&self) -> String {
        if self.kept.is_empty() {
            self.path.clone()
        } else {
            format!("{}?{}", self.path, self.kept)
        }
    }

    /// `value` 只会是十进制页码或 base64url 游标，都不需要再编码。
    fn with(&self, value: &str) -> String {
        let separator = if self.kept.is_empty() { "" } else { "&" };
        format!(
            "{}?{}{separator}{}={value}",
            self.path, self.kept, self.param
        )
    }
}
