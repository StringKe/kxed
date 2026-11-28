//! 上传：字节只在内存里算出大小与类型就丢弃，不落盘，单个文件限 1 MB。处理器注册在站点的 LivecellPlugin 上。

use super::Demo;
use kxed::plugins::livecell::elements::{HtmlP, ToHtml};
use kxed::plugins::livecell::sdui::*;
use kxed::plugins::livecell::{UploadHandler, UploadLocality, UploadRequest, UploadedFile};
use kxed::serde_json::Value;

const FILE: &str = include_str!("livecell_upload.rs");

/// 示例页面的上传上限：超过它的文件在浏览器里就被拒绝，服务端处理器再按这个数复核一次。
const LIMIT: u64 = 1_000_000;

pub const DEMOS: &[Demo] = &[Demo::live("livecell/upload", FILE, || {
    ComponentBox::new(Probe::default())
})];

/// 不保存任何字节：回执只带名字、大小与服务端按内容判定的类型，所以任何节点都能处理上传，对集群来说是共享的。
pub fn handler() -> UploadHandler {
    UploadHandler::new(|request: UploadRequest| async move {
        let size = request.bytes.len() as u64;
        if size > LIMIT {
            return Err(LiveError::invalid("示例只接受不超过 1 MB 的文件。"));
        }
        Ok(UploadedFile {
            token: format!("probe:{}", request.page),
            name: request.name,
            content_type: request.content_type,
            size,
        })
    })
    .locality(UploadLocality::Shared)
}

// demo: livecell/upload
#[derive(Default)]
struct Probe {
    file: Option<Value>,
}

impl LiveComponent for Probe {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target != "field:probe_file" {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        self.file = Some(event.payload["value"].clone()).filter(|file| file.is_object());
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let summary = match &self.file {
            Some(file) => format!(
                "{} · {} 字节 · {}",
                file["name"].as_str().unwrap_or_default(),
                file["size"],
                file["content_type"].as_str().unwrap_or_default()
            ),
            None => "未选择文件".to_owned(),
        };
        Html::fragment([
            ctx.render(
                FileUpload::make("probe_file")
                    .label("不超过 1 MB 的文件")
                    .max_size(1_000_000)
                    .unverified_tokens(),
            ),
            HtmlP::new().child(Html::text(&summary)).to_html(),
        ])
    }
}
// end
