//! 四张核心表跨方言 DDL 生成入口（零物理外键、零 `AUTO_INCREMENT`、全中文注释）。

pub use super::ddl_common::IdentitySchemaOptions;

use super::ddl_common::{
    ascii_bin, audit_cols_ddl, bool_def, col_comment, push_table, ts_type, utf8_bin,
};
use super::ddl_optional::push_optional_tables;
use crate::identity::store::IdentityTables;
use crate::seaorm::SqlDialect;

/// 生成四核心表及按 [`IdentitySchemaOptions`] 启用的全部可选表跨方言 DDL。
pub fn create_statements(
    dialect: SqlDialect,
    tables: &IdentityTables,
    opts: &IdentitySchemaOptions,
) -> Vec<String> {
    let mut stmts = Vec::with_capacity(32);
    let ts = ts_type(dialect);
    let bool_col = bool_def(dialect);
    let c = |text: &str| col_comment(dialect, text);
    let u8b = utf8_bin(dialect);
    let ab = ascii_bin(dialect);
    let audit = audit_cols_ddl(dialect);

    push_table(
        &mut stmts,
        dialect,
        &tables.users,
        "统一身份主体核心表：每个自然人、游客、员工或服务账号一行，不含登录标识与凭据机密",
        &format!(
            "id BIGINT NOT NULL PRIMARY KEY{}, realm_id VARCHAR(64) NOT NULL{}, \
             public_id VARCHAR(64) NOT NULL{}, kind VARCHAR(16) NOT NULL{}, \
             status VARCHAR(16) NOT NULL{}, status_reason VARCHAR(255) NULL{}, \
             merged_into_user_id BIGINT NULL{}, security_stamp VARCHAR(64) NOT NULL{}, \
             revoked_before_at {ts} NULL{}, preferred_locale VARCHAR(32) NULL{}, \
             timezone VARCHAR(64) NULL{}, erased_at {ts} NULL{}, \
             lock_version BIGINT NOT NULL DEFAULT 0{}, {audit}",
            c("雪花主键，主体全局唯一 ID"),
            c("身份域标识，隔离不同业务域的账号空间"),
            c("面向外部展示的公开用户编号，域内唯一"),
            c("主体类型（guest/member/staff/service）"),
            c("主体生命周期状态（active/suspended/banned/erased/deleted/merged）"),
            c("封禁、停用或删除原因说明"),
            c("账号合并后的目标主体 ID，未合并为空"),
            c("安全戳，敏感变更后轮换以立即失效旧会话与令牌"),
            c("应急撤权时间水位（UTC），早于该时刻签发的会话全部失效"),
            c("用户偏好语言标签（BCP 47）"),
            c("用户偏好 IANA 时区名称"),
            c("匿名化注销完成时间（UTC），用于冷静期计算"),
            c("乐观锁版本号，每次更新递增"),
        ),
        &[
            (
                true,
                tables.uk_users_realm_public_id(),
                "realm_id, public_id",
                "同一身份域内公开用户编号唯一",
            ),
            (
                false,
                tables.idx_users_realm_status_created(),
                "realm_id, status, created_at",
                "按身份域、状态与创建时间分页查询主体",
            ),
        ],
        "",
    );

    push_table(
        &mut stmts,
        dialect,
        &tables.user_identities,
        "用户识别标识表：记录手机号、邮箱、用户名、工号与外部 OAuth 绑定关系，不含凭据机密",
        &format!(
            "id BIGINT NOT NULL PRIMARY KEY{}, user_id BIGINT NOT NULL{}, \
             scope_key VARCHAR(128) NOT NULL{}, identity_type VARCHAR(32) NOT NULL{}, \
             identifier_key VARCHAR(255){u8b} NULL{}, identifier_raw VARCHAR(255) NULL{}, \
             erased_hash CHAR(64){ab} NULL{}, erased_lock_hash CHAR(64){ab} NULL{}, \
             is_primary {bool_col}{}, verified_at {ts} NULL{}, \
             verified_source VARCHAR(64) NULL{}, status VARCHAR(16) NOT NULL{}, \
             unbound_at {ts} NULL{}, active_slot_key VARCHAR(128){ab} NULL{}, \
             meta_json TEXT NULL{}, {audit}",
            c("雪花主键，识别标识记录 ID"),
            c("归属主体 ID，逻辑关联 users.id"),
            c("唯一性作用域键，支持跨域共享或单域隔离"),
            c("标识类型（phone/email/username/employee_no/google/oidc 等）"),
            c("规范化查重键，按字节序精确比较，解绑或注销后置空释放唯一锁"),
            c("原始展示标识，注销匿名化后置空"),
            c("注销后保留的盲索引哈希，用于隐私合规反查"),
            c("冷静期或永久退役排他盲索引锁，释放后置空"),
            c("是否为主展示标识，1 是 0 否"),
            c("标识核验通过时间（UTC），为空表示未核验"),
            c("核验来源（sms/email/oauth/admin 等）"),
            c("标识状态（active/unbound/erased）"),
            c("解绑或换绑失效时间（UTC）"),
            c("单绑生效槽位锁键（user_id:identity_type），失效后置空"),
            c("扩展非机密元数据 JSON"),
        ),
        &[
            (
                true,
                tables.uk_uid_scope_type_key(),
                "scope_key, identity_type, identifier_key",
                "同一作用域与类型下规范化标识唯一锁",
            ),
            (
                true,
                tables.uk_uid_scope_type_erased_lock(),
                "scope_key, identity_type, erased_lock_hash",
                "同一作用域与类型下注销冷静期或永久退役唯一锁",
            ),
            (
                true,
                tables.uk_uid_active_slot(),
                "active_slot_key",
                "单绑策略下同主体同类型仅允许一条生效标识",
            ),
            (
                false,
                tables.idx_uid_scope_type_erased(),
                "scope_key, identity_type, erased_hash",
                "按作用域、类型与盲索引哈希反查已注销历史标识",
            ),
            (
                false,
                tables.idx_uid_user_status(),
                "user_id, status",
                "按主体与状态查询其绑定的全部识别标识",
            ),
        ],
        "",
    );

    push_table(
        &mut stmts,
        dialect,
        &tables.user_credentials,
        "用户认证凭据表：存放密码哈希、TOTP 密文、Passkey 公钥、提现密码、恢复码与 API Key",
        &format!(
            "id BIGINT NOT NULL PRIMARY KEY{}, user_id BIGINT NOT NULL{}, \
             credential_type VARCHAR(32) NOT NULL{}, label VARCHAR(128) NULL{}, \
             key_prefix VARCHAR(32) NULL{}, secret_hash TEXT NULL{}, \
             secret_enc TEXT NULL{}, public_data_json TEXT NULL{}, \
             status VARCHAR(16) NOT NULL{}, is_must_rotate {bool_col}{}, \
             active_singleton_key VARCHAR(128){ab} NULL{}, lookup_hash CHAR(64){ab} NULL{}, \
             last_used_at {ts} NULL{}, expires_at {ts} NULL{}, revoked_at {ts} NULL{}, {audit}",
            c("雪花主键，认证凭据 ID"),
            c("归属主体 ID，逻辑关联 users.id"),
            c("凭据类型（password/totp/passkey/withdrawal_pin/recovery_code/api_key）"),
            c("用户自定义凭据备注名称"),
            c("API Key 可见前缀，便于后台识别展示"),
            c("不可逆慢哈希或加盐摘要（密码、PIN、恢复码、API Key）"),
            c("应用密钥环加密密文（如 TOTP 种子）"),
            c("非机密公开元数据 JSON（Passkey 公钥、API Key 权限、TOTP 步长）"),
            c("凭据状态（pending/active/consumed/revoked）"),
            c("是否强制下次登录轮换凭据，1 是 0 否"),
            c("单实例凭据生效唯一锁键（user_id:credential_type），失效后置空"),
            c("仅 api_key 与 passkey 使用的 O(1) 反查摘要，其余类型恒为空"),
            c("最近一次验证使用时间（UTC）"),
            c("凭据过期时间（UTC），为空表示永不过期"),
            c("凭据吊销时间（UTC）"),
        ),
        &[
            (
                true,
                tables.uk_ucred_singleton(),
                "active_singleton_key",
                "单实例凭据（密码/TOTP/提现密码）每主体仅允许一条生效",
            ),
            (
                true,
                tables.uk_ucred_lookup(),
                "credential_type, lookup_hash",
                "按凭据类型与反查摘要唯一查找 API Key 或 Passkey",
            ),
            (
                false,
                tables.idx_ucred_user_type_status(),
                "user_id, credential_type, status",
                "按主体、凭据类型与状态查询凭据列表",
            ),
        ],
        "",
    );

    push_table(
        &mut stmts,
        dialect,
        &tables.user_sessions,
        "用户在线会话与设备令牌表：仅存令牌 SHA-256 哈希，支持单设备互斥与绝对有效期上限",
        &format!(
            "id BIGINT NOT NULL PRIMARY KEY{}, user_id BIGINT NOT NULL{}, \
             realm_id VARCHAR(64) NOT NULL{}, session_kind VARCHAR(16) NOT NULL{}, \
             token_hash CHAR(64){ab} NOT NULL{}, device_id VARCHAR(128){ab} NULL{}, \
             device_name VARCHAR(255) NULL{}, impersonator_user_id BIGINT NULL{}, \
             tenant_id VARCHAR(128) NULL{}, amr_json TEXT NOT NULL{}, \
             active_single_device_key VARCHAR(160){ab} NULL{}, last_seen_ip VARCHAR(64) NULL{}, \
             last_seen_at {ts} NOT NULL{}, expires_at {ts} NOT NULL{}, \
             absolute_expires_at {ts} NOT NULL{}, revoked_at {ts} NULL{}, \
             revoked_reason VARCHAR(128) NULL{}, created_at {ts} NOT NULL{}",
            c("雪花主键，在线会话 ID"),
            c("归属主体 ID，逻辑关联 users.id"),
            c("会话所属身份域标识"),
            c("会话类型（web/app_device/refresh）"),
            c("会话令牌 SHA-256 十六进制哈希，全局唯一"),
            c("客户端设备唯一标识"),
            c("设备展示名称或终端型号"),
            c("模拟登录场景下的真实操作人主体 ID，正常登录为空"),
            c("当前激活的租户 ID"),
            c("已完成认证方式列表 JSON"),
            c("单设备互斥生效锁键（realm_id:session_kind:user_id），吊销后置空"),
            c("最近活跃客户端 IP 地址"),
            c("最近一次活跃鉴权时间（UTC）"),
            c("滑动空闲过期时间（UTC），续期不超过绝对上限"),
            c("会话绝对到期硬上限（UTC），切租户与续期均不可突破"),
            c("主动吊销时间（UTC），为空表示未吊销"),
            c("会话吊销原因码"),
            c("会话签发时间（UTC）"),
        ),
        &[
            (
                true,
                tables.uk_usess_token_hash(),
                "token_hash",
                "会话令牌哈希全局唯一，用于鉴权热路径 O(1) 查询",
            ),
            (
                true,
                tables.uk_usess_single_device(),
                "active_single_device_key",
                "单设备互斥策略下同域同类型每主体仅一条活跃会话",
            ),
            (
                false,
                tables.idx_usess_user_active(),
                "user_id, revoked_at, expires_at",
                "按主体查询当前活跃会话与批量吊销",
            ),
            (
                false,
                tables.idx_usess_expires(),
                "expires_at",
                "按到期时间分批清理过期与已吊销会话",
            ),
        ],
        "",
    );

    push_optional_tables(&mut stmts, dialect, tables, opts);
    stmts
}
