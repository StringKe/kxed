use sea_orm::ColumnTrait;

/// 全局与单列搜索在 SQL 层的匹配模式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchMatchMode {
    #[default]
    Contains,
    Prefix,
    Exact,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FlatFilterOp {
    Eq,
    Ne,
    In,
    Gt,
    Gte,
    Lt,
    Lte,
    Prefix,
    Contains,
    IsNull,
    IsNotNull,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct ColumnFilterCaps {
    bits: u16,
}

impl ColumnFilterCaps {
    pub(super) const fn empty() -> Self {
        Self { bits: 0 }
    }

    pub(super) const fn allows(self, op: FlatFilterOp) -> bool {
        (self.bits & Self::bit(op)) != 0
    }

    pub(super) const fn allows_contains(self) -> bool {
        self.allows(FlatFilterOp::Contains)
    }

    pub(super) fn enable_all(&mut self, ops: &[FlatFilterOp]) {
        for &op in ops {
            self.bits |= Self::bit(op);
        }
    }

    const fn bit(op: FlatFilterOp) -> u16 {
        1 << match op {
            FlatFilterOp::Eq => 0,
            FlatFilterOp::Ne => 1,
            FlatFilterOp::In => 2,
            FlatFilterOp::Gt => 3,
            FlatFilterOp::Gte => 4,
            FlatFilterOp::Lt => 5,
            FlatFilterOp::Lte => 6,
            FlatFilterOp::Prefix => 7,
            FlatFilterOp::Contains => 8,
            FlatFilterOp::IsNull => 9,
            FlatFilterOp::IsNotNull => 10,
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
    pub(super) filter_caps: ColumnFilterCaps,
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
            filter_caps: ColumnFilterCaps::empty(),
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

    /// 开启精确、列表、区间与空值筛选，不含前导通配 `Contains`。
    pub fn filterable(mut self) -> Self {
        self.filter = true;
        self.filter_caps.enable_all(&[
            FlatFilterOp::Eq,
            FlatFilterOp::In,
            FlatFilterOp::Gt,
            FlatFilterOp::Gte,
            FlatFilterOp::Lt,
            FlatFilterOp::Lte,
            FlatFilterOp::IsNull,
            FlatFilterOp::IsNotNull,
        ]);
        self
    }

    pub fn filterable_exact(mut self) -> Self {
        self.filter = true;
        self.filter_caps = ColumnFilterCaps::empty();
        self.filter_caps
            .enable_all(&[FlatFilterOp::Eq, FlatFilterOp::In]);
        self
    }

    pub fn filterable_range(mut self) -> Self {
        self.filter = true;
        self.filter_caps = ColumnFilterCaps::empty();
        self.filter_caps.enable_all(&[
            FlatFilterOp::Eq,
            FlatFilterOp::In,
            FlatFilterOp::Gt,
            FlatFilterOp::Gte,
            FlatFilterOp::Lt,
            FlatFilterOp::Lte,
        ]);
        self
    }

    pub fn filterable_prefix(mut self) -> Self {
        self.filter = true;
        self.filter_caps = ColumnFilterCaps::empty();
        self.filter_caps
            .enable_all(&[FlatFilterOp::Eq, FlatFilterOp::In, FlatFilterOp::Prefix]);
        self
    }

    pub fn filterable_contains(mut self) -> Self {
        self.filter = true;
        self.filter_caps.enable_all(&[
            FlatFilterOp::Eq,
            FlatFilterOp::In,
            FlatFilterOp::Prefix,
            FlatFilterOp::Contains,
        ]);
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

    pub(super) const fn allows_op(&self, op: FlatFilterOp) -> bool {
        self.filter && self.filter_caps.allows(op)
    }

    pub const fn is_indexed(&self) -> bool {
        self.indexed
    }
}
