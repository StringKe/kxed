use sea_orm::ColumnTrait;

#[derive(Clone, Copy)]
pub struct ColumnRule<C> {
    pub(super) column: C,
    pub(super) create: bool,
    pub(super) update: bool,
    pub(super) search: bool,
    pub(super) filter: bool,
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
            filter: false,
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

    pub fn searchable(mut self) -> Self {
        self.search = true;
        self
    }

    pub fn filterable(mut self) -> Self {
        self.filter = true;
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
}
