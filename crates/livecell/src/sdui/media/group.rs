//! `AvatarGroup`：头像堆叠，超出 `max` 的部分折成一个 `+k` 徽标；徽标外的 SDUI Tooltip 列出被折叠的名字，悬停、键盘聚焦或读屏都能确认折叠了谁。

use super::{media_style, Avatar, AVATAR, AVATAR_GROUP, AVATAR_MORE, AVATAR_SQUARE};
use crate::sdui::overlay::hashed_key;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, SchemaComponent, Size};
use crate::sdui::{push_style, render_to_string, MessageArg, RenderSink, Tooltip};

pub struct AvatarGroup {
    avatars: Vec<Avatar>,
    max: Option<usize>,
    key: Option<Closure<String>>,
}

impl Default for AvatarGroup {
    fn default() -> Self {
        Self::make()
    }
}

impl AvatarGroup {
    pub fn make() -> Self {
        Self {
            avatars: Vec::new(),
            max: None,
            key: None,
        }
    }

    /// 折叠徽标说明的 id 来源。缺省按 ctx 名字与整组成员导出，成员不同的两组 id 不同；同一页放两组成员完全相同的头像（列表每一行的同一批协作者）时按行键或序号给出 key。
    pub fn key(mut self, key: impl IntoClosure<String>) -> Self {
        self.key = Some(key.into_closure());
        self
    }

    pub fn avatar(mut self, avatar: Avatar) -> Self {
        self.avatars.push(avatar);
        self
    }

    pub fn avatars(mut self, avatars: impl IntoIterator<Item = Avatar>) -> Self {
        self.avatars.extend(avatars);
        self
    }

    /// 最多显示这么多个头像，其余折成一个 `+k` 徽标；不设置时全部显示。
    pub fn max(mut self, max: usize) -> Self {
        self.max = Some(max);
        self
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let total = self.avatars.len();
        let shown = self.max.unwrap_or(total).min(total);
        sink.buf.push_static("<div class=\"");
        sink.buf.push_attr_escaped(AVATAR_GROUP.default_classes());
        sink.buf.push_static("\">");
        for avatar in &self.avatars[..shown] {
            avatar.render_with_context(ctx, sink);
        }
        if shown < total {
            self.overflow_badge(ctx, shown, sink);
        }
        sink.buf.push_static("</div>");
        push_style(sink, media_style());
    }

    fn overflow_badge(&self, ctx: &ClosureCtx<'_>, shown: usize, sink: &mut RenderSink<'_>) {
        let overflow = &self.avatars[shown..];
        let labels: Vec<String> = overflow
            .iter()
            .map(|avatar| avatar.resolved_label(ctx))
            .collect();
        let summary = ctx.sdui_with(
            "sdui-avatar-more",
            &[
                ("count", MessageArg::Number(overflow.len() as f64)),
                ("names", MessageArg::Text(labels.join(", "))),
            ],
        );
        let size = self
            .avatars
            .first()
            .map_or(Size::Md, |avatar| avatar.size.get(ctx));
        let circle = self.avatars.first().is_none_or(|avatar| avatar.circle);
        let badge_html = render_to_string(|badge_sink| {
            badge_sink.buf.push_static("<span class=\"");
            badge_sink.buf.push_attr_escaped(AVATAR.default_classes());
            badge_sink.buf.push_static(" ");
            badge_sink
                .buf
                .push_attr_escaped(AVATAR_MORE.default_classes());
            if !circle {
                badge_sink.buf.push_static(" ");
                badge_sink
                    .buf
                    .push_attr_escaped(AVATAR_SQUARE.default_classes());
            }
            badge_sink.buf.push_static("\"");
            if let Some(size) = size.data_value() {
                badge_sink.buf.push_static(" data-");
                badge_sink.buf.push_static(Size::DATA);
                badge_sink.buf.push_static("=\"");
                badge_sink.buf.push_attr_escaped(size);
                badge_sink.buf.push_static("\"");
            }
            badge_sink.buf.push_static(">+");
            badge_sink.buf.push_usize(overflow.len());
            badge_sink.buf.push_static("</span>");
        });
        Tooltip::raw_html(summary, badge_html)
            .key(format!("avatar-group-{}", self.tooltip_key(ctx)))
            .focusable()
            .render_schema(ctx, sink);
    }

    fn tooltip_key(&self, ctx: &ClosureCtx<'_>) -> String {
        if let Some(key) = &self.key {
            return hashed_key(&key.get(ctx));
        }
        let mut members = ctx.name().to_string();
        for avatar in &self.avatars {
            members.push('\u{0}');
            members.push_str(&avatar.resolved_label(ctx));
        }
        hashed_key(&members)
    }
}

crate::sdui::schema::impl_schema_render!(AvatarGroup);
