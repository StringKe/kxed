mod render;

pub use render::{render_create_index, render_create_table, ColumnCommentExt};

use kxed_core::database::validate_table_name;
use render::{validate_sql_expr, validate_ttl_interval};
use sea_orm::DbErr;

const DEFAULT_COLLATE: &str = "utf8mb4_unicode_ci";
const MAX_SHARD_BITS: u8 = 15;

/// `PARTITION BY RANGE` 单个分区的上界定义。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RangeBound {
    /// `VALUES LESS THAN (<expr>)`（如 `202602`、`1769904000000` 或 `UNIX_TIMESTAMP('2026-02-01 00:00:00')`）。
    LessThan(String),
    /// `VALUES LESS THAN MAXVALUE` 兜底分区（只能放在最后一个分区）。
    MaxValue,
}

/// `PARTITION BY RANGE` 分区条目声明。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RangePartition {
    /// 分区名称（须符合 SQL 标识符规范，如 `p_202601`、`p_max`）。
    pub name: String,
    /// 分区上界。
    pub bound: RangeBound,
}

impl RangePartition {
    /// 声明 `PARTITION <name> VALUES LESS THAN (<expr>)`。
    pub fn less_than(name: impl Into<String>, expr: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            bound: RangeBound::LessThan(expr.into()),
        }
    }

    /// 声明 `PARTITION <name> VALUES LESS THAN MAXVALUE`。
    pub fn max_value(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            bound: RangeBound::MaxValue,
        }
    }
}

/// TiDB 原生行级 TTL 配置（`/*T![ttl] TTL = `<column>` + INTERVAL <expire_interval> */`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TiDbTtl {
    /// 作为过期基准的时间列名称。
    pub column: String,
    /// 过期时间间隔（如 `"180 DAY"`、`"90 DAY"`、`"12 MONTH"`）。
    pub expire_interval: String,
    /// 是否默认启用后台 TTL 清理任务（默认 `true`，对应 `TTL_ENABLE = 'ON'`）。
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RangePartitionSpec {
    expr: String,
    partitions: Vec<RangePartition>,
}

/// TiDB Cloud / MySQL / SQLite / PostgreSQL 跨方言建表扩展选项。
/// 在 `SqlDialect::TiDb` 下生成完整 TiDB 建表尾缀；在 `MySql` 下仅保留标准 MySQL 选项；
/// 在 `Sqlite` / `Postgres` 下安全忽略专有选项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TiDbTableOptions {
    charset_utf8mb4: bool,
    collate: String,
    nonclustered_pk: bool,
    shard_row_id_bits: Option<u8>,
    pre_split_regions: Option<u8>,
    ttl: Option<TiDbTtl>,
    range_partition: Option<RangePartitionSpec>,
    table_comment: Option<String>,
}

impl Default for TiDbTableOptions {
    fn default() -> Self {
        Self::new()
    }
}

impl TiDbTableOptions {
    /// 创建默认选项：启用 `ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci`。
    pub fn new() -> Self {
        Self {
            charset_utf8mb4: true,
            collate: DEFAULT_COLLATE.to_owned(),
            nonclustered_pk: false,
            shard_row_id_bits: None,
            pre_split_regions: None,
            ttl: None,
            range_partition: None,
            table_comment: None,
        }
    }

    /// 显式开启 `ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci`（默认已开启）。
    #[must_use]
    pub fn with_charset_utf8mb4(mut self) -> Self {
        self.charset_utf8mb4 = true;
        self
    }

    /// 覆盖 `utf8mb4` 的排序规则（如 `utf8mb4_bin`）。
    #[must_use]
    pub fn with_collate(mut self, collate: impl Into<String>) -> Self {
        self.charset_utf8mb4 = true;
        self.collate = collate.into();
        self
    }

    /// 在 TiDB 下将主键声明为 `/*T![clustered_index] NONCLUSTERED */`，
    /// 配合 [`Self::with_shard_row_id_bits`] 打散单调递增雪花主键的 TiKV 写入热点。
    #[must_use]
    pub fn with_nonclustered_pk(mut self) -> Self {
        self.nonclustered_pk = true;
        self
    }

    /// 在 TiDB 下设置 `SHARD_ROW_ID_BITS = <bits>`（合法范围 `0..=15`），打散隐式 `_tidb_rowid` 写入热点。
    #[must_use]
    pub fn with_shard_row_id_bits(mut self, bits: u8) -> Self {
        self.shard_row_id_bits = Some(bits);
        self
    }

    /// 在 TiDB 下设置 `PRE_SPLIT_REGIONS = <bits>`（合法范围 `0..=15`，须 `<= SHARD_ROW_ID_BITS`），
    /// 建表时预切分 `2^bits` 个 Region 避免冷启动单 Region 热点。
    #[must_use]
    pub fn with_pre_split_regions(mut self, bits: u8) -> Self {
        self.pre_split_regions = Some(bits);
        self
    }

    /// 在 TiDB 下声明原生行级 TTL（`/*T![ttl] TTL = `<column>` + INTERVAL <expire_interval> */ /*T![ttl] TTL_ENABLE = 'ON' */`）。
    #[must_use]
    pub fn with_ttl(
        mut self,
        column: impl Into<String>,
        expire_interval: impl Into<String>,
    ) -> Self {
        self.ttl = Some(TiDbTtl {
            column: column.into(),
            expire_interval: expire_interval.into(),
            enabled: true,
        });
        self
    }

    /// 在 TiDB 下声明原生行级 TTL 并显式指定 `TTL_ENABLE` 开关。
    #[must_use]
    pub fn with_ttl_config(mut self, ttl: TiDbTtl) -> Self {
        self.ttl = Some(ttl);
        self
    }

    /// 在 TiDB / MySQL 下声明 `PARTITION BY RANGE (<expr>) (...)`。
    #[must_use]
    pub fn with_range_partition(
        mut self,
        expr: impl Into<String>,
        partitions: &[RangePartition],
    ) -> Self {
        self.range_partition = Some(RangePartitionSpec {
            expr: expr.into(),
            partitions: partitions.to_vec(),
        });
        self
    }

    /// 设置表注释（支持简体中文，在 MySQL / TiDB 写入 `COMMENT = '...'`，在 SQLite / PostgreSQL 自动忽略）。
    #[must_use]
    pub fn with_table_comment(mut self, comment: impl Into<String>) -> Self {
        self.table_comment = Some(comment.into());
        self
    }

    /// 校验全部参数合法性（即使在 SQLite 单测下也会先执行，确保配置错误在单测阶段即被拦截）。
    pub fn validate(&self) -> Result<(), DbErr> {
        if self.charset_utf8mb4 {
            validate_table_name(&self.collate)
                .map_err(|err| DbErr::Custom(format!("invalid TiDbTableOptions collate: {err}")))?;
        }
        if let Some(shard) = self.shard_row_id_bits {
            if shard > MAX_SHARD_BITS {
                return Err(DbErr::Custom(format!(
                    "SHARD_ROW_ID_BITS must be within 0..={MAX_SHARD_BITS}, got {shard}"
                )));
            }
        }
        if let Some(split) = self.pre_split_regions {
            if split > MAX_SHARD_BITS {
                return Err(DbErr::Custom(format!(
                    "PRE_SPLIT_REGIONS must be within 0..={MAX_SHARD_BITS}, got {split}"
                )));
            }
            if let Some(shard) = self.shard_row_id_bits {
                if split > shard {
                    return Err(DbErr::Custom(format!(
                        "PRE_SPLIT_REGIONS ({split}) must not exceed SHARD_ROW_ID_BITS ({shard})"
                    )));
                }
            }
        }
        if let Some(ttl) = &self.ttl {
            validate_table_name(&ttl.column)
                .map_err(|err| DbErr::Custom(format!("invalid TiDB TTL column: {err}")))?;
            validate_ttl_interval(&ttl.expire_interval)?;
        }
        if let Some(spec) = &self.range_partition {
            validate_sql_expr(&spec.expr, "range partition expr")?;
            if spec.partitions.is_empty() {
                return Err(DbErr::Custom(
                    "PARTITION BY RANGE requires at least one partition".to_owned(),
                ));
            }
            let mut seen = std::collections::HashSet::with_capacity(spec.partitions.len());
            for (idx, part) in spec.partitions.iter().enumerate() {
                validate_table_name(&part.name)
                    .map_err(|err| DbErr::Custom(format!("invalid range partition name: {err}")))?;
                if !seen.insert(part.name.to_ascii_lowercase()) {
                    return Err(DbErr::Custom(format!(
                        "duplicate range partition name {:?}",
                        part.name
                    )));
                }
                match &part.bound {
                    RangeBound::LessThan(expr) => {
                        validate_sql_expr(expr, "range partition bound")?;
                    }
                    RangeBound::MaxValue => {
                        if idx + 1 != spec.partitions.len() {
                            return Err(DbErr::Custom(
                                "MAXVALUE range partition must be the last partition".to_owned(),
                            ));
                        }
                    }
                }
            }
        }
        if let Some(comment) = &self.table_comment {
            if comment.contains('\0') {
                return Err(DbErr::Custom(
                    "table comment must not contain NUL bytes".to_owned(),
                ));
            }
        }
        Ok(())
    }
}
