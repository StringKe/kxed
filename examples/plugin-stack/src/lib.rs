mod access;
pub mod cache_usage;
mod handlers;
pub mod notes;
mod settings;

use kxed::prelude::*;
use kxed_plugin_auth::AuthPlugin;
use kxed_plugin_authz::AuthorizationPlugin;
use kxed_plugin_cache::CachePlugin;
use kxed_plugin_redis::RedisPlugin;
use kxed_plugin_seaorm::SeaOrmPlugin;
use kxed_plugin_security::SecurityPlugin;
use kxed_plugin_session::SessionPlugin;

pub use settings::StackConfig;

pub fn load_app() -> App {
    build_app(ConfigLoader::new().root(env!("CARGO_MANIFEST_DIR")))
}

pub fn build_app(loader: ConfigLoader) -> App {
    compose().config(loader)
}

/// 服务进程与命令进程共用的路由与 plugin 组合；`app` section 由 derive 登记，两种进程都在启动前校验它。
/// RedisPlugin 总是注册：`redis.url` 为空时它不提供连接池；external 环境显式把 Cache 与 Session 的 backend 写成 `redis`。
pub fn compose() -> App {
    App::new()
        .routes(|router| {
            router
                .route("/", get(handlers::index))
                .route("/token", post(handlers::issue_token))
                .route("/session", get(handlers::session_visits))
                .route(
                    "/cache/{key}",
                    get(handlers::cache_get).put(handlers::cache_put),
                )
                .route("/database", get(handlers::database_health))
                .route("/private", get(handlers::private_profile))
                .route("/private/admin", get(handlers::admin_overview))
                .route("/private/notes", post(notes::create_note))
                .route("/private/notes/export", post(notes::export_notes))
                .route("/private/notes/import", post(notes::import_notes))
                .route(
                    "/private/notes/{id}",
                    get(notes::show_note).put(notes::update_note),
                )
                .route("/private/notes/{id}/touch", post(notes::touch_note));
        })
        .plugin(RedisPlugin::new())
        .plugin(SecurityPlugin::new())
        .plugin(AuthPlugin::new().with_access(access::ClaimRoles))
        .plugin(AuthorizationPlugin::new())
        .plugin(CachePlugin::new())
        .plugin(SessionPlugin::new())
        .plugin(SeaOrmPlugin::new().migrate::<notes::Migrator>(notes::migration_lock()))
}
