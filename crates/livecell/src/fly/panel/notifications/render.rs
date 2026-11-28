//! 铃铛与 Drawer 的 HTML。铃铛是 Drawer 的触发按钮，未读数写在按钮的徽标里，可访问名带上未读条数；
//! Drawer 区分取数中、没有通知、读取失败与列表四种状态，失败给出重试。

use super::inbox::{Inbox, List, ACTION_MORE, ACTION_READ, ACTION_READ_ALL, ACTION_RETRY, DRAWER};
use super::PanelNotification;
use crate::sdui::elements::{HtmlDiv, HtmlP, ToHtml};
use crate::sdui::widgets::iso_utc;
use crate::sdui::{
    ActionChrome, Badge, Button, Closure, ClosureCtx, Color, Drawer, EmptyState, Html, Link,
    MessageArg, RenderCtx, Schema, SchemaComponent, SchemaRender, Size, StatusView, Timeline,
    TimelineItem, Variant, ViewState,
};
use serde_json::json;

/// 铃铛图标，与文字同高，颜色跟随按钮文字色。
const BELL: &str = "<svg viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"><path d=\"M10 5a2 2 0 1 1 4 0a7 7 0 0 1 4 6v3a4 4 0 0 0 2 3h-16a4 4 0 0 0 2 -3v-3a7 7 0 0 1 4 -6\"/><path d=\"M9 17v1a3 3 0 0 0 6 0v-1\"/></svg>";

/// 徽标最多写到 99，更多写 `99+`，与 SDUI `Indicator` 的缺省上限一致。
const BADGE_MAX: u64 = 99;

/// 已经渲染好的一段 HTML 放进 schema。
struct Markup(Html);

impl SchemaComponent for Markup {
    fn render_schema(&self, _: &ClosureCtx<'_>) -> Html {
        self.0.clone()
    }
}

impl Inbox {
    pub(in crate::fly::panel) fn render(&self, ctx: &RenderCtx<'_>) -> Html {
        let title = crate::fly::i18n::text(ctx, "fly-notifications-title", &[]);
        let unread = self.unread.filter(|count| *count > 0);
        let label = match unread {
            Some(count) => {
                let count = MessageArg::from(i64::try_from(count).unwrap_or(i64::MAX));
                crate::fly::i18n::text(ctx, "fly-notifications-unread", &[("count", count)])
            }
            None => title.clone(),
        };
        let mut trigger = ActionChrome::new(label);
        trigger.icon = Some(Closure::value(Html::dangerously_from_raw(BELL)));
        trigger.hidden_label = Closure::value(true);
        trigger.tooltip = Some(Closure::value(title.clone()));
        trigger.variant = Closure::value(Variant::Ghost);
        if let Some(count) = unread {
            let text = if count > BADGE_MAX {
                format!("{BADGE_MAX}+")
            } else {
                count.to_string()
            };
            trigger.badge = Some(Closure::value(text));
            trigger.badge_color = Some(Closure::value(Color::Danger));
        }
        let mut drawer = Drawer::make(DRAWER)
            .heading(title)
            .live()
            .trigger_chrome(trigger)
            .schema(Schema::new().component(Markup(self.body(ctx))));
        let listed = matches!(&self.list, List::Ready { items, .. } if !items.is_empty());
        if unread.is_some() || listed {
            let read_all = crate::fly::i18n::text(ctx, "fly-notifications-read-all", &[]);
            let mut button = Button::make(read_all);
            // 全部读完后按钮留在原处、只是不可用：拿着焦点的元素被移除时焦点落到 body，Escape 就关不了 Drawer。
            button = match unread {
                Some(_) => button.action(ACTION_READ_ALL.to_owned()),
                None => button
                    .extra_attribute("aria-disabled", "true")
                    .extra_attribute("data-kxed-disabled", ""),
            };
            drawer = drawer.footer(Schema::new().component(button));
        }
        ctx.render(drawer)
    }

    fn body(&self, ctx: &RenderCtx<'_>) -> Html {
        let state = match &self.list {
            List::Idle => ViewState::Loading,
            List::Failed => {
                ViewState::Error(crate::fly::i18n::text(ctx, "fly-notifications-failed", &[]))
            }
            List::Ready { items, .. } if items.is_empty() => ViewState::Empty,
            List::Ready { .. } => ViewState::Ready,
        };
        let mut content = Html::default();
        if let List::Ready { items, next } = &self.list {
            let timeline = Timeline::make().items(items.iter().map(|item| entry(ctx, item)));
            let mut list = HtmlDiv::new()
                .class("kxed-fly-inbox")
                .child(ctx.render(timeline));
            if next.is_some() {
                let more = crate::fly::i18n::text(ctx, "fly-notifications-more", &[]);
                let more = Button::make(more).action(ACTION_MORE.to_owned());
                list = list.child(ctx.render(more));
            }
            content = list.to_html();
        }
        let empty = EmptyState::make()
            .title(crate::fly::i18n::text(ctx, "fly-notifications-empty", &[]))
            .description(crate::fly::i18n::text(
                ctx,
                "fly-notifications-empty-detail",
                &[],
            ));
        ctx.render(
            StatusView::make(state)
                .content(Schema::new().component(Markup(content)))
                .empty(empty)
                .retry(ACTION_RETRY.to_owned()),
        )
    }
}

/// 未读与已读不只靠颜色区分：未读条目另带「未读」徽标与「标为已读」按钮。
/// 「查看」与「标为已读」是同一行的行内操作，与表格行操作同为 sm 档主色 ghost 按钮。
fn entry(ctx: &RenderCtx<'_>, item: &PanelNotification) -> TimelineItem {
    let unread = item.read_at.is_none();
    let mut parts = HtmlDiv::new().class("kxed-fly-inbox-entry");
    if unread {
        let badge = Badge::make(crate::fly::i18n::text(
            ctx,
            "fly-notifications-unread-badge",
            &[],
        ))
        .color(Color::Primary);
        parts = parts.child(ctx.render(badge));
    }
    if let Some(body) = &item.body {
        let body = crate::fly::i18n::label(ctx, body);
        parts = parts.child(HtmlP::new().child(Html::text(&body)));
    }
    let mut actions = Vec::new();
    if let Some(url) = &item.url {
        let open = crate::fly::i18n::text(ctx, "fly-notifications-open", &[]);
        let open = Link::make(open, url.clone())
            .ghost()
            .size(Size::Sm)
            .color(Color::Primary);
        actions.push(ctx.render(open));
    }
    if unread {
        let label = crate::fly::i18n::text(ctx, "fly-notifications-read", &[]);
        let read = Button::make(label)
            .ghost()
            .size(Size::Sm)
            .color(Color::Primary)
            .action(ACTION_READ.to_owned())
            .arguments(vec![json!(item.id)]);
        actions.push(ctx.render(read));
    }
    if !actions.is_empty() {
        parts = parts.child(
            HtmlDiv::new()
                .class("kxed-fly-inbox-actions")
                .children(actions),
        );
    }
    let datetime = iso_utc(item.created_at);
    let shown = datetime.replace('T', " ").replace('Z', " UTC");
    TimelineItem::content(parts.to_html())
        .title(crate::fly::i18n::label(ctx, &item.title))
        .time(shown)
        .datetime(datetime)
        .viewer_time_zone()
        .color(if unread {
            Color::Primary
        } else {
            Color::Default
        })
}
