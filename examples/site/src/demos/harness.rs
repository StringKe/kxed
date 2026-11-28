//! 后端示例经真实 App 运行的测试共用的启动：文档页、首页与 `/_rpc` 都挂上，Task、Event 与 Resident 由声明自动登记。

use super::backend;
use crate::live::Live;
use crate::pages::{docs::DocPage, home::HomePage};
use crate::{checked_in_site_with, library::Library};
use kxed::plugins::livecell::{LivecellPlugin, LivecellRuntime};
use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::{App, ConfigLoader};
use kxed::testing::{ephemeral, TestApp};
use std::sync::Arc;
use std::time::Duration;

pub(super) struct Booted {
    pub app: TestApp,
    pub runtime: LivecellRuntime,
    pub live: Live,
}

/// 统计任务每一步只停 5 毫秒，其余与线上相同。
pub(super) async fn booted() -> Booted {
    let plugin = LivecellPlugin::new();
    let mut site = checked_in_site_with(plugin.app_ctx());
    let library: Arc<Library> = site.library.clone();
    let live = Live::with_step(library, Duration::from_millis(5));
    site.backend.live = live.clone();
    let (home, docs) = (site.clone(), site);
    let plugin = plugin
        .page("/", move || HomePage::new(&home))
        .expect("home registers")
        .page("/docs/{*path}", move || DocPage::new(docs.clone()))
        .expect("docs register");
    let runtime = plugin.runtime();
    // 站点的配置段（nav、parts、site）是必填的，所以读仓库里提交的配置目录，只把监听地址换成回环临时端口。
    let loader = ephemeral(ConfigLoader::new().root(env!("CARGO_MANIFEST_DIR")));
    let app = backend(
        App::new()
            .config(loader)
            .plugin(SecurityPlugin::new())
            .plugin(plugin),
        &live,
    );
    let app = TestApp::start(app).await.expect("the site app starts");
    Booted { app, runtime, live }
}
