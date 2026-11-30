//! 前后端分离 SPA 示例后端：默认安全配置下提供实时共享任务板、Cookie 会话登录与 `static_files.spa` 同源托管。

mod auth_routes;
mod board;
mod procedures;

use board::BoardState;
use kxed::plugins::auth::{
    AuthError, AuthPlugin, AuthSessionValidator, MemoryAuthStore, StoredAuthSession,
};
use kxed::plugins::security::SecurityPlugin;
use kxed::plugins::session::SessionPlugin;
use kxed::prelude::*;

struct DemoValidator;

impl AuthSessionValidator for DemoValidator {
    async fn is_valid(&self, _record: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

pub fn load_app() -> App {
    build_app(ConfigLoader::new().root(env!("CARGO_MANIFEST_DIR")))
}

pub fn build_app(loader: ConfigLoader) -> App {
    compose().config(loader)
}

pub fn compose() -> App {
    let auth_store = MemoryAuthStore::new(1024).expect("valid auth store capacity");
    App::new()
        .provide(BoardState::seeded())
        .routes(|router| {
            router
                .route("/api/login", post(auth_routes::login))
                .route("/api/logout", post(auth_routes::logout));
        })
        .plugin(SecurityPlugin::new())
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(auth_store, DemoValidator)
                .with_sessions(),
        )
}
