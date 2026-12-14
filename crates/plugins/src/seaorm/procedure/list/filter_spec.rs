//! `ListSpec` 索引安全筛选列声明与操作白名单，全部支持 `const` 构造与编译期校验。

use kxed_runtime::procedure::FilterOp;

/// 单列筛选语义分类，决定默认开放的操作符集合与日期/前缀下推行为。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterSpecKind {
    Exact,
    Range,
    DateRange,
    Prefix,
    Contains,
    Custom,
}

/// 单列筛选白名单与索引安全属性，由 `ListSpec::filter_specs` 声明。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilterColumnSpec {
    pub column: &'static str,
    pub kind: FilterSpecKind,
    pub indexed: bool,
    pub allow_ne: bool,
    pub allow_null: bool,
    pub allow_in: bool,
    pub allow_or: bool,
}

impl FilterColumnSpec {
    pub const fn exact(column: &'static str) -> Self {
        Self::new(column, FilterSpecKind::Exact)
    }

    pub const fn range(column: &'static str) -> Self {
        Self::new(column, FilterSpecKind::Range)
    }

    pub const fn date_range(column: &'static str) -> Self {
        Self::new(column, FilterSpecKind::DateRange)
    }

    pub const fn prefix(column: &'static str) -> Self {
        Self::new(column, FilterSpecKind::Prefix)
    }

    pub const fn contains(column: &'static str) -> Self {
        Self::new(column, FilterSpecKind::Contains)
    }

    pub const fn custom(column: &'static str) -> Self {
        Self::new(column, FilterSpecKind::Custom)
    }

    const fn new(column: &'static str, kind: FilterSpecKind) -> Self {
        Self {
            column,
            kind,
            indexed: false,
            allow_ne: false,
            allow_null: false,
            allow_in: true,
            allow_or: true,
        }
    }

    pub const fn indexed(mut self) -> Self {
        self.indexed = true;
        self
    }

    pub const fn allow_ne(mut self) -> Self {
        self.allow_ne = true;
        self
    }

    pub const fn allow_null(mut self) -> Self {
        self.allow_null = true;
        self
    }

    pub const fn without_in(mut self) -> Self {
        self.allow_in = false;
        self
    }

    pub const fn without_or(mut self) -> Self {
        self.allow_or = false;
        self
    }

    pub const fn is_indexed(&self) -> bool {
        self.indexed
    }

    pub const fn allows_contains(&self) -> bool {
        matches!(self.kind, FilterSpecKind::Contains)
    }

    pub const fn allows_op(&self, op: FilterOp) -> bool {
        match op {
            FilterOp::Eq => true,
            FilterOp::In => self.allow_in,
            FilterOp::Ne => self.allow_ne,
            FilterOp::NotIn => self.allow_ne && self.allow_in,
            FilterOp::IsNull | FilterOp::IsNotNull => self.allow_null,
            FilterOp::Gt | FilterOp::Gte | FilterOp::Lt | FilterOp::Lte | FilterOp::Between => {
                matches!(
                    self.kind,
                    FilterSpecKind::Range | FilterSpecKind::DateRange | FilterSpecKind::Custom
                )
            }
            FilterOp::Prefix => matches!(
                self.kind,
                FilterSpecKind::Prefix | FilterSpecKind::Contains | FilterSpecKind::Custom
            ),
            FilterOp::Contains => self.allows_contains(),
        }
    }
}

pub(super) const fn str_eq(left: &str, right: &str) -> bool {
    let left = left.as_bytes();
    let right = right.as_bytes();
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    while index < left.len() {
        if left[index] != right[index] {
            return false;
        }
        index += 1;
    }
    true
}

pub(super) const fn find_spec<'a>(
    specs: &'a [FilterColumnSpec],
    column: &str,
) -> Option<&'a FilterColumnSpec> {
    let mut index = 0;
    while index < specs.len() {
        if str_eq(specs[index].column, column) {
            return Some(&specs[index]);
        }
        index += 1;
    }
    None
}
