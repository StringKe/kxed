//! 文档里的实时示例。示例的源码只写在 `demos/` 下的 Rust 文件里，文档用 `rust demo=<主题>/<名字>` 代码块展示同一段文字，站点在代码块上方运行它：预览由当前 DocPage 渲染真实的 SDUI 与 Livecell 组件，状态与事件都走框架自己的机制。
//! 写法与登记见 `examples/site/README.md` 的「实时示例」。

mod host;

mod backend_cron;
mod backend_event;
mod backend_presence;
mod backend_resident;
mod backend_rpc;
mod backend_task;
mod component_field;
mod livecell_counter;
mod livecell_page;
mod livecell_upload;
mod sdui_actions;
mod sdui_charts;
mod sdui_data;
mod sdui_detail;
mod sdui_display;
mod sdui_fields;
mod sdui_layout;
mod sdui_pickers;

pub use host::Host;
pub use livecell_upload::handler as upload_handler;

use crate::library::Library;
use crate::live::{Backend, Live};
use kxed::plugins::livecell::sdui::{ComponentBox, Html, LiveComponent, RenderCtx};
use kxed::prelude::App;
use std::collections::HashSet;

/// 示例的两种形态：只渲染的函数（交互全在浏览器里），或带状态与事件的组件。
enum Build {
    View(fn(RenderCtx<'_>) -> Html),
    Live(fn() -> ComponentBox),
    /// 要调用 kxed 能力的示例：拿到页面共用的 `Backend`。
    Backend(fn(&Backend) -> ComponentBox),
}

pub struct Demo {
    pub name: &'static str,
    /// 定义这个示例的源文件全文，`source` 从里面按标记截取。
    file: &'static str,
    build: Build,
}

impl Demo {
    pub const fn view(
        name: &'static str,
        file: &'static str,
        render: fn(RenderCtx<'_>) -> Html,
    ) -> Self {
        Self {
            name,
            file,
            build: Build::View(render),
        }
    }

    pub const fn live(name: &'static str, file: &'static str, make: fn() -> ComponentBox) -> Self {
        Self {
            name,
            file,
            build: Build::Live(make),
        }
    }

    pub const fn backend(
        name: &'static str,
        file: &'static str,
        make: fn(&Backend) -> ComponentBox,
    ) -> Self {
        Self {
            name,
            file,
            build: Build::Backend(make),
        }
    }

    pub(crate) fn start(&self, backend: &Backend) -> (String, ComponentBox) {
        let component = match self.build {
            Build::View(render) => ComponentBox::new(View(render)),
            Build::Live(make) => make(),
            Build::Backend(make) => make(backend),
        };
        (self.name.to_owned(), component)
    }

    /// 文档代码块必须逐字等于它：源文件里 `// demo: <名字>` 到 `// end` 之间的行。
    pub fn source(&self) -> String {
        let start = format!("// demo: {}", self.name);
        self.file
            .lines()
            .skip_while(|line| line.trim_end() != start)
            .skip(1)
            .take_while(|line| line.trim_end() != "// end")
            .collect::<Vec<_>>()
            .join("\n")
    }
}

struct View(fn(RenderCtx<'_>) -> Html);

impl LiveComponent for View {
    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        (self.0)(ctx)
    }
}

const TOPICS: [&[Demo]; 18] = [
    backend_cron::DEMOS,
    backend_event::DEMOS,
    backend_presence::DEMOS,
    backend_resident::DEMOS,
    backend_rpc::DEMOS,
    backend_task::DEMOS,
    component_field::DEMOS,
    livecell_counter::DEMOS,
    livecell_page::DEMOS,
    livecell_upload::DEMOS,
    sdui_actions::DEMOS,
    sdui_charts::DEMOS,
    sdui_data::DEMOS,
    sdui_detail::DEMOS,
    sdui_display::DEMOS,
    sdui_fields::DEMOS,
    sdui_layout::DEMOS,
    sdui_pickers::DEMOS,
];

/// 后端示例要接进 App 的部分：共用状态、在线连接与站点自己的计划。
/// Task、Event、Resident 与 procedure 由各自的属性宏声明即登记，这里不用再写。
pub fn backend(app: App, live: &Live) -> App {
    app.provide(live.clone())
        .ws("/live/ws", backend_presence::viewers)
        .cron(backend_cron::SCHEDULE, backend_cron::Heartbeat)
}

pub fn all() -> impl Iterator<Item = &'static Demo> {
    TOPICS.into_iter().flatten()
}

pub fn find(name: &str) -> Option<&'static Demo> {
    all().find(|demo| demo.name == name)
}

/// 已发布文档里的每个 `demo=` 代码块都要在注册表里且逐字等于示例源码，同一页里一个示例只出现一次，否则页面上的事件分不出归谁。
pub fn verify(library: &Library) -> Result<(), String> {
    for doc in library.pages() {
        let mut seen = HashSet::new();
        for block in &doc.demos {
            let Some(demo) = find(&block.name) else {
                return Err(format!(
                    "site: {} has a demo block named {}, which is not registered under src/demos",
                    doc.route, block.name
                ));
            };
            if block.code != demo.source() {
                return Err(format!("site: {} shows {} but its code differs from the source in src/demos; copy it from there", doc.route, block.name));
            }
            if !seen.insert(block.name.as_str()) {
                return Err(format!(
                    "site: {} shows the demo {} twice",
                    doc.route, block.name
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod harness;
#[cfg(test)]
mod host_tests;
#[cfg(test)]
mod tests;
