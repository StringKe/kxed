mod broadcast;
mod page;
#[cfg(not(feature = "object-store"))]
mod upload;

use kxed::plugins::livecell::{LivecellPlugin, UploadTokenKey};
use kxed::prelude::*;
use kxed::{ConfigRepository, RuntimeConfig};
use page::ClusterPage;

/// 共享卷挂起时卡在 spawn_blocking 里的写入既不返回也不能取消，`run_blocking` 停机后只再等有限时间就放弃这些线程。
fn main() -> kxed::Result<()> {
    App::exit_on_config_error(app())?.run_blocking()
}

fn app() -> kxed::Result<App> {
    let repository = ConfigLoader::new().load()?;
    let (app, plugin, token_key) = uploads(App::new(), LivecellPlugin::new(), &repository)?;
    let runtime_config = RuntimeConfig::from_repository(repository)?;
    let broadcast_token = std::env::var(broadcast::TOKEN_ENV)
        .ok()
        .filter(|token| !token.is_empty());

    let plugin = plugin.page("/", move || ClusterPage {
        token_key: token_key.clone(),
        ..ClusterPage::default()
    })?;
    let realtime = plugin.runtime();

    Ok(app
        .runtime_config(runtime_config)
        .routes(|router| {
            if let Some(token) = &broadcast_token {
                broadcast::install(router, realtime, token);
            }
        })
        .plugin(plugin))
}

type Uploads = (App, LivecellPlugin, Option<UploadTokenKey>);

/// 对象存储全集群可读，桶与凭据取自 `object_store.s3`，缺 bucket 时启动失败。
/// 页面用同一把 token 密钥校验浏览器写回的上传 token。
#[cfg(feature = "object-store")]
fn uploads(
    app: App,
    plugin: LivecellPlugin,
    repository: &ConfigRepository,
) -> kxed::Result<Uploads> {
    use kxed::plugins::livecell::ObjectStoreUploadSettings;
    use kxed::plugins::object_store::ObjectStorePlugin;
    let token_key = repository
        .section::<ObjectStoreUploadSettings>()?
        .token_key()?;
    Ok((
        app.plugin(ObjectStorePlugin::new()),
        plugin.object_store_uploads(),
        Some(token_key),
    ))
}

/// 必须显式提供：相对路径在多进程下各写各的 CWD，两台机器的上传会各自落盘、互相读不到，
/// 且会静默成功，不能给一个不安全的默认值。
#[cfg(not(feature = "object-store"))]
fn uploads(
    app: App,
    plugin: LivecellPlugin,
    _repository: &ConfigRepository,
) -> kxed::Result<Uploads> {
    let shared_dir = std::env::var("KXED_EXAMPLE_SHARED_DIR")
        .map_err(|_| "set KXED_EXAMPLE_SHARED_DIR to a cluster-shared directory")?;
    Ok((
        app,
        plugin.upload_handler(upload::handler(shared_dir.into())),
        None,
    ))
}
