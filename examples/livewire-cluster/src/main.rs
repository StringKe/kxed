mod page;

use kxed::plugins::livewire::{LivewirePlugin, UploadHandler, UploadedFile};
use kxed::prelude::*;
use kxed::RuntimeConfig;
use page::ClusterPage;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    let repository = ConfigLoader::new().load()?;
    let runtime_config = RuntimeConfig::from_repository(repository)?;

    let shared_dir =
        std::env::var("KXED_EXAMPLE_SHARED_DIR").unwrap_or_else(|_| "./shared_uploads".to_string());

    let plugin = LivewirePlugin::new()
        .upload_handler(UploadHandler::new(move |request| {
            let dir = shared_dir.clone();
            async move {
                // 生产环境应使用对象存储（S3/OSS）、共享卷（NFS/EFS）或集中存储；
                // 示例通过环境变量指定的本地共享目录支撑跨节点文件落盘与读取。
                std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
                let filename = format!("{}-{}", request.page, request.name);
                let target_path = std::path::Path::new(&dir).join(&filename);
                std::fs::write(&target_path, &request.bytes).map_err(|err| err.to_string())?;
                let size = request.bytes.len() as u64;
                Ok(UploadedFile {
                    token: format!("shared:{filename}"),
                    name: request.name,
                    content_type: request.content_type,
                    size,
                })
            }
        }))
        .page("/", ClusterPage::default)?;

    App::new()
        .runtime_config(runtime_config)
        .plugin(plugin)
        .run()
        .await
}
