//! 分页状态：总条数、当前页与每页条数。服务端持有它，浏览器只回传想去的页码或条数，
//! 钳制与校验都在这里完成；打开 URL 同步后页码与条数写进地址，Navigate 与 Remount 回到同一页。

use super::{KEY_PAGE, KEY_PER_PAGE, PAGINATION_FIELD_ROOT};
use crate::layouts::{query, token};
use crate::table::{DEFAULT_PER_PAGE, MAX_PER_PAGE};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaginationState {
    pub(super) name: String,
    pub(super) page: u32,
    pub(super) per_page: u32,
    pub(super) default_per_page: u32,
    pub(super) per_page_options: Vec<u32>,
    pub(super) total: Option<u64>,
    pub(super) disabled: bool,
    pub(super) url: bool,
    pub(super) path: String,
    pub(super) location_query: String,
}

impl PaginationState {
    /// 名字同时是 URL 键前缀、store 命名空间与动作前缀，规整成只含字母、数字、`-` 与 `_` 的标识符；
    /// 以数字开头时补 `_`，否则 store 会把 `$pagination` 建成数组。
    pub fn new(name: impl Into<String>) -> Self {
        let mut name = token(&name.into(), "pagination");
        if name.starts_with(|character: char| character.is_ascii_digit()) {
            name.insert(0, '_');
        }
        Self {
            name,
            page: 1,
            per_page: DEFAULT_PER_PAGE,
            default_per_page: DEFAULT_PER_PAGE,
            per_page_options: Vec::new(),
            total: None,
            disabled: false,
            url: false,
            path: String::new(),
            location_query: String::new(),
        }
    }

    /// 默认每页条数，同时是 URL 里省略 `per_page` 键时的取值。夹在 `1..=MAX_PER_PAGE`。
    pub fn with_per_page(mut self, per_page: u32) -> Self {
        let per_page = per_page.clamp(1, MAX_PER_PAGE);
        self.per_page = per_page;
        self.default_per_page = per_page;
        self
    }

    /// 可切换的每页条数。超出 `1..=MAX_PER_PAGE` 的选项被丢弃，其余去重后升序排列；
    /// 设置之后浏览器只能切到这些取值。
    pub fn per_page_options(mut self, options: impl IntoIterator<Item = u32>) -> Self {
        let mut options: Vec<u32> = options
            .into_iter()
            .filter(|option| (1..=MAX_PER_PAGE).contains(option))
            .collect();
        options.sort_unstable();
        options.dedup();
        self.per_page_options = options;
        self
    }

    pub fn with_total(mut self, total: u64) -> Self {
        self.set_total(total);
        self
    }

    pub fn with_page(mut self, page: u32) -> Self {
        self.set_page(page);
        self
    }

    /// 页码与每页条数写进地址栏，键名形如 `<名>_page` 与 `<名>_per_page`。同页的表格或列表不能同名。
    pub fn with_url(mut self) -> Self {
        self.url = true;
        self
    }

    pub fn disable(mut self) -> Self {
        self.disabled = true;
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub const fn page(&self) -> u32 {
        self.page
    }

    pub const fn per_page(&self) -> u32 {
        self.per_page
    }

    pub fn per_page_choices(&self) -> &[u32] {
        &self.per_page_options
    }

    pub const fn total(&self) -> Option<u64> {
        self.total
    }

    pub const fn is_disabled(&self) -> bool {
        self.disabled
    }

    pub const fn uses_url(&self) -> bool {
        self.url
    }

    /// 禁用只在服务端生效才算数：禁用期间 `apply` 与 `handle` 不接受任何翻页。
    pub fn set_disabled(&mut self, disabled: bool) {
        self.disabled = disabled;
    }

    /// 总页数，至少 1。总数未知时按当前页算，页码只在总数已知后才被夹住。
    pub fn total_pages(&self) -> u32 {
        match self.total {
            Some(total) => total
                .div_ceil(u64::from(self.per_page))
                .clamp(1, u64::from(u32::MAX)) as u32,
            None => self.page,
        }
    }

    /// 本页第一条记录之前的条数，数据源按它取数。
    pub const fn offset(&self) -> u64 {
        (self.page.saturating_sub(1) as u64).saturating_mul(self.per_page as u64)
    }

    /// 本页记录的首尾序号，从 1 起算；没有记录或总数未知时是 `(0, 0)`。
    pub fn range(&self) -> (u64, u64) {
        match self.total {
            Some(total) if self.offset() < total => (
                self.offset() + 1,
                (self.offset() + u64::from(self.per_page)).min(total),
            ),
            _ => (0, 0),
        }
    }

    pub fn has_previous(&self) -> bool {
        self.page > 1
    }

    pub fn has_next(&self) -> bool {
        self.page < self.total_pages()
    }

    /// 取数之后交回总条数。当前页超出新的总页数时退到最后一页，返回页码是否因此改变，
    /// 改变时调用方要按新页码重新取数。
    pub fn set_total(&mut self, total: u64) -> bool {
        self.total = Some(total);
        self.clamp_page()
    }

    /// 页码夹在 `1..=total_pages`，返回页码是否改变。
    pub fn set_page(&mut self, page: u32) -> bool {
        let before = self.page;
        self.page = page.max(1);
        self.clamp_page();
        self.page != before
    }

    /// 切换每页条数后保留当前页，超出新的总页数时退到最后一页，与 Ant Design 的行为一致。
    /// 不在可选项里的取值被拒绝，返回 `false`。
    pub fn set_per_page(&mut self, per_page: u32) -> bool {
        if !self.accepts_per_page(per_page) || per_page == self.per_page {
            return false;
        }
        self.per_page = per_page;
        self.clamp_page();
        true
    }

    pub(super) fn accepts_per_page(&self, per_page: u32) -> bool {
        if self.per_page_options.is_empty() {
            (1..=MAX_PER_PAGE).contains(&per_page)
        } else {
            self.per_page_options.contains(&per_page)
        }
    }

    fn clamp_page(&mut self) -> bool {
        let before = self.page;
        if self.total.is_some() {
            self.page = self.page.clamp(1, self.total_pages());
        }
        self.page != before
    }

    /// 从地址重建页码与每页条数。缺席、非数字或不在可选项里的取值回到默认值。
    pub fn read_location(&mut self, path: &str, location: Option<&str>) {
        self.path = path.to_string();
        self.location_query = location
            .unwrap_or_default()
            .trim_start_matches('?')
            .to_string();
        let read = |key: &str| {
            query::value(&self.location_query, &self.url_key(key))
                .and_then(|raw| raw.trim().parse::<u32>().ok())
        };
        let per_page = read(KEY_PER_PAGE).filter(|value| self.accepts_per_page(*value));
        let page = read(KEY_PAGE).unwrap_or(1);
        self.per_page = per_page.unwrap_or(self.default_per_page);
        self.page = page.max(1);
        self.clamp_page();
    }

    /// 指定页码与条数的本页地址。其余查询键原样保留，第 1 页与默认条数不写进地址。
    pub fn url_for(&self, page: u32, per_page: u32) -> String {
        let page = if page > 1 {
            page.to_string()
        } else {
            String::new()
        };
        let per_page = if per_page == self.default_per_page {
            String::new()
        } else {
            per_page.to_string()
        };
        let encoded = query::replace_value(&self.location_query, &self.url_key(KEY_PAGE), &page);
        let encoded = query::replace_value(&encoded, &self.url_key(KEY_PER_PAGE), &per_page);
        query::location(&self.path, &encoded)
    }

    pub fn page_url(&self, page: u32) -> String {
        self.url_for(page, self.per_page)
    }

    pub fn current_url(&self) -> String {
        self.url_for(self.page, self.per_page)
    }

    /// 本组件某个 URL 键的完整名字，例如 `orders_page`。
    pub fn url_key(&self, key: &str) -> String {
        format!("{}_{key}", self.name)
    }

    /// 本组件某个键在 field store 里的路径，例如 `$pagination.orders.page`。
    pub fn field_path(&self, key: &str) -> String {
        format!("{PAGINATION_FIELD_ROOT}.{}.{key}", self.name)
    }

    /// 页码按钮的结构化调用目标，参数是 `[页码]`。
    pub fn page_action(&self) -> String {
        format!("{PAGINATION_FIELD_ROOT}.{}.$page", self.name)
    }

    /// 每页条数下拉回传的 `field:` 目标。
    pub fn per_page_target(&self) -> String {
        format!("field:{}", self.field_path(KEY_PER_PAGE))
    }
}
