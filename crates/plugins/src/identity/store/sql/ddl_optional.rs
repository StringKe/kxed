//! 五张可选扩展表 DDL 生成器（按 `IdentitySchemaOptions` 开关按需生成）。

use super::ddl_common::{
    ascii_bin, audit_cols_ddl, col_comment, push_table, ts_type, utf8_bin, IdentitySchemaOptions,
};
use crate::identity::store::IdentityTables;
use crate::seaorm::SqlDialect;

/// 追加五张可选扩展表的 DDL。
pub(super) fn push_optional_tables(
    stmts: &mut Vec<String>,
    dialect: SqlDialect,
    tables: &IdentityTables,
    opts: &IdentitySchemaOptions,
) {
    let ts = ts_type(dialect);
    let c = |text: &str| col_comment(dialect, text);
    let u8b = utf8_bin(dialect);
    let ab = ascii_bin(dialect);
    let audit = audit_cols_ddl(dialect);

    if opts.enable_auth_events_table {
        let ttl_suffix = match (dialect, opts.auth_events_tidb_ttl_days) {
            (SqlDialect::TiDb, Some(days)) if days > 0 => {
                format!(" /*T![ttl] TTL = `occurred_at` + INTERVAL {days} DAY */")
            }
            _ => String::new(),
        };
        push_table(
            stmts,
            dialect,
            &tables.user_auth_events,
            "不可变认证安全审计流水表：记录登录、登出、改密与风控拦截事件，只追加不修改",
            &format!(
                "id BIGINT NOT NULL PRIMARY KEY{}, realm_id VARCHAR(64) NOT NULL{}, \
                 user_id BIGINT NULL{}, session_id BIGINT NULL{}, \
                 event_type VARCHAR(64) NOT NULL{}, identity_type VARCHAR(32) NULL{}, \
                 identifier_masked VARCHAR(255) NULL{}, failure_reason VARCHAR(128) NULL{}, \
                 client_ip VARCHAR(64) NULL{}, user_agent VARCHAR(512) NULL{}, \
                 device_fp VARCHAR(128) NULL{}, occurred_at {ts} NOT NULL{}, \
                 created_at {ts} NOT NULL{}",
                c("雪花主键，安全事件流水 ID"),
                c("事件所属身份域标识"),
                c("关联主体 ID，未命中账号时为空"),
                c("关联会话 ID，无会话上下文时为空"),
                c("安全事件类型码"),
                c("涉及的识别标识类型"),
                c("脱敏后的展示标识"),
                c("认证失败或拦截原因码"),
                c("请求来源客户端 IP"),
                c("客户端 User-Agent 摘要"),
                c("客户端设备指纹"),
                c("事件业务发生时间（UTC），TiDB 下可作为 TTL 基准列"),
                c("流水落库时间（UTC）"),
            ),
            &[
                (
                    false,
                    tables.idx_uae_realm_occurred(),
                    "realm_id, occurred_at",
                    "按身份域与发生时间检索认证安全流水",
                ),
                (
                    false,
                    tables.idx_uae_user_occurred(),
                    "user_id, occurred_at",
                    "按主体与发生时间倒序查询近期安全活动",
                ),
            ],
            &ttl_suffix,
        );
    }

    if opts.enable_merges_table {
        push_table(
            stmts,
            dialect,
            &tables.user_merges,
            "受控账号合并裁决表：记录源主体向目标主体的一次性合并证据，防重复合并与成环",
            &format!(
                "id BIGINT NOT NULL PRIMARY KEY{}, realm_id VARCHAR(64) NOT NULL{}, \
                 from_user_id BIGINT NOT NULL{}, to_user_id BIGINT NOT NULL{}, \
                 evidence_type VARCHAR(64) NOT NULL{}, reason VARCHAR(255) NOT NULL{}, \
                 merged_at {ts} NOT NULL{}, created_by_id BIGINT NULL{}, \
                 created_by_type VARCHAR(32) NULL{}",
                c("雪花主键，账号合并裁决记录 ID"),
                c("所属身份域标识"),
                c("被合并的源主体 ID，全局至多合并一次"),
                c("承接身份与业务数据的目标主体 ID"),
                c("合并核验证据类型"),
                c("合并原因说明"),
                c("合并裁决生效时间（UTC）"),
                c("执行合并的操作人主体 ID"),
                c("执行合并的操作人主体类型"),
            ),
            &[
                (
                    true,
                    tables.uk_um_from_user(),
                    "from_user_id",
                    "同一源主体至多被合并一次",
                ),
                (
                    false,
                    tables.idx_um_to_user(),
                    "to_user_id",
                    "按目标主体反查历史并入来源",
                ),
            ],
            "",
        );
    }

    if opts.enable_tenancy_tables {
        push_table(
            stmts,
            dialect,
            &tables.tenants,
            "多租户组织表：记录租户基本信息、启停状态与乐观锁版本",
            &format!(
                "id VARCHAR(128) NOT NULL PRIMARY KEY{}, realm_id VARCHAR(64) NOT NULL{}, \
                 name VARCHAR(255) NOT NULL{}, status VARCHAR(16) NOT NULL{}, \
                 status_reason VARCHAR(255) NULL{}, lock_version BIGINT NOT NULL DEFAULT 0{}, {audit}",
                c("租户唯一标识 ID"),
                c("租户所属身份域标识"),
                c("租户展示名称"),
                c("租户状态（active/suspended）"),
                c("租户停用或状态变更原因"),
                c("乐观锁版本号，每次更新递增"),
            ),
            &[(
                false,
                tables.idx_tenants_realm_status(),
                "realm_id, status",
                "按身份域与状态筛选租户列表",
            )],
            "",
        );

        push_table(
            stmts,
            dialect,
            &tables.memberships,
            "租户成员关系表：记录主体在租户中的角色，经 active_membership_key 保障软删安全唯一",
            &format!(
                "id BIGINT NOT NULL PRIMARY KEY{}, tenant_id VARCHAR(128) NOT NULL{}, \
                 user_id BIGINT NOT NULL{}, role VARCHAR(64) NOT NULL{}, \
                 status VARCHAR(16) NOT NULL{}, active_membership_key VARCHAR(191){ab} NULL{}, {audit}",
                c("雪花主键，租户成员关系 ID"),
                c("所属租户 ID，逻辑关联 tenants.id"),
                c("成员主体 ID，逻辑关联 users.id"),
                c("成员在租户内的角色名称"),
                c("成员状态（active/removed）"),
                c("活跃成员唯一锁键（tenant_id:user_id），移出后置空支持重新加入"),
            ),
            &[
                (
                    true,
                    tables.uk_memberships_active(),
                    "active_membership_key",
                    "同一租户下同一主体同时仅允许一条活跃成员关系",
                ),
                (
                    false,
                    tables.idx_memberships_tenant_role(),
                    "tenant_id, role, status",
                    "按租户与角色统计或检索活跃管理员与成员",
                ),
                (
                    false,
                    tables.idx_memberships_user(),
                    "user_id, status",
                    "按主体查询其所属的全部活跃租户",
                ),
            ],
            "",
        );

        push_table(
            stmts,
            dialect,
            &tables.tenant_invitations,
            "租户一次性邀请表：存储高熵邀请令牌哈希，支持接受、吊销与过期追踪",
            &format!(
                "id BIGINT NOT NULL PRIMARY KEY{}, tenant_id VARCHAR(128) NOT NULL{}, \
                 realm_id VARCHAR(64) NOT NULL{}, identity_type VARCHAR(32) NOT NULL{}, \
                 identifier_key VARCHAR(255){u8b} NOT NULL{}, role VARCHAR(64) NOT NULL{}, \
                 token_hash CHAR(64){ab} NOT NULL{}, status VARCHAR(16) NOT NULL{}, \
                 expires_at {ts} NOT NULL{}, accepted_by_user_id BIGINT NULL{}, \
                 accepted_at {ts} NULL{}, {audit}",
                c("雪花主键，租户邀请记录 ID"),
                c("目标租户 ID，逻辑关联 tenants.id"),
                c("所属身份域标识"),
                c("受邀人识别标识类型"),
                c("受邀人规范化识别标识键"),
                c("接受邀请后授予的租户角色"),
                c("一次性邀请令牌 SHA-256 哈希，全局唯一"),
                c("邀请状态（pending/accepted/revoked/expired）"),
                c("邀请失效时间（UTC）"),
                c("实际接受邀请的主体 ID"),
                c("邀请被接受时间（UTC）"),
            ),
            &[
                (
                    true,
                    tables.uk_tinv_token_hash(),
                    "token_hash",
                    "邀请令牌哈希全局唯一，校验时按它 O(1) 查找",
                ),
                (
                    false,
                    tables.idx_tinv_tenant_status(),
                    "tenant_id, status, expires_at",
                    "按租户、状态与过期时间检索邀请记录",
                ),
            ],
            "",
        );
    }
}
