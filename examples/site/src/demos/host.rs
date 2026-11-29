//! 一页文档里正在运行的示例：每个示例是一个装箱的 `LiveComponent`，状态保存在持有它的 DocPage 里。
//! 事件按顺序交给每个示例，返回 `not_found` 的不认这个 target，换下一个；示例之间不共享任何状态。

use super::find;
use crate::library::DemoBlock;
use crate::live::Backend;
use kxed::plugins::livecell::sdui::{
    ComponentBox, ComponentEvent, EventCtx, Html, LiveError, LiveErrorKind, LiveResult, MountCtx,
    RenderCtx, StreamItem, StreamSpec,
};

/// `assets/live.js` 发出的挂载命令、标签页转入后台与回到前台的通知，名字与它保持一致。
const ATTACH: &str = "site_attach";
const PAUSE: &str = "site_pause";
const RESUME: &str = "site_resume";

#[derive(Default)]
pub struct Host {
    running: Vec<(String, ComponentBox)>,
    /// 标签页在后台时不跑流：点赞每 3 秒读 6 个 Resident 并重渲染整页，没人看的页面不该占着 CPU 与容器。
    paused: bool,
}

impl Host {
    /// 按文档里出现的顺序为每个示例建一个新实例；名字不在注册表里的已在启动时被拒绝，这里只跳过。
    pub fn open(blocks: &[DemoBlock], backend: &Backend) -> Self {
        let running = blocks
            .iter()
            .filter_map(|block| find(&block.name).map(|demo| demo.start(backend)))
            .collect();
        Self {
            running,
            paused: false,
        }
    }

    /// 按显式名称清单启动一组交互示例，供组件库总览页直接复用。
    pub fn open_names(names: &[&str], backend: &Backend) -> Self {
        let running = names
            .iter()
            .filter_map(|name| find(name).map(|demo| demo.start(backend)))
            .collect();
        Self {
            running,
            paused: false,
        }
    }

    pub async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        for (_, demo) in &mut self.running {
            demo.mount(ctx).await?;
        }
        Ok(())
    }

    /// 可缓存首屏要读者发出第一条命令才挂载页面，`live.js` 可见时发 ATTACH；
    /// 之后转到后台发 PAUSE 停掉全部流，回到前台发 RESUME，流重新订阅时各自先推一份快照。
    pub fn control(&mut self, event: &ComponentEvent, ctx: &mut EventCtx<'_>) -> bool {
        self.paused = match event.target.as_str() {
            ATTACH | RESUME => false,
            PAUSE => true,
            _ => return false,
        };
        ctx.skip_render();
        true
    }

    pub async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        for (_, demo) in &mut self.running {
            match demo.event(event.clone(), ctx).await {
                Err(error) if error.kind() == LiveErrorKind::NotFound => {}
                other => return other,
            }
        }
        // 页面上没有 live 的字段随下一次点击一起送来：属于只渲染的示例的值，没有谁要处理，也不是错误。
        if event.target.starts_with("field:") {
            return Ok(());
        }
        Err(LiveError::not_found(format!(
            "unknown event {}",
            event.target
        )))
    }

    pub fn streams(&self) -> Vec<StreamSpec> {
        if self.paused {
            return Vec::new();
        }
        self.running
            .iter()
            .flat_map(|(_, demo)| demo.streams())
            .collect()
    }

    /// 流的 key 在整页内唯一，由声明它的那个示例处理。
    pub async fn on_stream(&mut self, item: StreamItem, ctx: &mut EventCtx<'_>) -> LiveResult {
        for (_, demo) in &mut self.running {
            if demo.streams().iter().any(|spec| spec.key() == item.key()) {
                return demo.on_stream(item, ctx).await;
            }
        }
        ctx.skip_render();
        Ok(())
    }

    pub fn render(&self, name: &str, ctx: RenderCtx<'_>) -> Html {
        self.running
            .iter()
            .find(|(running, _)| running == name)
            .map(|(_, demo)| demo.render(ctx))
            .unwrap_or_default()
    }
}
