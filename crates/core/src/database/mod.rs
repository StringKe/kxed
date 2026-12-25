//! 数据库通用契约：SQL 表名校验基座、全局存储默认表前缀，以及启用 `sea-orm` 特性时的错误分类与库身份识别。

mod storage_defaults;
mod table_name;

pub use storage_defaults::AppStorageDefaults;
pub use table_name::{
    MAX_TABLE_NAME_LEN, TableNameError, derived_index_name, prefixed_table_name,
    validate_distinct_table_names, validate_table_name, validate_table_prefix,
};

#[cfg(feature = "sea-orm")]
pub use crate::handler::database::*;
