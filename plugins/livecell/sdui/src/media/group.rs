//! `AvatarGroup`：头像堆叠，超出 `max` 的部分折成一个 `+k` 徽标；徽标外的 SDUI Tooltip
//! 列出被折叠的名字，悬停、键盘聚焦或读屏都能确认折叠了谁。

use super::{media_style, Avatar, AVATAR, AVATAR_GROUP, AVATAR_MORE, AVATAR_SQUARE};
use crate::schema::{ClosureCtx, SchemaComponent, Size};
use crate::{Html, HtmlDiv, HtmlSpan, ToHtml, Tooltip};

pub struct AvatarGroup {
    avatars: Vec<Avatar>,
    max: Option<usize>,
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
        }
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

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let total = self.avatars.len();
        let shown = self.max.unwrap_or(total).min(total);
        let mut root = HtmlDiv::new().class(AVATAR_GROUP.default_classes());
        for avatar in &self.avatars[..shown] {
            root = root.child(avatar.render_with_context(ctx));
        }
        if shown < total {
            root = root.child(self.overflow_badge(ctx, shown));
        }
        root.to_html().style(media_style())
    }

    fn overflow_badge(&self, ctx: &ClosureCtx<'_>, shown: usize) -> Html {
        let overflow = &self.avatars[shown..];
        let labels: Vec<String> = overflow
            .iter()
            .map(|avatar| avatar.resolved_label(ctx))
            .collect();
        let summary = format!("+{} more: {}", overflow.len(), labels.join(", "));
        let size = self
            .avatars
            .first()
            .map_or(Size::Md, |avatar| avatar.size.get(ctx));
        let circle = self.avatars.first().is_none_or(|avatar| avatar.circle);
        let mut badge = HtmlSpan::new()
            .class(AVATAR.default_classes())
            .class(AVATAR_MORE.default_classes())
            .child(Html::text(&format!("+{}", overflow.len())));
        if let Some(size) = size.data_value() {
            badge = badge.data(Size::DATA, size);
        }
        if !circle {
            badge = badge.class(AVATAR_SQUARE.default_classes());
        }
        Tooltip::html(summary, badge.to_html())
            .focusable()
            .render_schema(ctx)
    }
}

impl SchemaComponent for AvatarGroup {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        self.render_with_context(context)
    }
}
