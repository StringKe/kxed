mod access;
mod broadcast;
mod config;
mod page;
#[cfg(not(feature = "object-store"))]
mod upload;

use kxed::config::ConfigRepository;
use kxed::plugins::livecell::{LivecellPlugin, UploadTokenKey};
use kxed::prelude::*;
use page::ClusterPage;

/// 上传处理器与页面的 token 密钥取自配置，所以 LivecellPlugin 在 `plugins_with` 里读完配置再构造；
/// 预检不执行 `livecell`，配置错误由 section 校验在预检与 start 里给出同一结论。
#[kxed::main]
async fn main() -> kxed::Result<()> {
    let app = App::new().config(access::loader()?);
    upload_store(access::install(app))
        .routes(broadcast::install)
        .plugins_with(livecell)
        .run()
        .await
}

async fn livecell(config: ConfigRepository) -> kxed::Result<(LivecellPlugin,)> {
    let (plugin, token_key) = uploads(LivecellPlugin::new(), &config)?;
    #[cfg(not(feature = "object-store"))]
    let upload_dir = Some(
        config
            .config::<config::LivecellClusterConfig>()?
            .shared_dir
            .clone()
            .into(),
    );
    #[cfg(feature = "object-store")]
    let upload_dir = None;
    Ok((plugin.page("/", move || {
        ClusterPage::new(token_key.clone(), upload_dir.clone())
    })?,))
}

type Uploads = (LivecellPlugin, UploadTokenKey);

/// 对象存储全集群可读，桶与凭据取自 `object_store.s3`；应用自己读 `livecell.uploads` 的密钥，`uses_config` 让预检校验它的取值，`app.key` 与 `token_key` 都没配由 start 判定。
#[cfg(feature = "object-store")]
fn upload_store(app: App) -> App {
    use kxed::plugins::livecell::ObjectStoreUploadConfig;
    use kxed::plugins::object_store::ObjectStorePlugin;
    app.plugin(ObjectStorePlugin::new())
        .uses_config::<ObjectStoreUploadConfig>()
}

#[cfg(feature = "object-store")]
fn uploads(plugin: LivecellPlugin, repository: &ConfigRepository) -> kxed::Result<Uploads> {
    use kxed::crypto::AppConfig;
    use kxed::plugins::livecell::ObjectStoreUploadConfig;
    let token_key = repository
        .config::<ObjectStoreUploadConfig>()?
        .signing_key(&*repository.config::<AppConfig>()?)?;
    Ok((plugin.with_object_store_uploads(), token_key))
}

#[cfg(not(feature = "object-store"))]
fn upload_store(app: App) -> App {
    app
}

#[cfg(not(feature = "object-store"))]
fn uploads(plugin: LivecellPlugin, repository: &ConfigRepository) -> kxed::Result<Uploads> {
    let config = repository.config::<config::LivecellClusterConfig>()?;
    let token_key = config
        .upload_token_key()
        .ok_or("livecell_cluster.upload_token_secret is checked when the section is read")?;
    let handler = upload::handler(config.shared_dir.clone().into(), token_key.clone());
    Ok((plugin.with_upload_handler(handler), token_key))
}
