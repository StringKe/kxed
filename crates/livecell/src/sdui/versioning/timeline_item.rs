//! `VersionItem` 单条版本卡片：展示版本号标签、语义状态徽章、变更说明、操作者、绝对时间+相对提示、标签 chips、A/B 对比选择与单行动作槽。

use super::status::VersionStatus;
use crate::sdui::schema::{ClosureCtx, SchemaComponent, SchemaNode, Size};
use crate::sdui::{
    icons, view, Badge, BadgeVariant, Button, Color, Lazy, RenderSink, RenderSsr, Tag, TimeDisplay,
    Variant,
};

/// 版本时间线中的单条版本记录。
pub struct VersionItem {
    id: String,
    version_label: String,
    status: VersionStatus,
    summary: String,
    author: Option<String>,
    created_at: Option<String>,
    relative_hint: Option<String>,
    tags: Vec<String>,
    active: bool,
    compare_base: bool,
    compare_target: bool,
    preview_action: Option<String>,
    compare_select_action: Option<String>,
    actions: Vec<SchemaNode>,
}

impl VersionItem {
    pub fn make(
        id: impl Into<String>,
        version_label: impl Into<String>,
        status: VersionStatus,
    ) -> Self {
        Self {
            id: id.into(),
            version_label: version_label.into(),
            status,
            summary: String::new(),
            author: None,
            created_at: None,
            relative_hint: None,
            tags: Vec::new(),
            active: false,
            compare_base: false,
            compare_target: false,
            preview_action: None,
            compare_select_action: None,
            actions: Vec::new(),
        }
    }

    pub fn summary(mut self, summary: impl Into<String>) -> Self {
        self.summary = summary.into();
        self
    }

    pub fn author(mut self, author: impl Into<String>) -> Self {
        let author = author.into();
        self.author = (!author.is_empty()).then_some(author);
        self
    }

    /// 传入 RFC 3339 UTC 时间字符串，通过 `TimeDisplay::iso` 输出带时区提示的 `<time>`。
    pub fn created_at(mut self, iso: impl Into<String>) -> Self {
        let iso = iso.into();
        self.created_at = (!iso.is_empty()).then_some(iso);
        self
    }

    /// 可选的相对时间提示（如「3 分钟前」），与绝对时间并列展示。
    pub fn relative_hint(mut self, hint: impl Into<String>) -> Self {
        let hint = hint.into();
        self.relative_hint = (!hint.is_empty()).then_some(hint);
        self
    }

    pub fn tag(mut self, tag: impl Into<String>) -> Self {
        self.tags.push(tag.into());
        self
    }

    pub fn tags(mut self, tags: impl IntoIterator<Item = String>) -> Self {
        self.tags.extend(tags);
        self
    }

    pub fn with_active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn with_compare_base(mut self, selected: bool) -> Self {
        self.compare_base = selected;
        self
    }

    pub fn with_compare_target(mut self, selected: bool) -> Self {
        self.compare_target = selected;
        self
    }

    pub fn preview_action(mut self, action: impl Into<String>) -> Self {
        self.preview_action = Some(action.into());
        self
    }

    pub fn compare_select_action(mut self, action: impl Into<String>) -> Self {
        self.compare_select_action = Some(action.into());
        self
    }

    pub fn action(mut self, action: impl SchemaComponent) -> Self {
        self.actions.push(SchemaNode::component(action));
        self
    }

    pub fn actions(mut self, actions: impl IntoIterator<Item = SchemaNode>) -> Self {
        self.actions.extend(actions);
        self
    }

    pub(super) fn render(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let dot_class = format!("kxed-version-dot {}", self.status.color().class());
        let active_attr = self.active.then_some("true");
        let compare_role = if self.compare_base {
            Some("base")
        } else if self.compare_target {
            Some("target")
        } else {
            None
        };
        let id_arg = vec![serde_json::Value::String(self.id.clone())];

        view! {
            <li
                class="kxed-version-item"
                data-version-id={&self.id}
                data-version-status={self.status.token()}
                data-kxed-active={active_attr}
                data-compare-role={compare_role}
            >
                <div class="kxed-version-rail" aria-hidden="true">
                    <span class={&dot_class}></span>
                </div>
                <article class="kxed-version-card">
                    <div class="kxed-version-header">
                        <div class="kxed-version-identity">
                            <span class="kxed-version-tag">{&self.version_label}</span>
                            {Lazy::new(|s| self.status.badge(ctx).render_schema(ctx, s))}
                            @if self.compare_base {
                                {Lazy::new(|s| {
                                    Badge::make(ctx.sdui("sdui-versioning-compare-base-tag"))
                                        .color(Color::Info)
                                        .variant(BadgeVariant::Outline)
                                        .size(Size::Xs)
                                        .render_schema(ctx, s);
                                })}
                            }
                            @if self.compare_target {
                                {Lazy::new(|s| {
                                    Badge::make(ctx.sdui("sdui-versioning-compare-target-tag"))
                                        .color(Color::Info)
                                        .variant(BadgeVariant::Filled)
                                        .size(Size::Xs)
                                        .render_schema(ctx, s);
                                })}
                            }
                        </div>
                        <div class="kxed-version-actions">
                            {Lazy::new(|s| {
                                if let Some(action) = &self.compare_select_action {
                                    let variant = if self.compare_base || self.compare_target {
                                        Variant::Light
                                    } else {
                                        Variant::Subtle
                                    };
                                    Button::make(ctx.sdui("sdui-versioning-compare-select"))
                                        .action(action.clone())
                                        .arguments(id_arg.clone())
                                        .icon(icons::layers())
                                        .variant(variant)
                                        .size(Size::CompactXs)
                                        .render_with_context(ctx, s);
                                }
                                if let Some(action) = &self.preview_action {
                                    Button::make(ctx.sdui("sdui-versioning-preview"))
                                        .action(action.clone())
                                        .arguments(id_arg.clone())
                                        .icon(icons::eye())
                                        .variant(Variant::Subtle)
                                        .size(Size::CompactXs)
                                        .render_with_context(ctx, s);
                                }
                                for node in &self.actions {
                                    node.render(ctx, s);
                                }
                            })}
                        </div>
                    </div>
                    @if !self.summary.is_empty() {
                        <p class="kxed-version-summary">{&self.summary}</p>
                    }
                    <div class="kxed-version-meta">
                        @if let Some(ref author) = self.author {
                            <span class="kxed-version-meta-item">
                                {icons::user()}
                                <span>{author}</span>
                            </span>
                        }
                        @if let Some(ref created_at) = self.created_at {
                            <span class="kxed-version-meta-item">
                                {icons::clock()}
                                {TimeDisplay::iso(created_at.clone())}
                                @if let Some(ref relative) = self.relative_hint {
                                    <span>{"("}{relative}{")"}</span>
                                }
                            </span>
                        }
                    </div>
                    @if !self.tags.is_empty() {
                        <div class="kxed-version-tags">
                            {Lazy::new(|s| {
                                for tag in &self.tags {
                                    Tag::make(tag.clone())
                                        .size(Size::Xs)
                                        .render_schema(ctx, s);
                                }
                            })}
                        </div>
                    }
                </article>
            </li>
        }
        .render_to(sink);
    }
}
