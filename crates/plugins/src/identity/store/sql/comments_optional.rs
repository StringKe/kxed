//! 五张可选扩展表在 MySQL / TiDB 上的中文表、列与索引注释补齐。

use super::comments::{audit_commented_columns, col, idx};
use super::ddl::IdentitySchemaOptions;
use crate::identity::store::IdentityTables;
use crate::seaorm::sql::comments::{self, TableComments};
use crate::seaorm::SqlDialect;
use sea_orm::{ConnectionTrait, DbErr};

pub(super) async fn ensure_optional_comments(
    conn: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &IdentityTables,
    opts: &IdentitySchemaOptions,
) -> Result<(), DbErr> {
    if opts.enable_auth_events_table {
        ensure_auth_events_comments(conn, dialect, tables).await?;
    }
    if opts.enable_merges_table {
        ensure_merges_comments(conn, dialect, tables).await?;
    }
    if opts.enable_tenancy_tables {
        ensure_tenants_comments(conn, dialect, tables).await?;
        ensure_memberships_comments(conn, dialect, tables).await?;
        ensure_invitations_comments(conn, dialect, tables).await?;
    }
    Ok(())
}

async fn ensure_auth_events_comments(
    conn: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &IdentityTables,
) -> Result<(), DbErr> {
    let spec = TableComments {
        table: &tables.user_auth_events,
        comment: "不可变认证安全审计流水表：记录登录、登出、改密与风控拦截事件，只追加不修改",
        columns: vec![
            col("id", "BIGINT NOT NULL", "雪花主键，安全事件流水 ID"),
            col("realm_id", "VARCHAR(64) NOT NULL", "事件所属身份域标识"),
            col("user_id", "BIGINT NULL", "关联主体 ID，未命中账号时为空"),
            col(
                "session_id",
                "BIGINT NULL",
                "关联会话 ID，无会话上下文时为空",
            ),
            col("event_type", "VARCHAR(64) NOT NULL", "安全事件类型码"),
            col("identity_type", "VARCHAR(32) NULL", "涉及的识别标识类型"),
            col("identifier_masked", "VARCHAR(255) NULL", "脱敏后的展示标识"),
            col(
                "failure_reason",
                "VARCHAR(128) NULL",
                "认证失败或拦截原因码",
            ),
            col("client_ip", "VARCHAR(64) NULL", "请求来源客户端 IP"),
            col("user_agent", "VARCHAR(512) NULL", "客户端 User-Agent 摘要"),
            col("device_fp", "VARCHAR(128) NULL", "客户端设备指纹"),
            col(
                "occurred_at",
                "DATETIME(6) NOT NULL",
                "事件业务发生时间（UTC），TiDB 下可作为 TTL 基准列",
            ),
            col("created_at", "DATETIME(6) NOT NULL", "流水落库时间（UTC）"),
        ],
        indexes: vec![
            idx(
                tables.idx_uae_realm_occurred(),
                false,
                "realm_id, occurred_at",
                "按身份域与发生时间检索认证安全流水",
            ),
            idx(
                tables.idx_uae_user_occurred(),
                false,
                "user_id, occurred_at",
                "按主体与发生时间倒序查询近期安全活动",
            ),
        ],
    };
    comments::ensure(conn, dialect, &spec).await
}

async fn ensure_merges_comments(
    conn: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &IdentityTables,
) -> Result<(), DbErr> {
    let spec = TableComments {
        table: &tables.user_merges,
        comment: "受控账号合并裁决表：记录源主体向目标主体的一次性合并证据，防重复合并与成环",
        columns: vec![
            col("id", "BIGINT NOT NULL", "雪花主键，账号合并裁决记录 ID"),
            col("realm_id", "VARCHAR(64) NOT NULL", "所属身份域标识"),
            col(
                "from_user_id",
                "BIGINT NOT NULL",
                "被合并的源主体 ID，全局至多合并一次",
            ),
            col(
                "to_user_id",
                "BIGINT NOT NULL",
                "承接身份与业务数据的目标主体 ID",
            ),
            col("evidence_type", "VARCHAR(64) NOT NULL", "合并核验证据类型"),
            col("reason", "VARCHAR(255) NOT NULL", "合并原因说明"),
            col(
                "merged_at",
                "DATETIME(6) NOT NULL",
                "合并裁决生效时间（UTC）",
            ),
            col("created_by_id", "BIGINT NULL", "执行合并的操作人主体 ID"),
            col(
                "created_by_type",
                "VARCHAR(32) NULL",
                "执行合并的操作人主体类型",
            ),
        ],
        indexes: vec![
            idx(
                tables.uk_um_from_user(),
                true,
                "from_user_id",
                "同一源主体至多被合并一次",
            ),
            idx(
                tables.idx_um_to_user(),
                false,
                "to_user_id",
                "按目标主体反查历史并入来源",
            ),
        ],
    };
    comments::ensure(conn, dialect, &spec).await
}

async fn ensure_tenants_comments(
    conn: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &IdentityTables,
) -> Result<(), DbErr> {
    let mut columns = vec![
        col("id", "VARCHAR(128) NOT NULL", "租户唯一标识 ID"),
        col("realm_id", "VARCHAR(64) NOT NULL", "租户所属身份域标识"),
        col("name", "VARCHAR(255) NOT NULL", "租户展示名称"),
        col(
            "status",
            "VARCHAR(16) NOT NULL",
            "租户状态（active/suspended）",
        ),
        col(
            "status_reason",
            "VARCHAR(255) NULL",
            "租户停用或状态变更原因",
        ),
        col(
            "lock_version",
            "BIGINT NOT NULL DEFAULT 0",
            "乐观锁版本号，每次更新递增",
        ),
    ];
    columns.extend(audit_commented_columns());
    let spec = TableComments {
        table: &tables.tenants,
        comment: "多租户组织表：记录租户基本信息、启停状态与乐观锁版本",
        columns,
        indexes: vec![idx(
            tables.idx_tenants_realm_status(),
            false,
            "realm_id, status",
            "按身份域与状态筛选租户列表",
        )],
    };
    comments::ensure(conn, dialect, &spec).await
}

async fn ensure_memberships_comments(
    conn: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &IdentityTables,
) -> Result<(), DbErr> {
    let mut columns = vec![
        col("id", "BIGINT NOT NULL", "雪花主键，租户成员关系 ID"),
        col(
            "tenant_id",
            "VARCHAR(128) NOT NULL",
            "所属租户 ID，逻辑关联 tenants.id",
        ),
        col(
            "user_id",
            "BIGINT NOT NULL",
            "成员主体 ID，逻辑关联 users.id",
        ),
        col("role", "VARCHAR(64) NOT NULL", "成员在租户内的角色名称"),
        col(
            "status",
            "VARCHAR(16) NOT NULL",
            "成员状态（active/removed）",
        ),
        col(
            "active_membership_key",
            "VARCHAR(191) CHARACTER SET ascii COLLATE ascii_bin NULL",
            "活跃成员唯一锁键（tenant_id:user_id），移出后置空支持重新加入",
        ),
    ];
    columns.extend(audit_commented_columns());
    let spec = TableComments {
        table: &tables.memberships,
        comment:
            "租户成员关系表：记录主体在租户中的角色，经 active_membership_key 保障软删安全唯一",
        columns,
        indexes: vec![
            idx(
                tables.uk_memberships_active(),
                true,
                "active_membership_key",
                "同一租户下同一主体同时仅允许一条活跃成员关系",
            ),
            idx(
                tables.idx_memberships_tenant_role(),
                false,
                "tenant_id, role, status",
                "按租户与角色统计或检索活跃管理员与成员",
            ),
            idx(
                tables.idx_memberships_user(),
                false,
                "user_id, status",
                "按主体查询其所属的全部活跃租户",
            ),
        ],
    };
    comments::ensure(conn, dialect, &spec).await
}

async fn ensure_invitations_comments(
    conn: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &IdentityTables,
) -> Result<(), DbErr> {
    let mut columns = vec![
        col("id", "BIGINT NOT NULL", "雪花主键，租户邀请记录 ID"),
        col(
            "tenant_id",
            "VARCHAR(128) NOT NULL",
            "目标租户 ID，逻辑关联 tenants.id",
        ),
        col("realm_id", "VARCHAR(64) NOT NULL", "所属身份域标识"),
        col(
            "identity_type",
            "VARCHAR(32) NOT NULL",
            "受邀人识别标识类型",
        ),
        col(
            "identifier_key",
            "VARCHAR(255) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin NOT NULL",
            "受邀人规范化识别标识键",
        ),
        col("role", "VARCHAR(64) NOT NULL", "接受邀请后授予的租户角色"),
        col(
            "token_hash",
            "CHAR(64) CHARACTER SET ascii COLLATE ascii_bin NOT NULL",
            "一次性邀请令牌 SHA-256 哈希，全局唯一",
        ),
        col(
            "status",
            "VARCHAR(16) NOT NULL",
            "邀请状态（pending/accepted/revoked/expired）",
        ),
        col("expires_at", "DATETIME(6) NOT NULL", "邀请失效时间（UTC）"),
        col(
            "accepted_by_user_id",
            "BIGINT NULL",
            "实际接受邀请的主体 ID",
        ),
        col("accepted_at", "DATETIME(6) NULL", "邀请被接受时间（UTC）"),
    ];
    columns.extend(audit_commented_columns());
    let spec = TableComments {
        table: &tables.tenant_invitations,
        comment: "租户一次性邀请表：存储高熵邀请令牌哈希，支持接受、吊销与过期追踪",
        columns,
        indexes: vec![
            idx(
                tables.uk_tinv_token_hash(),
                true,
                "token_hash",
                "邀请令牌哈希全局唯一，校验时按它 O(1) 查找",
            ),
            idx(
                tables.idx_tinv_tenant_status(),
                false,
                "tenant_id, status, expires_at",
                "按租户、状态与过期时间检索邀请记录",
            ),
        ],
    };
    comments::ensure(conn, dialect, &spec).await
}
