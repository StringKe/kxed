mod broadcast;
mod config;
mod page;
#[cfg(not(feature = "object-store"))]
mod upload;

use config::LivecellClusterConfig;
use kxed::config::ConfigRepository;
use kxed::plugins::livecell::{LivecellPlugin, UploadTokenKey};
use kxed::prelude::*;
use page::ClusterPage;

/// 上传处理器、页面的 token 密钥与广播路由在构造 App 时就要定下来，所以先读一次配置。
#[kxed::main]
async fn main() -> kxed::Result<()> {
    let repository = ConfigLoader::new().load()?;
    app(&repository)?.run().await
}

fn app(repository: &ConfigRepository) -> kxed::Result<App> {
    let config = repository.section::<LivecellClusterConfig>()?;
    let (app, plugin, token_key) = uploads(App::new(), LivecellPlugin::new(), repository, &config)?;
    let broadcast_token = config.broadcast_token().map(str::to_owned);

    let plugin = plugin.page("/", move || ClusterPage {
        token_key: token_key.clone(),
        ..ClusterPage::default()
    })?;
    let realtime = plugin.runtime();

    Ok(app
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
    _config: &LivecellClusterConfig,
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
    config: &LivecellClusterConfig,
) -> kxed::Result<Uploads> {
    let shared_dir = config.shared_dir.clone();
    if shared_dir.is_empty() {
        return Err("set livecell_cluster.shared_dir (KXED__LIVECELL_CLUSTER__SHARED_DIR) to a cluster-shared directory".into());
    }
    Ok((
        app,
        plugin.upload_handler(upload::handler(shared_dir.into())),
        None,
    ))
}
