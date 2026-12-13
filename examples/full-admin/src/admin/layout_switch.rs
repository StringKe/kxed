//! 顶栏的「布局」菜单：四个 Panel 共用同一批页面，替换路径前缀即可就地切换到另一种布局下的同一页面。

use super::VARIANTS;
use kxed::plugins::livecell::fly::TopbarCtx;
use kxed::plugins::livecell::sdui::{Color, Link, Menu, MenuItem, SchemaRender};
use kxed::plugins::livecell::{RenderCtx, RenderSink};

pub fn item(
    current: &'static str,
) -> impl Fn(&RenderCtx<'_>, &TopbarCtx<'_>, &mut RenderSink<'_>) + Send + Sync + 'static {
    move |ctx, topbar, sink| {
        let rest = topbar.return_to().strip_prefix(current).unwrap_or_default();
        let items = VARIANTS.iter().map(|variant| {
            let label = if variant.base == current {
                format!("{}（当前）", variant.name)
            } else {
                variant.name.to_owned()
            };
            MenuItem::link(Link::make(label, format!("{}{rest}", variant.base)).external())
        });
        sink.render(
            ctx.render(
                Menu::make("布局")
                    .key("layout-switch")
                    .color(Color::Default)
                    .ghost()
                    .items(items),
            ),
        );
    }
}
