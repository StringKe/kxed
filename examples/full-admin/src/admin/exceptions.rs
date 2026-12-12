//! 异常页演示：403、404、500 三种结果页挂在导航里，可以直接打开看样式与返回入口。
//! 真实的无权、找不到与服务出错由 Fly 与 host 自己渲染同一个 `ResultView`。

use kxed::plugins::livecell::sdui::{Color, Link, ResultView, RouteSkeleton, Schema, SchemaRender};
use kxed::plugins::livecell::{LiveComponent, RenderCtx, RenderSink};

pub const FORBIDDEN: &str = "/exceptions/403";
pub const NOT_FOUND: &str = "/exceptions/404";
pub const SERVER_ERROR: &str = "/exceptions/500";

#[derive(Clone, Copy)]
enum Kind {
    Forbidden,
    NotFound,
    ServerError,
}

pub struct Exception {
    kind: Kind,
    home: &'static str,
}

impl Exception {
    pub fn forbidden(home: &'static str) -> Self {
        Self {
            kind: Kind::Forbidden,
            home,
        }
    }

    pub fn not_found(home: &'static str) -> Self {
        Self {
            kind: Kind::NotFound,
            home,
        }
    }

    pub fn server_error(home: &'static str) -> Self {
        Self {
            kind: Kind::ServerError,
            home,
        }
    }

    fn caption(&self) -> &'static str {
        match self.kind {
            Kind::Forbidden => "403 无权访问",
            Kind::NotFound => "404 页面不存在",
            Kind::ServerError => "500 服务出错",
        }
    }
}

impl LiveComponent for Exception {
    fn title(&self) -> Option<String> {
        Some(self.caption().to_owned())
    }

    fn heading(&self) -> Option<String> {
        self.title()
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let back = Schema::new().component(
            Link::make("返回工作台", self.home)
                .skeleton(RouteSkeleton::Dashboard)
                .button()
                .color(Color::Primary),
        );
        let view = match self.kind {
            Kind::Forbidden => ResultView::forbidden()
                .subtitle("你的角色没有打开这个页面的权限，需要时请店长在成员管理里调整角色。"),
            Kind::NotFound => {
                ResultView::not_found().subtitle("链接可能已经失效，或者这条记录已被删除。")
            }
            Kind::ServerError => {
                ResultView::server_error().subtitle("服务暂时出错，已记录日志，请稍后重试。")
            }
        };
        ctx.render(view.extra(back), sink);
    }
}
