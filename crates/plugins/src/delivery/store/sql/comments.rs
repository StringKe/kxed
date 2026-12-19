//! 热更新发布表在 MySQL / TiDB 上的中文表、列与索引注释。

use super::super::DeliveryTables;
use crate::seaorm::sea_orm::{ConnectionTrait, DbErr};
use crate::seaorm::sql::comments::{self, CommentedColumn, CommentedIndex, TableComments};
use crate::seaorm::SqlDialect;
use kxed_core::database::derived_index_name;

const BUNDLES_TABLE_COMMENT: &str = "热更新包发布：按应用与通道登记热更新包版本元数据";
const RUNTIMES_TABLE_COMMENT: &str = "原生底座发布：按应用与通道登记底座版本与平台支持";
const PACKS_TABLE_COMMENT: &str = "按需分包发布：登记子应用或资源分包版本元数据";
const REVOCATIONS_TABLE_COMMENT: &str = "签名吊销列表：每个应用维护已吊销的密钥与包版本";
const BLOBS_TABLE_COMMENT: &str = "发布资产：按应用、通道与文件名存放二进制内容";

const BUNDLE_INDEX_COMMENT: &str = "同一应用与通道下构建号唯一";
const RUNTIME_INDEX_COMMENT: &str = "同一应用与通道下底座构建号唯一";
const PACK_INDEX_COMMENT: &str = "同一应用、通道与分包下构建号唯一";

fn col(name: &'static str, definition: &str, comment: &'static str) -> CommentedColumn {
    CommentedColumn {
        name,
        definition: definition.into(),
        comment,
    }
}

/// 为已存在的 MySQL / TiDB 热更新发布表补齐表、列与索引注释；其余方言直接返回。
pub(super) async fn ensure_comments(
    conn: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &DeliveryTables,
) -> Result<(), DbErr> {
    if !dialect.is_mysql_family() {
        return Ok(());
    }
    let idx_bundle = derived_index_name(&tables.bundles, "app_channel_build");
    let idx_runtime = derived_index_name(&tables.runtimes, "app_channel_build");
    let idx_pack = derived_index_name(&tables.packs, "app_channel_pack_build");
    let specs = [
        TableComments {
            table: &tables.bundles,
            comment: BUNDLES_TABLE_COMMENT,
            columns: vec![
                col("id", "BIGINT NOT NULL", "发布记录 ID（雪花编号）"),
                col("app_id", "VARCHAR(128) NOT NULL", "应用标识"),
                col("channel", "VARCHAR(64) NOT NULL", "发布通道（如 stable）"),
                col(
                    "bundle_format",
                    "VARCHAR(32) NOT NULL DEFAULT 'web_bundle'",
                    "包格式（web_bundle/nsh_package 等）",
                ),
                col("version", "VARCHAR(64) NOT NULL", "版本号"),
                col("build", "BIGINT NOT NULL", "递增构建号"),
                col("min_runtime", "VARCHAR(64) NOT NULL", "要求的最低底座版本"),
                col("sha256", "VARCHAR(64) NOT NULL", "资产内容 SHA-256 摘要"),
                col("size_bytes", "BIGINT NOT NULL", "资产字节大小"),
                col("file_name", "VARCHAR(191) NOT NULL", "资产文件名"),
                col(
                    "release_key_id",
                    "VARCHAR(128) NULL",
                    "签名使用的发布密钥 ID",
                ),
                col("notes", "MEDIUMTEXT NULL", "发布说明"),
                col(
                    "localized_notes_json",
                    "MEDIUMTEXT NOT NULL",
                    "多语言发布说明 JSON",
                ),
                col(
                    "created_at_ms",
                    "BIGINT NOT NULL",
                    "创建时刻，Unix 毫秒 UTC",
                ),
            ],
            indexes: vec![CommentedIndex {
                name: idx_bundle,
                unique: true,
                columns: "app_id, channel, build",
                comment: BUNDLE_INDEX_COMMENT,
            }],
        },
        TableComments {
            table: &tables.runtimes,
            comment: RUNTIMES_TABLE_COMMENT,
            columns: vec![
                col("id", "BIGINT NOT NULL", "发布记录 ID（雪花编号）"),
                col("app_id", "VARCHAR(128) NOT NULL", "应用标识"),
                col("channel", "VARCHAR(64) NOT NULL", "发布通道（如 stable）"),
                col("version", "VARCHAR(64) NOT NULL", "底座版本号"),
                col("build", "BIGINT NOT NULL", "递增构建号"),
                col("notes", "MEDIUMTEXT NULL", "发布说明"),
                col(
                    "localized_notes_json",
                    "MEDIUMTEXT NOT NULL",
                    "多语言发布说明 JSON",
                ),
                col(
                    "platforms_json",
                    "MEDIUMTEXT NOT NULL",
                    "支持的平台清单 JSON",
                ),
                col(
                    "created_at_ms",
                    "BIGINT NOT NULL",
                    "创建时刻，Unix 毫秒 UTC",
                ),
            ],
            indexes: vec![CommentedIndex {
                name: idx_runtime,
                unique: true,
                columns: "app_id, channel, build",
                comment: RUNTIME_INDEX_COMMENT,
            }],
        },
        TableComments {
            table: &tables.packs,
            comment: PACKS_TABLE_COMMENT,
            columns: vec![
                col("id", "BIGINT NOT NULL", "发布记录 ID（雪花编号）"),
                col("app_id", "VARCHAR(128) NOT NULL", "应用标识"),
                col("channel", "VARCHAR(64) NOT NULL", "发布通道（如 stable）"),
                col("pack_id", "VARCHAR(128) NOT NULL", "分包标识"),
                col("version", "VARCHAR(64) NOT NULL", "分包版本号"),
                col("build", "BIGINT NOT NULL", "递增构建号"),
                col("min_shell_build", "BIGINT NOT NULL", "要求的最低底座构建号"),
                col("sha256", "VARCHAR(64) NOT NULL", "资产内容 SHA-256 摘要"),
                col("size_bytes", "BIGINT NOT NULL", "资产字节大小"),
                col("file_name", "VARCHAR(191) NOT NULL", "资产文件名"),
                col(
                    "release_key_id",
                    "VARCHAR(128) NULL",
                    "签名使用的发布密钥 ID",
                ),
                col("entry", "VARCHAR(256) NULL", "分包入口文件"),
                col(
                    "permissions_json",
                    "MEDIUMTEXT NOT NULL",
                    "所需权限清单 JSON",
                ),
                col("notes", "MEDIUMTEXT NULL", "发布说明"),
                col(
                    "created_at_ms",
                    "BIGINT NOT NULL",
                    "创建时刻，Unix 毫秒 UTC",
                ),
            ],
            indexes: vec![CommentedIndex {
                name: idx_pack,
                unique: true,
                columns: "app_id, channel, pack_id, build",
                comment: PACK_INDEX_COMMENT,
            }],
        },
        TableComments {
            table: &tables.revocations,
            comment: REVOCATIONS_TABLE_COMMENT,
            columns: vec![
                col("app_id", "VARCHAR(128) NOT NULL", "应用标识，主键"),
                col("sequence", "BIGINT NOT NULL", "吊销列表版本序号，单调递增"),
                col(
                    "revoked_keys_json",
                    "MEDIUMTEXT NOT NULL",
                    "已吊销签名密钥 ID 列表 JSON",
                ),
                col(
                    "revoked_packages_json",
                    "MEDIUMTEXT NOT NULL",
                    "已吊销包版本列表 JSON",
                ),
                col(
                    "revoked_packs_json",
                    "MEDIUMTEXT NOT NULL",
                    "已吊销分包版本列表 JSON",
                ),
                col(
                    "updated_at_ms",
                    "BIGINT NOT NULL",
                    "最近更新时刻，Unix 毫秒 UTC",
                ),
            ],
            indexes: Vec::new(),
        },
        TableComments {
            table: &tables.blobs,
            comment: BLOBS_TABLE_COMMENT,
            columns: vec![
                col("app_id", "VARCHAR(128) NOT NULL", "应用标识"),
                col("channel", "VARCHAR(64) NOT NULL", "发布通道"),
                col("file_name", "VARCHAR(191) NOT NULL", "资产文件名"),
                col("payload", "LONGBLOB NOT NULL", "资产原始字节"),
            ],
            indexes: Vec::new(),
        },
    ];
    for spec in &specs {
        comments::ensure(conn, dialect, spec).await?;
    }
    Ok(())
}
