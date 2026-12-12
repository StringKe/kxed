//! 经应用的真实 `build_app`：迁移、演示种子、四个 Panel 与登录页都是启动出来的那一套。

mod crud;
mod pages;

use crate::build_app;
use crate::shop::{DEMO_PASSWORD, DEMO_USERNAME};
use kxed::prelude::ConfigLoader;
use kxed::testing::{TestApp, TestClient};
use std::path::Path;

fn loader(directory: &Path) -> ConfigLoader {
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.join("shop.sqlite").display()
    );
    let loader = ConfigLoader::new()
        .root(env!("CARGO_MANIFEST_DIR"))
        .environment("local")
        .unwrap()
        .read_dotenv(false)
        .read_process_environment(false);
    kxed::testing::ephemeral(loader)
        .with_override("database.url", url)
        .unwrap()
        .with_override("livecell.forward.source_requests_per_second", 1000)
        .unwrap()
}

fn runtime() -> kxed::tokio::runtime::Runtime {
    kxed::tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
}

struct Demo {
    app: TestApp,
    _directory: tempfile::TempDir,
}

impl Demo {
    async fn start() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let app = TestApp::start(build_app(loader(directory.path())).unwrap())
            .await
            .unwrap();
        Self {
            app,
            _directory: directory,
        }
    }

    /// Panel 只认 session：走登录页的表单，带同源 `Origin` 过 CSRF 检查。
    async fn signed_in(&self) -> TestClient {
        let client = self.app.session_client();
        let html = client.get("/account/login").await.text();
        let csrf = html
            .split("name=\"csrf\"")
            .nth(1)
            .and_then(|rest| rest.split("value=\"").nth(1))
            .and_then(|rest| rest.split('"').next())
            .expect("the login form carries a CSRF token")
            .to_owned();
        let form = [
            ("csrf", csrf.as_str()),
            ("username", DEMO_USERNAME),
            ("password", DEMO_PASSWORD),
        ];
        let origin = self.app.url("");
        let sent = client
            .post("/account/login")
            .header("origin", origin.trim_end_matches('/'))
            .form(&form)
            .await;
        assert!(sent.status() < 400, "{}", sent.text());
        client
    }

    async fn shutdown(self) {
        self.app.shutdown().await.unwrap();
    }
}
