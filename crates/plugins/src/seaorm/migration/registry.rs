//! 托管已注册官方插件在各迁移元表中的迁移名集合，避免共用元表时业务 `Migrator` 误把插件迁移判为缺失。

use sea_orm::sea_query::{Order, Query};
use sea_orm::{ConnectionTrait, DbErr, DynIden, FromQueryResult};
use sea_orm_migration::{MigratorTrait, seaql_migrations};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{LazyLock, RwLock};

static REGISTRY: LazyLock<RwLock<HashMap<String, BTreeSet<String>>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

/// 将指定迁移元表上已注册插件的迁移名集合记入进程内注册表。
pub(crate) fn record_plugin_migrations(table_name: &str, names: impl IntoIterator<Item = String>) {
    let mut guard = REGISTRY.write().unwrap_or_else(|e| e.into_inner());
    let entry = guard.entry(table_name.to_owned()).or_default();
    entry.extend(names);
}

/// 读取指定迁移元表上已由 `SeaOrmPlugin` 托管登记的插件迁移名集合。
pub fn registered_plugin_migrations(table_name: &str) -> BTreeSet<String> {
    REGISTRY
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(table_name)
        .cloned()
        .unwrap_or_default()
}

/// 判断 `version` 是否属于指定迁移元表上已登记的插件迁移（或默认 `_kxed_` 插件迁移命名）。
pub fn is_registered_plugin_migration(table_name: &str, version: &str) -> bool {
    version.contains("_kxed_")
        || REGISTRY
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(table_name)
            .is_some_and(|set| set.contains(version))
}

/// 读取共用迁移元表中的业务迁移记录，自动过滤当前 `SeaOrmPlugin` 已托管的插件迁移（含自定义表前缀）与 `_kxed_` 官方插件迁移。
///
/// 业务 `MigratorTrait::get_migration_models` 可直接委托此函数，无需硬编码各插件前缀。
pub async fn load_app_migration_models<M, C>(db: &C) -> Result<Vec<seaql_migrations::Model>, DbErr>
where
    M: MigratorTrait,
    C: ConnectionTrait,
{
    M::install(db).await?;
    let table_iden = M::migration_table_name();
    let table_name = table_iden.to_string();
    let app_names: HashSet<String> = M::migrations()
        .into_iter()
        .map(|m| m.name().to_owned())
        .collect();
    let plugin_names = registered_plugin_migrations(&table_name);
    query_filtered_models(db, table_iden, &app_names, &plugin_names).await
}

/// 严格只读查询业务 `Migrator` 尚未执行的迁移名列表（不建表），自动忽略已登记插件迁移与 `_kxed_` 官方插件迁移。
///
/// 适合发布门禁与健康诊断等只读路径；若迁移元表尚未创建，则返回全部业务迁移名。
pub async fn app_pending_migrations<M, C>(db: &C) -> Result<Vec<String>, DbErr>
where
    M: MigratorTrait,
    C: ConnectionTrait,
{
    let table_iden = M::migration_table_name();
    let table_name = table_iden.to_string();
    let ordered: Vec<String> = M::migrations()
        .into_iter()
        .map(|m| m.name().to_owned())
        .collect();
    let app_names: HashSet<String> = ordered.iter().cloned().collect();
    let plugin_names = registered_plugin_migrations(&table_name);

    let applied = match query_filtered_models(db, table_iden, &app_names, &plugin_names).await {
        Ok(models) => models
            .into_iter()
            .map(|m| m.version)
            .collect::<HashSet<String>>(),
        Err(error) if is_missing_table_error(&error) => HashSet::new(),
        Err(error) => return Err(error),
    };

    Ok(ordered
        .into_iter()
        .filter(|name| !applied.contains(name))
        .collect())
}

pub(crate) async fn query_all_models<C: ConnectionTrait>(
    db: &C,
    table_iden: DynIden,
) -> Result<Vec<seaql_migrations::Model>, DbErr> {
    let stmt = Query::select()
        .columns([
            seaql_migrations::Column::Version,
            seaql_migrations::Column::AppliedAt,
        ])
        .from(table_iden)
        .order_by(seaql_migrations::Column::Version, Order::Asc)
        .to_owned();
    let builder = db.get_database_backend();
    let rows = db.query_all_raw(builder.build(&stmt)).await?;
    rows.iter()
        .map(|row| seaql_migrations::Model::from_query_result(row, ""))
        .collect()
}

pub(crate) async fn query_filtered_models<C: ConnectionTrait>(
    db: &C,
    table_iden: DynIden,
    keep_names: &HashSet<String>,
    ignored_plugins: &BTreeSet<String>,
) -> Result<Vec<seaql_migrations::Model>, DbErr> {
    let rows = query_all_models(db, table_iden).await?;
    Ok(rows
        .into_iter()
        .filter(|model| {
            keep_names.contains(&model.version)
                || (!ignored_plugins.contains(&model.version) && !model.version.contains("_kxed_"))
        })
        .collect())
}

pub(crate) fn is_missing_table_error(error: &DbErr) -> bool {
    let cause = crate::seaorm::connection::cause::ErrorCause::of(error);
    if matches!(cause.code.as_deref(), Some("42S02" | "42P01")) {
        return true;
    }
    let text = error.to_string();
    text.contains("no such table")
        || text.contains("doesn't exist")
        || text.contains("does not exist")
}
