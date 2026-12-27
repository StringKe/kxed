//! Affix：把一段内容钉在视口里。粘性模式随滚动吸附在容器边缘，固定模式停在视口一角；两种都只用 CSS 定位，不监听滚动事件，服务端只写一个数字偏移量。

use super::overlay_style;
use crate::sdui::schema::{ClosureCtx, IntoSchema, Schema, SchemaSource};
use crate::sdui::{Lazy, RenderSink, RenderSsr, push_style};

/// 钉住的方式。偏移量以 px 计，写进 `--kxed-affix-offset`，只含数字，不会把外部内容带进 style。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AffixPosition {
    /// 滚动到距视口顶部 `offset` 时吸顶。
    StickyTop(u16),
    /// 滚动到距视口底部 `offset` 时吸底。
    StickyBottom(u16),
    /// 固定在视口右下角（跟随书写方向），默认。
    FixedEnd(u16),
    FixedStart(u16),
}

impl AffixPosition {
    const fn parts(self) -> (&'static str, u16) {
        match self {
            Self::StickyTop(offset) => ("sticky-top", offset),
            Self::StickyBottom(offset) => ("sticky-bottom", offset),
            Self::FixedEnd(offset) => ("fixed-end", offset),
            Self::FixedStart(offset) => ("fixed-start", offset),
        }
    }
}

pub struct Affix {
    schema: SchemaSource,
    position: AffixPosition,
}

impl Affix {
    pub fn make(schema: impl IntoSchema) -> Self {
        Self {
            schema: schema.into_schema(),
            position: AffixPosition::FixedEnd(0),
        }
    }

    pub fn position(mut self, position: AffixPosition) -> Self {
        self.position = position;
        self
    }

    pub fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (mode, offset) = self.position.parts();
        let style = format!("--kxed-affix-offset:{offset}px");
        let body = Lazy::new(|sink: &mut RenderSink<'_>| {
            self.schema.get(ctx).render(ctx, sink);
        });
        crate::view! {
            <div class="kxed-affix-container" data-affix={mode} style={style.as_str()}>{body}</div>
        }
        .render_to(sink);
        push_style(sink, overlay_style());
    }
}

impl Default for Affix {
    fn default() -> Self {
        Self::make(Schema::new())
    }
}

crate::sdui::schema::impl_schema_render!(Affix);
