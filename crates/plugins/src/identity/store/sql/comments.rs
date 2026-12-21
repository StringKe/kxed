//! `users` 与 `user_identities` 在 MySQL / TiDB 上的表、列与索引中文注释补齐入口。

use super::comments_core_more::{ensure_credentials_comments, ensure_sessions_comments};
use super::comments_optional::ensure_optional_comments;
use super::ddl::IdentitySchemaOptions;
use crate::identity::store::IdentityTables;
use crate::seaorm::sql::comments::{self, CommentedColumn, CommentedIndex, TableComments};
use crate::seaorm::SqlDialect;
use sea_orm::{ConnectionTrait, DbErr};

pub(super) fn col(name: &'static str, def: &str, comment: &'static str) -> CommentedColumn {
    CommentedColumn {
        name,
        definition: def.to_owned(),
        comment,
    }
}

pub(super) fn idx(
    name: String,
    unique: bool,
    columns: &'static str,
    comment: &'static str,
) -> CommentedIndex {
    CommentedIndex {
        name,
        unique,
        columns,
        comment,
    }
}

pub(super) fn audit_commented_columns() -> Vec<CommentedColumn> {
    vec![
        col("created_at", "DATETIME(6) NOT NULL", "创建时间（UTC）"),
        col(
            "created_by_id",
            "BIGINT NULL",
            "创建人主体 ID，系统任务为空",
        ),
        col(
            "created_by_type",
            "VARCHAR(32) NULL",
            "创建人主体类型（employee/end_user/app）",
        ),
        col("updated_at", "DATETIME(6) NOT NULL", "更新时间（UTC）"),
        col(
            "updated_by_id",
            "BIGINT NULL",
            "最后更新人主体 ID，系统任务为空",
        ),
        col(
            "updated_by_type",
            "VARCHAR(32) NULL",
            "最后更新人主体类型（employee/end_user/app）",
        ),
        col(
            "deleted_at",
            "DATETIME(6) NULL",
            "软删除时间（UTC），为空表示未删除",
        ),
        col(
            "deleted_by_id",
            "BIGINT NULL",
            "删除人主体 ID，系统任务为空",
        ),
        col(
            "deleted_by_type",
            "VARCHAR(32) NULL",
            "删除人主体类型（employee/end_user/app）",
        ),
    ]
}

/// 为已存在的 MySQL / TiDB 身份底座表幂等补齐表、列与索引中文注释；其余方言直接返回。
pub(super) async fn ensure_comments(
    conn: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &IdentityTables,
    opts: &IdentitySchemaOptions,
) -> Result<(), DbErr> {
    if !dialect.is_mysql_family() {
        return Ok(());
    }
    ensure_users_comments(conn, dialect, tables).await?;
    ensure_identities_comments(conn, dialect, tables).await?;
    ensure_credentials_comments(conn, dialect, tables).await?;
    ensure_sessions_comments(conn, dialect, tables).await?;
    ensure_optional_comments(conn, dialect, tables, opts).await
}

async fn ensure_users_comments(
    conn: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &IdentityTables,
) -> Result<(), DbErr> {
    let mut columns = vec![
        col("id", "BIGINT NOT NULL", "雪花主键，主体全局唯一 ID"),
        col(
            "realm_id",
            "VARCHAR(64) NOT NULL",
            "身份域标识，隔离不同业务域的账号空间",
        ),
        col(
            "public_id",
            "VARCHAR(64) NOT NULL",
            "面向外部展示的公开用户编号，域内唯一",
        ),
        col(
            "kind",
            "VARCHAR(16) NOT NULL",
            "主体类型（guest/member/staff/service）",
        ),
        col(
            "status",
            "VARCHAR(16) NOT NULL",
            "主体生命周期状态（active/suspended/banned/erased/deleted/merged）",
        ),
        col(
            "status_reason",
            "VARCHAR(255) NULL",
            "封禁、停用或删除原因说明",
        ),
        col(
            "merged_into_user_id",
            "BIGINT NULL",
            "账号合并后的目标主体 ID，未合并为空",
        ),
        col(
            "security_stamp",
            "VARCHAR(64) NOT NULL",
            "安全戳，敏感变更后轮换以立即失效旧会话与令牌",
        ),
        col(
            "revoked_before_at",
            "DATETIME(6) NULL",
            "应急撤权时间水位（UTC），早于该时刻签发的会话全部失效",
        ),
        col(
            "preferred_locale",
            "VARCHAR(32) NULL",
            "用户偏好语言标签（BCP 47）",
        ),
        col("timezone", "VARCHAR(64) NULL", "用户偏好 IANA 时区名称"),
        col(
            "erased_at",
            "DATETIME(6) NULL",
            "匿名化注销完成时间（UTC），用于冷静期计算",
        ),
        col(
            "lock_version",
            "BIGINT NOT NULL DEFAULT 0",
            "乐观锁版本号，每次更新递增",
        ),
    ];
    columns.extend(audit_commented_columns());
    let spec = TableComments {
        table: &tables.users,
        comment: "统一身份主体核心表：每个自然人、游客、员工或服务账号一行，不含登录标识与凭据机密",
        columns,
        indexes: vec![
            idx(
                tables.uk_users_realm_public_id(),
                true,
                "realm_id, public_id",
                "同一身份域内公开用户编号唯一",
            ),
            idx(
                tables.idx_users_realm_status_created(),
                false,
                "realm_id, status, created_at",
                "按身份域、状态与创建时间分页查询主体",
            ),
        ],
    };
    comments::ensure(conn, dialect, &spec).await
}

async fn ensure_identities_comments(
    conn: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &IdentityTables,
) -> Result<(), DbErr> {
    let mut columns = vec![
        col("id", "BIGINT NOT NULL", "雪花主键，识别标识记录 ID"),
        col(
            "user_id",
            "BIGINT NOT NULL",
            "归属主体 ID，逻辑关联 users.id",
        ),
        col(
            "scope_key",
            "VARCHAR(128) NOT NULL",
            "唯一性作用域键，支持跨域共享或单域隔离",
        ),
        col(
            "identity_type",
            "VARCHAR(32) NOT NULL",
            "标识类型（phone/email/username/employee_no/google/oidc 等）",
        ),
        col(
            "identifier_key",
            "VARCHAR(255) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin NULL",
            "规范化查重键，按字节序精确比较，解绑或注销后置空释放唯一锁",
        ),
        col(
            "identifier_raw",
            "VARCHAR(255) NULL",
            "原始展示标识，注销匿名化后置空",
        ),
        col(
            "erased_hash",
            "CHAR(64) CHARACTER SET ascii COLLATE ascii_bin NULL",
            "注销后保留的盲索引哈希，用于隐私合规反查",
        ),
        col(
            "erased_lock_hash",
            "CHAR(64) CHARACTER SET ascii COLLATE ascii_bin NULL",
            "冷静期或永久退役排他盲索引锁，释放后置空",
        ),
        col(
            "is_primary",
            "TINYINT(1) NOT NULL DEFAULT 0",
            "是否为主展示标识，1 是 0 否",
        ),
        col(
            "verified_at",
            "DATETIME(6) NULL",
            "标识核验通过时间（UTC），为空表示未核验",
        ),
        col(
            "verified_source",
            "VARCHAR(64) NULL",
            "核验来源（sms/email/oauth/admin 等）",
        ),
        col(
            "status",
            "VARCHAR(16) NOT NULL",
            "标识状态（active/unbound/erased）",
        ),
        col(
            "unbound_at",
            "DATETIME(6) NULL",
            "解绑或换绑失效时间（UTC）",
        ),
        col(
            "active_slot_key",
            "VARCHAR(128) CHARACTER SET ascii COLLATE ascii_bin NULL",
            "单绑生效槽位锁键（user_id:identity_type），失效后置空",
        ),
        col("meta_json", "TEXT NULL", "扩展非机密元数据 JSON"),
    ];
    columns.extend(audit_commented_columns());
    let spec = TableComments {
        table: &tables.user_identities,
        comment:
            "用户识别标识表：记录手机号、邮箱、用户名、工号与外部 OAuth 绑定关系，不含凭据机密",
        columns,
        indexes: vec![
            idx(
                tables.uk_uid_scope_type_key(),
                true,
                "scope_key, identity_type, identifier_key",
                "同一作用域与类型下规范化标识唯一锁",
            ),
            idx(
                tables.uk_uid_scope_type_erased_lock(),
                true,
                "scope_key, identity_type, erased_lock_hash",
                "同一作用域与类型下注销冷静期或永久退役唯一锁",
            ),
            idx(
                tables.uk_uid_active_slot(),
                true,
                "active_slot_key",
                "单绑策略下同主体同类型仅允许一条生效标识",
            ),
            idx(
                tables.idx_uid_scope_type_erased(),
                false,
                "scope_key, identity_type, erased_hash",
                "按作用域、类型与盲索引哈希反查已注销历史标识",
            ),
            idx(
                tables.idx_uid_user_status(),
                false,
                "user_id, status",
                "按主体与状态查询其绑定的全部识别标识",
            ),
        ],
    };
    comments::ensure(conn, dialect, &spec).await
}
