//! Panel 下没有登记的地址：外壳与导航照常渲染，主体是「页面不存在」结果页，返回入口指向 Panel 首页。
//! 兜底页与其他页面走同一套准入，未登录或无权的访客先被拒，不会借它探测地址。

use super::hook_runtime::wrap_error_page;
use super::{Entry, Factory, Shared};
use crate::fly::i18n::{builtin, msg, text};
use crate::fly::ResourceRoutes;
use crate::sdui::{
    Closure, Color, ComponentBox, Link, LiveComponent, LiveError, MountCtx, RenderCtx, RenderSink,
    ResolvedItem, ResultView, RouteSkeleton, Schema, SchemaRender,
};
use std::sync::Arc;

const TAIL: &str = "{*not_found}";

/// 兜底条目的登记路径以通配尾段结尾；它的页面同样不进多标签页栏。
pub(super) fn is_entry(path: &str) -> bool {
    path.ends_with(TAIL)
}

/// base 下第一段已经是参数的 Panel 自己接管了全部子地址，再放一个尾段通配会与它冲突；根路径 Panel 也不兜底，免得吞掉同级的其他页面。
pub(super) fn entry(base: &str, entries: &[Entry]) -> Option<Entry> {
    let base = base.trim_end_matches('/');
    if base.is_empty() {
        return None;
    }
    let prefix = format!("{base}/");
    let owned = entries.iter().any(|entry| {
        entry
            .path
            .strip_prefix(&prefix)
            .and_then(|rest| rest.split('/').next())
            .is_some_and(|segment| segment.starts_with('{'))
    });
    if owned {
        return None;
    }
    let home = base.to_string();
    let factory: Factory = Arc::new(move |ctx, _| {
        let home = ResourceRoutes::new(&home)
            .bind(ctx)
            .ok_or_else(|| LiveError::not_found("Panel route parameter is missing"))?
            .index();
        let title = text(&ctx.language(), "fly-page-not-found", &[]);
        Ok(ComponentBox::new(NotFound { home, title }))
    });
    Some(Entry {
        path: format!("{prefix}{TAIL}"),
        label: None,
        factory,
        visible: None,
        crumb: None,
        group: None,
        skeleton: None,
        cluster: None,
        cluster_root: None,
        has_inner_page: false,
    })
}

/// 页面 mount 报 `NotFound`（记录已删除或编号不存在）时顶替它的结果页：外壳、导航与面包屑照常，返回入口指向所属列表，没有所属列表时回 Panel 首页。通用于全部自定义页面，不依赖具体 Resource。
pub(super) struct Missing {
    title: String,
    message: String,
    back: Closure<String>,
    url: String,
}

impl Missing {
    pub(super) fn new(
        shared: &Shared,
        ctx: &MountCtx<'_>,
        owner: Option<&ResolvedItem>,
        error: &LiveError,
    ) -> Self {
        let home = ResourceRoutes::new(&shared.base)
            .bind(ctx)
            .map_or_else(|| "/".to_string(), |routes| routes.index());
        let current = ctx.path().trim_end_matches('/');
        let (back, url) = match owner {
            Some(owner) if owner.url_path().trim_end_matches('/') != current => {
                let url = owner.url_path().to_string();
                let owner = owner.clone();
                let label = Closure::new(move |ctx| {
                    let name = owner.label_text(ctx);
                    builtin().text_with(ctx, "fly-back-to", &[("resource", name.into())])
                });
                (label, url)
            }
            _ => (msg("fly-back-home"), home),
        };
        Self {
            title: text(&ctx.language(), "fly-record-not-found", &[]),
            message: error.message().to_string(),
            back,
            url,
        }
    }
}

impl LiveComponent for Missing {
    fn title(&self) -> Option<String> {
        Some(self.title.clone())
    }

    fn heading(&self) -> Option<String> {
        self.title()
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let back = Schema::new().component(
            Link::make(self.back.clone(), self.url.clone())
                .button()
                .color(Color::Primary)
                .skeleton(RouteSkeleton::List),
        );
        wrap_error_page(
            &ctx,
            |s| {
                ctx.render(
                    ResultView::not_found()
                        .title(self.title.clone())
                        .subtitle(self.message.clone())
                        .extra(back),
                    s,
                );
            },
            sink,
        );
    }
}

struct NotFound {
    home: String,
    title: String,
}

impl LiveComponent for NotFound {
    fn title(&self) -> Option<String> {
        Some(self.title.clone())
    }

    fn heading(&self) -> Option<String> {
        self.title()
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let back = Schema::new().component(
            Link::make(msg("fly-back-home"), self.home.clone())
                .button()
                .color(Color::Primary),
        );
        // 结果页自己就是页面主体，不再叠一层页面标题。
        wrap_error_page(
            &ctx,
            |s| {
                ctx.render(
                    ResultView::not_found()
                        .subtitle(msg("fly-page-not-found-description"))
                        .extra(back),
                    s,
                );
            },
            sink,
        );
    }
}
