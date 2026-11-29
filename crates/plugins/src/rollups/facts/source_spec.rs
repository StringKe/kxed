//! 单类业务事实的来源表列映射与安全标识符校验。

use crate::rollups::error::RollupError;

/// 单类业务事实的来源表列映射声明。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactSourceSpec {
    pub table: String,
    pub id_column: String,
    pub updated_at_column: String,
    pub occurred_at_column: String,
    pub member_id_column: String,
    pub business_line: String,
    pub amount_column: Option<String>,
    pub currency_column: Option<String>,
    pub voided_column: Option<String>,
    pub count_index_hint: Option<String>,
    pub version: i32,
}

impl FactSourceSpec {
    pub fn new(
        table: impl Into<String>,
        business_line: impl Into<String>,
    ) -> Result<Self, RollupError> {
        let table = table.into();
        validate_sql_ident(&table, "table")?;
        Ok(Self {
            table,
            id_column: "id".to_owned(),
            updated_at_column: "updated_at".to_owned(),
            occurred_at_column: "occurred_at".to_owned(),
            member_id_column: "member_id".to_owned(),
            business_line: business_line.into(),
            amount_column: None,
            currency_column: None,
            voided_column: None,
            count_index_hint: None,
            version: 1,
        })
    }

    pub fn with_columns(
        mut self,
        id_column: impl Into<String>,
        updated_at_column: impl Into<String>,
        occurred_at_column: impl Into<String>,
        member_id_column: impl Into<String>,
    ) -> Result<Self, RollupError> {
        let id = id_column.into();
        let updated = updated_at_column.into();
        let occurred = occurred_at_column.into();
        let member = member_id_column.into();
        validate_sql_ident(&id, "id_column")?;
        validate_sql_ident(&updated, "updated_at_column")?;
        validate_sql_ident(&occurred, "occurred_at_column")?;
        validate_sql_ident(&member, "member_id_column")?;
        self.id_column = id;
        self.updated_at_column = updated;
        self.occurred_at_column = occurred;
        self.member_id_column = member;
        Ok(self)
    }

    pub fn with_amount_column(mut self, column: impl Into<String>) -> Result<Self, RollupError> {
        let column = column.into();
        validate_sql_ident(&column, "amount_column")?;
        self.amount_column = Some(column);
        Ok(self)
    }

    pub fn with_currency_column(mut self, column: impl Into<String>) -> Result<Self, RollupError> {
        let column = column.into();
        validate_sql_ident(&column, "currency_column")?;
        self.currency_column = Some(column);
        Ok(self)
    }

    pub fn with_voided_column(mut self, column: impl Into<String>) -> Result<Self, RollupError> {
        let column = column.into();
        validate_sql_ident(&column, "voided_column")?;
        self.voided_column = Some(column);
        Ok(self)
    }

    pub fn with_count_index_hint(mut self, index: impl Into<String>) -> Result<Self, RollupError> {
        let index = index.into();
        validate_sql_ident(&index, "count_index_hint")?;
        self.count_index_hint = Some(index);
        Ok(self)
    }

    #[must_use]
    pub fn with_version(mut self, version: i32) -> Self {
        self.version = version;
        self
    }
}

pub(super) fn validate_sql_ident(name: &str, field: &str) -> Result<(), RollupError> {
    if name.is_empty()
        || name.len() > 64
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return Err(RollupError::invalid(format!(
            "invalid SQL identifier for {field}: `{name}`"
        )));
    }
    Ok(())
}
