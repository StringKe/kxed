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

pub use settings::{AppConfig, ResourceMode};

pub fn load_app() -> kxed::Result<App> {
    let repository = ConfigLoader::new()
        .root(env!("CARGO_MANIFEST_DIR"))
        .load()?;
    build_app(RuntimeConfig::from_repository(repository)?)
}

pub fn build_app(runtime: RuntimeConfig) -> kxed::Result<App> {
    let resources = runtime.repository().section::<AppConfig>()?.resources;
    let app = App::new()
        .runtime_config(runtime)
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
                .route("/private/notes/{id}", get(notes::show_note))
                .route("/private/notes/{id}/touch", post(notes::touch_note));
        })
        .plugin(SecurityPlugin::new())
        .plugin(AuthPlugin::new())
        .plugin(AuthorizationPlugin::new())
        .plugin(CachePlugin::new());
    let app = match resources {
        ResourceMode::Local => app.plugin(SessionPlugin::new()).plugin(SeaOrmPlugin::new()),
        ResourceMode::External => app
            .plugin(RedisPlugin::new())
            .plugin(SessionPlugin::redis())
            .plugin(SeaOrmPlugin::new()),
    };
    Ok(app.plugin(notes::NotesPlugin))
}

/// 对外只给通用文本，底层错误写日志，否则运维区分不了连接、权限与约束错误。
pub(crate) fn logged(
    status: kxed::axum::http::StatusCode,
    message: &'static str,
    error: impl std::fmt::Display,
) -> AppErr {
    tracing::error!(error = %error, status = status.as_u16(), "{message}");
    AppErr::new(status, message)
}
