//! `user_credentials` 与 `user_sessions` 在 MySQL / TiDB 上的表、列与索引中文注释补齐。

use super::comments::{audit_commented_columns, col, idx};
use crate::identity::store::IdentityTables;
use crate::seaorm::sql::comments::{self, TableComments};
use crate::seaorm::SqlDialect;
use sea_orm::{ConnectionTrait, DbErr};

pub(super) async fn ensure_credentials_comments(
    conn: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &IdentityTables,
) -> Result<(), DbErr> {
    let mut columns = vec![
        col("id", "BIGINT NOT NULL", "雪花主键，认证凭据 ID"),
        col(
            "user_id",
            "BIGINT NOT NULL",
            "归属主体 ID，逻辑关联 users.id",
        ),
        col(
            "credential_type",
            "VARCHAR(32) NOT NULL",
            "凭据类型（password/totp/passkey/withdrawal_pin/recovery_code/api_key）",
        ),
        col("label", "VARCHAR(128) NULL", "用户自定义凭据备注名称"),
        col(
            "key_prefix",
            "VARCHAR(32) NULL",
            "API Key 可见前缀，便于后台识别展示",
        ),
        col(
            "secret_hash",
            "TEXT NULL",
            "不可逆慢哈希或加盐摘要（密码、PIN、恢复码、API Key）",
        ),
        col(
            "secret_enc",
            "TEXT NULL",
            "应用密钥环加密密文（如 TOTP 种子）",
        ),
        col(
            "public_data_json",
            "TEXT NULL",
            "非机密公开元数据 JSON（Passkey 公钥、API Key 权限、TOTP 步长）",
        ),
        col(
            "status",
            "VARCHAR(16) NOT NULL",
            "凭据状态（pending/active/consumed/revoked）",
        ),
        col(
            "is_must_rotate",
            "TINYINT(1) NOT NULL DEFAULT 0",
            "是否强制下次登录轮换凭据，1 是 0 否",
        ),
        col(
            "active_singleton_key",
            "VARCHAR(128) CHARACTER SET ascii COLLATE ascii_bin NULL",
            "单实例凭据生效唯一锁键（user_id:credential_type），失效后置空",
        ),
        col(
            "lookup_hash",
            "CHAR(64) CHARACTER SET ascii COLLATE ascii_bin NULL",
            "仅 api_key 与 passkey 使用的 O(1) 反查摘要，其余类型恒为空",
        ),
        col(
            "last_used_at",
            "DATETIME(6) NULL",
            "最近一次验证使用时间（UTC）",
        ),
        col(
            "expires_at",
            "DATETIME(6) NULL",
            "凭据过期时间（UTC），为空表示永不过期",
        ),
        col("revoked_at", "DATETIME(6) NULL", "凭据吊销时间（UTC）"),
    ];
    columns.extend(audit_commented_columns());
    let spec = TableComments {
        table: &tables.user_credentials,
        comment:
            "用户认证凭据表：存放密码哈希、TOTP 密文、Passkey 公钥、提现密码、恢复码与 API Key",
        columns,
        indexes: vec![
            idx(
                tables.uk_ucred_singleton(),
                true,
                "active_singleton_key",
                "单实例凭据（密码/TOTP/提现密码）每主体仅允许一条生效",
            ),
            idx(
                tables.uk_ucred_lookup(),
                true,
                "credential_type, lookup_hash",
                "按凭据类型与反查摘要唯一查找 API Key 或 Passkey",
            ),
            idx(
                tables.idx_ucred_user_type_status(),
                false,
                "user_id, credential_type, status",
                "按主体、凭据类型与状态查询凭据列表",
            ),
        ],
    };
    comments::ensure(conn, dialect, &spec).await
}

pub(super) async fn ensure_sessions_comments(
    conn: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &IdentityTables,
) -> Result<(), DbErr> {
    let columns = vec![
        col("id", "BIGINT NOT NULL", "雪花主键，在线会话 ID"),
        col(
            "user_id",
            "BIGINT NOT NULL",
            "归属主体 ID，逻辑关联 users.id",
        ),
        col("realm_id", "VARCHAR(64) NOT NULL", "会话所属身份域标识"),
        col(
            "session_kind",
            "VARCHAR(16) NOT NULL",
            "会话类型（web/app_device/refresh）",
        ),
        col(
            "token_hash",
            "CHAR(64) CHARACTER SET ascii COLLATE ascii_bin NOT NULL",
            "会话令牌 SHA-256 十六进制哈希，全局唯一",
        ),
        col(
            "device_id",
            "VARCHAR(128) CHARACTER SET ascii COLLATE ascii_bin NULL",
            "客户端设备唯一标识",
        ),
        col("device_name", "VARCHAR(255) NULL", "设备展示名称或终端型号"),
        col(
            "impersonator_user_id",
            "BIGINT NULL",
            "模拟登录场景下的真实操作人主体 ID，正常登录为空",
        ),
        col("tenant_id", "VARCHAR(128) NULL", "当前激活的租户 ID"),
        col("amr_json", "TEXT NOT NULL", "已完成认证方式列表 JSON"),
        col(
            "active_single_device_key",
            "VARCHAR(160) CHARACTER SET ascii COLLATE ascii_bin NULL",
            "单设备互斥生效锁键（realm_id:session_kind:user_id），吊销后置空",
        ),
        col("last_seen_ip", "VARCHAR(64) NULL", "最近活跃客户端 IP 地址"),
        col(
            "last_seen_at",
            "DATETIME(6) NOT NULL",
            "最近一次活跃鉴权时间（UTC）",
        ),
        col(
            "expires_at",
            "DATETIME(6) NOT NULL",
            "滑动空闲过期时间（UTC），续期不超过绝对上限",
        ),
        col(
            "absolute_expires_at",
            "DATETIME(6) NOT NULL",
            "会话绝对到期硬上限（UTC），切租户与续期均不可突破",
        ),
        col(
            "revoked_at",
            "DATETIME(6) NULL",
            "主动吊销时间（UTC），为空表示未吊销",
        ),
        col("revoked_reason", "VARCHAR(128) NULL", "会话吊销原因码"),
        col("created_at", "DATETIME(6) NOT NULL", "会话签发时间（UTC）"),
    ];
    let spec = TableComments {
        table: &tables.user_sessions,
        comment: "用户在线会话与设备令牌表：仅存令牌 SHA-256 哈希，支持单设备互斥与绝对有效期上限",
        columns,
        indexes: vec![
            idx(
                tables.uk_usess_token_hash(),
                true,
                "token_hash",
                "会话令牌哈希全局唯一，用于鉴权热路径 O(1) 查询",
            ),
            idx(
                tables.uk_usess_single_device(),
                true,
                "active_single_device_key",
                "单设备互斥策略下同域同类型每主体仅一条活跃会话",
            ),
            idx(
                tables.idx_usess_user_active(),
                false,
                "user_id, revoked_at, expires_at",
                "按主体查询当前活跃会话与批量吊销",
            ),
            idx(
                tables.idx_usess_expires(),
                false,
                "expires_at",
                "按到期时间分批清理过期与已吊销会话",
            ),
        ],
    };
    comments::ensure(conn, dialect, &spec).await
}
