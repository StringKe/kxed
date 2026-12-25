use super::{Cursor, CursorQuery, PageQuery};
use crate::http::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

/// 列表响应 `{data, meta, links}`，200 JSON。单条资源直接返回 serde 结构体，不套这层。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Collection<T> {
    pub data: Vec<T>,
    pub meta: PageMeta,
    pub links: PageLinks,
}

/// 页码分页给总数与最后一页；游标分页不数总数，只给下一页游标与是否还有。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(untagged)]
pub enum PageMeta {
    Offset {
        #[schema(maximum = 9_007_199_254_740_991_u64)]
        page: u64,
        #[schema(maximum = 9_007_199_254_740_991_u64)]
        per_page: u64,
        #[schema(maximum = 9_007_199_254_740_991_u64)]
        total: u64,
        #[schema(maximum = 9_007_199_254_740_991_u64)]
        last_page: u64,
    },
    Cursor {
        #[schema(maximum = 9_007_199_254_740_991_u64)]
        limit: u64,
        next_cursor: Option<String>,
        has_more: bool,
    },
}

/// 翻页链接是带查询参数的绝对路径（不含协议与主机），没有对应页时是 `null`。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct PageLinks {
    pub first: Option<String>,
    pub last: Option<String>,
    pub prev: Option<String>,
    pub next: Option<String>,
}

impl<T> Collection<T> {
    /// `data` 是 `page.offset()` 起的至多 `page.per_page()` 条，`total` 是同一条件下的总数。
    pub fn paged(data: Vec<T>, total: u64, page: &PageQuery) -> Self {
        let last_page = total.div_ceil(page.per_page()).max(1);
        let current = page.page();
        Self {
            data,
            meta: PageMeta::Offset {
                page: current,
                per_page: page.per_page(),
                total,
                last_page,
            },
            links: PageLinks {
                first: Some(page.link(1)),
                last: Some(page.link(last_page)),
                prev: (current > 1).then(|| page.link(current - 1)),
                next: (current < last_page).then(|| page.link(current + 1)),
            },
        }
    }

    /// procedure 列表的同形构造：没有请求 URI，`links` 全空，翻页靠 input 里带回的页码。
    pub fn from_list(data: Vec<T>, total: u64, page: u32, per_page: u32) -> Self {
        let per_page = u64::from(per_page.max(1));
        let page = u64::from(page.max(1));
        Self {
            data,
            meta: PageMeta::Offset {
                page,
                per_page,
                total,
                last_page: total.div_ceil(per_page).max(1),
            },
            links: PageLinks::default(),
        }
    }

    /// procedure 列表的游标形态：没有请求 URI，`links` 全空，下一页靠 input 的 `after` 带回 `next` 的 token。
    pub fn from_cursor(data: Vec<T>, next: Option<Cursor>, limit: u32) -> Self {
        Self {
            data,
            meta: PageMeta::Cursor {
                limit: u64::from(limit),
                next_cursor: next.as_ref().map(|cursor| cursor.token().to_owned()),
                has_more: next.is_some(),
            },
            links: PageLinks::default(),
        }
    }

    /// `next` 是本页最后一条的游标，没有下一页时传 `None`。通常多取一条判断是否还有下一页。
    pub fn cursored(data: Vec<T>, next: Option<Cursor>, query: &CursorQuery) -> Self {
        Self {
            data,
            meta: PageMeta::Cursor {
                limit: query.limit(),
                next_cursor: next.as_ref().map(|cursor| cursor.token().to_owned()),
                has_more: next.is_some(),
            },
            links: PageLinks {
                first: Some(query.first_link()),
                next: next.as_ref().map(|cursor| query.next_link(cursor)),
                ..PageLinks::default()
            },
        }
    }

    /// 把查询得到的 model 转成响应用的视图类型，分页信息不变。
    pub fn map<U>(self, convert: impl FnMut(T) -> U) -> Collection<U> {
        Collection {
            data: self.data.into_iter().map(convert).collect(),
            meta: self.meta,
            links: self.links,
        }
    }
}

impl<T: Serialize> IntoResponse for Collection<T> {
    fn into_response(self) -> Response {
        crate::http::extract::Json(self).into_response()
    }
}
