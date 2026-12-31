//! `Section` 作为仪表盘部件：标题带与白面板总由分节自己画，加载中与失败时正文换成状态说明。

use super::Section;
use crate::sdui::RenderSink;
use crate::sdui::schema::{Closure, ClosureCtx, SchemaSlot};
use crate::sdui::widgets::{Frame, Widget, WidgetChrome};
use std::sync::Arc;

impl Section {
    /// 只带标题带声明的分节，正文是外壳给的状态说明。
    fn frame(&self) -> Frame {
        let key = self.key.clone();
        let heading = self.heading.clone();
        let icon = self.icon.clone();
        let show_heading = self.show_heading;
        let heading_badge = self.heading_badge.clone();
        let heading_note = self.heading_note.clone();
        let description = self.description.clone();
        let description_inline = self.description_inline;
        let header = self.header.clone();
        let header_actions = self.header_actions.clone();
        let surface = self.surface.clone();
        let compact = self.compact.clone();
        Arc::new(move |ctx, body, sink| {
            let mut section = Section::make(heading.clone())
                .columns(1)
                .surface(surface.clone())
                .compact_if(compact.clone())
                .child(SchemaSlot::raw_html(body));
            section.key = key.clone();
            section.icon = icon.clone();
            section.show_heading = show_heading;
            section.heading_badge = heading_badge.clone();
            section.heading_note = heading_note.clone();
            section.description = description.clone();
            section.description_inline = description_inline;
            section.header = header.clone();
            section.header_actions = header_actions.clone();
            section.render_with_context(ctx, sink);
        })
    }
}

impl Widget for Section {
    /// 跨度取声明过的最大一档，没有声明时占满整行。
    fn chrome(&self) -> &WidgetChrome {
        self.chrome.get_or_init(|| {
            let span = self.span.clone();
            let chrome = WidgetChrome::self_framed(self.frame())
                .visible(self.visible.clone())
                .column_span(Closure::new(move |ctx| {
                    if span.is_full(ctx) {
                        return u8::MAX;
                    }
                    [&span.base, &span.small, &span.medium, &span.large]
                        .into_iter()
                        .flatten()
                        .map(|tier| tier.get(ctx))
                        .max()
                        .map_or(u8::MAX, |columns| u8::try_from(columns).unwrap_or(u8::MAX))
                }));
            // 标题只供日志认卡片，页面上的标题带由分节画。
            if self.show_heading {
                chrome.heading(self.heading.clone())
            } else {
                chrome
            }
        })
    }

    fn body(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        self.render_with_context(ctx, sink);
    }
}
