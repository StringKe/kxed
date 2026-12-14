use crate::sdui::FilterOp;
use sea_orm::ColumnTrait;

/// 全局与单列搜索在 SQL 层的匹配模式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchMatchMode {
    #[default]
    Contains,
    Prefix,
    Exact,
}

/// 单列允许的高级筛选操作符集合。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ColumnFilterOps {
    bits: u16,
}

impl ColumnFilterOps {
    pub const fn empty() -> Self {
        Self { bits: 0 }
    }

    pub const fn allows(self, op: FilterOp) -> bool {
        (self.bits & Self::bit(op)) != 0
    }

    pub const fn allows_contains(self) -> bool {
        self.allows(FilterOp::Contains)
    }

    pub fn enable(&mut self, op: FilterOp) {
        self.bits |= Self::bit(op);
    }

    pub fn enable_all(&mut self, ops: &[FilterOp]) {
        for &op in ops {
            self.enable(op);
        }
    }

    const fn bit(op: FilterOp) -> u16 {
        1 << match op {
            FilterOp::Eq => 0,
            FilterOp::Ne => 1,
            FilterOp::In => 2,
            FilterOp::NotIn => 3,
            FilterOp::Gt => 4,
            FilterOp::Gte => 5,
            FilterOp::Lt => 6,
            FilterOp::Lte => 7,
            FilterOp::Between => 8,
            FilterOp::Prefix => 9,
            FilterOp::Contains => 10,
            FilterOp::IsNull => 11,
            FilterOp::IsNotNull => 12,
        }
    }
}

#[derive(Clone, Copy)]
pub struct ColumnRule<C> {
    pub(super) column: C,
    pub(super) create: bool,
    pub(super) update: bool,
    pub(super) search: bool,
    pub(super) search_match: SearchMatchMode,
    pub(super) filter: bool,
    pub(super) filter_ops: ColumnFilterOps,
    pub(super) indexed: bool,
    pub(super) sort: bool,
    pub(super) group: bool,
    pub(super) version: bool,
}

impl<C: ColumnTrait> ColumnRule<C> {
    pub fn new(column: C) -> Self {
        Self {
            column,
            create: false,
            update: false,
            search: false,
            search_match: SearchMatchMode::Contains,
            filter: false,
            filter_ops: ColumnFilterOps::empty(),
            indexed: false,
            sort: false,
            group: false,
            version: false,
        }
    }

    /// 乐观锁版本列，类型是 `i64`，建表时 `NOT NULL DEFAULT 0`，一个 store 至多一列，不能同时可写。
    /// `update` 只在版本仍是 `data` 里那个值时写入并把版本加一，不符时是 `ResourceError::version_conflict`；
    /// 版本从记录取，Resource 的 `version_field` 写这一列在记录里的字段名。
    pub fn lock_version(mut self) -> Self {
        self.version = true;
        self
    }

    pub fn writable(mut self) -> Self {
        self.create = true;
        self.update = true;
        self
    }

    pub fn create_only(mut self) -> Self {
        self.create = true;
        self.update = false;
        self
    }

    pub fn update_only(mut self) -> Self {
        self.create = false;
        self.update = true;
        self
    }

    pub fn indexed(mut self) -> Self {
        self.indexed = true;
        self
    }

    pub fn searchable(mut self) -> Self {
        self.search = true;
        self
    }

    pub fn searchable_prefix(mut self) -> Self {
        self.search = true;
        self.search_match = SearchMatchMode::Prefix;
        self
    }

    pub fn searchable_exact(mut self) -> Self {
        self.search = true;
        self.search_match = SearchMatchMode::Exact;
        self
    }

    /// 保持既有默认兼容：开启精确、列表、区间与空值筛选，不含前导通配 `Contains`。
    pub fn filterable(mut self) -> Self {
        self.filter = true;
        self.filter_ops.enable_all(&[
            FilterOp::Eq,
            FilterOp::In,
            FilterOp::Gt,
            FilterOp::Gte,
            FilterOp::Lt,
            FilterOp::Lte,
            FilterOp::Between,
            FilterOp::IsNull,
            FilterOp::IsNotNull,
        ]);
        self
    }

    pub fn filterable_exact(mut self) -> Self {
        self.filter = true;
        self.filter_ops = ColumnFilterOps::empty();
        self.filter_ops.enable_all(&[FilterOp::Eq, FilterOp::In]);
        self
    }

    pub fn filterable_range(mut self) -> Self {
        self.filter = true;
        self.filter_ops = ColumnFilterOps::empty();
        self.filter_ops.enable_all(&[
            FilterOp::Eq,
            FilterOp::In,
            FilterOp::Gt,
            FilterOp::Gte,
            FilterOp::Lt,
            FilterOp::Lte,
            FilterOp::Between,
        ]);
        self
    }

    pub fn filterable_prefix(mut self) -> Self {
        self.filter = true;
        self.filter_ops = ColumnFilterOps::empty();
        self.filter_ops
            .enable_all(&[FilterOp::Eq, FilterOp::In, FilterOp::Prefix]);
        self
    }

    pub fn filterable_contains(mut self) -> Self {
        self.filter = true;
        self.filter_ops.enable_all(&[
            FilterOp::Eq,
            FilterOp::In,
            FilterOp::Prefix,
            FilterOp::Contains,
        ]);
        self
    }

    pub fn filter_ops(mut self, ops: impl IntoIterator<Item = FilterOp>) -> Self {
        self.filter = true;
        for op in ops {
            self.filter_ops.enable(op);
        }
        self
    }

    pub fn sortable(mut self) -> Self {
        self.sort = true;
        self
    }

    pub fn groupable(mut self) -> Self {
        self.group = true;
        self
    }

    pub const fn allows_op(&self, op: FilterOp) -> bool {
        self.filter && self.filter_ops.allows(op)
    }

    pub const fn is_indexed(&self) -> bool {
        self.indexed
    }
}
