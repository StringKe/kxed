pub mod admin;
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

pub use settings::AppConfig;

pub fn load_app() -> kxed::Result<App> {
    let repository = ConfigLoader::new()
        .root(env!("CARGO_MANIFEST_DIR"))
        .load()?;
    build_app(RuntimeConfig::from_repository(repository)?)
}

pub fn build_app(runtime: RuntimeConfig) -> kxed::Result<App> {
    runtime.repository().section::<AppConfig>()?;
    Ok(compose().runtime_config(runtime))
}

/// 服务进程与管理命令共用的路由与 plugin 组合；管理命令经 `App::run_command` 自己加载配置，不调用 `runtime_config`。
/// RedisPlugin 总是注册：`redis.url` 为空时它不提供连接池，Cache 与 Session 的 `backend = "auto"` 落到进程内实现。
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
                .route("/private/notes", post(notes::create_note))
                .route("/private/notes/export", post(notes::export_notes))
                .route("/private/notes/{id}", get(notes::show_note))
                .route("/private/notes/{id}/touch", post(notes::touch_note));
        })
        .plugin(RedisPlugin::new())
        .plugin(SecurityPlugin::new())
        .plugin(AuthPlugin::new())
        .plugin(AuthorizationPlugin::new())
        .plugin(CachePlugin::new())
        .plugin(SessionPlugin::new())
        .plugin(SeaOrmPlugin::new())
        .plugin(notes::NotesPlugin)
}
