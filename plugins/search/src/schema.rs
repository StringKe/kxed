use kxed_plugin_seaorm::audit::Audited;
use kxed_plugin_seaorm::sea_orm::{EntityTrait, IdenStatic, Iterable, PrimaryKeyToColumn};

/// 一个索引的字段合同。字段名同时是文档 JSON 的键与业务表的列名，
/// 数据库引擎据此直接查表，外部引擎据此建 mapping。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexSchema {
    index: String,
    table: String,
    key: String,
    soft_delete: Option<String>,
    searchable: Vec<String>,
    filterable: Vec<String>,
    sortable: Vec<String>,
    aggregatable: Vec<String>,
    types: Vec<(String, FieldType)>,
}

/// 外部引擎建表与建 mapping 使用的字段类型；数据库引擎直接读业务表，不需要声明。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FieldType {
    Text,
    Int,
    Float,
    Bool,
    /// 文档中为 RFC 3339 文本。
    Timestamp,
}

impl IndexSchema {
    pub fn new(index: impl Into<String>, table: impl Into<String>, key: impl Into<String>) -> Self {
        Self {
            index: index.into(),
            table: table.into(),
            key: key.into(),
            soft_delete: None,
            searchable: Vec::new(),
            filterable: Vec::new(),
            sortable: Vec::new(),
            aggregatable: Vec::new(),
            types: Vec::new(),
        }
    }

    pub fn types<I, S>(mut self, fields: I) -> Self
    where
        I: IntoIterator<Item = (S, FieldType)>,
        S: Into<String>,
    {
        self.types = fields
            .into_iter()
            .map(|(field, kind)| (field.into(), kind))
            .collect();
        self
    }

    pub fn field_type(&self, field: &str) -> Option<FieldType> {
        self.types
            .iter()
            .find(|(known, _)| known == field)
            .map(|(_, kind)| *kind)
    }

    /// 表名与主键列取自实体；复合主键只取第一列，回表时再按 `Unsupported` 拒绝。
    pub fn of<E: EntityTrait>(index: impl Into<String>) -> Self {
        let key = E::PrimaryKey::iter()
            .next()
            .map(|key| key.into_column().as_str())
            .unwrap_or_default();
        Self::new(index, E::default().table_name(), key)
    }

    /// 审计实体的 `deleted_at` 非空即视为不存在，数据库引擎查询时同样排除。
    pub fn audited<E: Audited>(index: impl Into<String>) -> Self {
        let mut schema = Self::of::<E>(index);
        schema.soft_delete = Some(E::COLUMNS.deleted_at.as_str().to_owned());
        schema
    }

    /// 同一字段合同指向另一个物理索引，重建时写入新索引。
    pub fn with_index(mut self, index: impl Into<String>) -> Self {
        self.index = index.into();
        self
    }

    pub fn searchable<I, S>(mut self, fields: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.searchable = fields.into_iter().map(Into::into).collect();
        self
    }

    pub fn filterable<I, S>(mut self, fields: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.filterable = fields.into_iter().map(Into::into).collect();
        self
    }

    pub fn sortable<I, S>(mut self, fields: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.sortable = fields.into_iter().map(Into::into).collect();
        self
    }

    /// 可作分析维度（含时间分桶）与聚合指标的字段。
    pub fn aggregatable<I, S>(mut self, fields: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.aggregatable = fields.into_iter().map(Into::into).collect();
        self
    }

    pub fn index(&self) -> &str {
        &self.index
    }

    pub fn table(&self) -> &str {
        &self.table
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn soft_delete_column(&self) -> Option<&str> {
        self.soft_delete.as_deref()
    }

    pub fn searchable_fields(&self) -> &[String] {
        &self.searchable
    }

    pub fn filterable_fields(&self) -> &[String] {
        &self.filterable
    }

    pub fn sortable_fields(&self) -> &[String] {
        &self.sortable
    }

    pub fn is_filterable(&self, field: &str) -> bool {
        self.filterable.iter().any(|known| known == field)
    }

    pub fn is_sortable(&self, field: &str) -> bool {
        self.sortable.iter().any(|known| known == field)
    }

    pub fn aggregatable_fields(&self) -> &[String] {
        &self.aggregatable
    }

    pub fn is_aggregatable(&self, field: &str) -> bool {
        self.aggregatable.iter().any(|known| known == field)
    }
}
