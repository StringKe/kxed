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
        }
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
