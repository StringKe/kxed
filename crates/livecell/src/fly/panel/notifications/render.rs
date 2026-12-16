//! 铃铛与 Drawer 的 HTML。铃铛是 Drawer 的触发按钮，未读数写在按钮的徽标里，可访问名带上未读条数；
//! Drawer 区分取数中、没有通知、读取失败与列表四种状态，失败给出重试。

use super::inbox::{Inbox, List, ACTION_MORE, ACTION_READ, ACTION_READ_ALL, ACTION_RETRY, DRAWER};
use super::PanelNotification;
use crate::fly::panel::hook_runtime::RenderedFragment;
use crate::sdui::widgets::iso_utc;
use crate::sdui::{
    ActionChrome, Badge, Button, Closure, Color, Drawer, EmptyState, Link, MessageArg, RenderCtx,
    Schema, SchemaNode, SchemaRender, Size, StatusView, Timeline, TimelineItem, Variant, ViewState,
};
use kxed_view::view;
use serde_json::json;

/// 徽标最多写到 99，更多写 `99+`，与 SDUI `Indicator` 的缺省上限一致。
const BADGE_MAX: u64 = 99;

impl Inbox {
    pub(in crate::fly::panel) fn render(&self, ctx: &RenderCtx<'_>) -> SchemaNode {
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
        trigger.icon = Some(Closure::value(crate::sdui::icons::bell()));
        trigger.hidden_label = Closure::value(true);
        trigger.tooltip = Some(Closure::value(title.clone()));
        trigger.variant = Closure::value(Some(Variant::Subtle));
        // 顶栏的其余控件是 36px 高的输入档，铃铛取同高的 input-sm。
        trigger.size = Closure::value(Some(Size::InputSm));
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
            .schema(Schema::new().component(self.body(ctx)));
        let listed = matches!(&self.list, List::Ready { items, .. } if !items.is_empty());
        if unread.is_some() || listed {
            let read_all = crate::fly::i18n::text(ctx, "fly-notifications-read-all", &[]);
            let mut button = Button::make(read_all).variant_default();
            // 全部读完后按钮留在原处、只是不可用：拿着焦点的元素被移除时焦点落到 body，Escape 就关不了 Drawer。
            button = match unread {
                Some(_) => button.action(ACTION_READ_ALL.to_owned()),
                None => button
                    .extra_attribute("aria-disabled", "true")
                    .extra_attribute("data-kxed-disabled", ""),
            };
            drawer = drawer.footer(Schema::new().component(button));
        }
        RenderedFragment::capture(|sink| sink.render(ctx.render(drawer))).into_node()
    }

    fn body(&self, ctx: &RenderCtx<'_>) -> SchemaNode {
        let state = match &self.list {
            List::Idle => ViewState::Loading,
            List::Failed => {
                ViewState::Error(crate::fly::i18n::text(ctx, "fly-notifications-failed", &[]))
            }
            List::Ready { items, .. } if items.is_empty() => ViewState::Empty,
            List::Ready { .. } => ViewState::Ready,
        };
        let content = if let List::Ready { items, next } = &self.list {
            let timeline = Timeline::make().items(items.iter().map(|item| entry(ctx, item)));
            let more = next.as_ref().map(|_| {
                let label = crate::fly::i18n::text(ctx, "fly-notifications-more", &[]);
                ctx.render(
                    Button::make(label)
                        .variant_default()
                        .action(ACTION_MORE.to_owned()),
                )
            });
            RenderedFragment::capture(|sink| {
                sink.render(view! {
                    <div class="kxed-fly-inbox">
                        {(ctx.render_ref(&timeline), &more)}
                    </div>
                });
            })
        } else {
            RenderedFragment::default()
        };
        let empty = EmptyState::make()
            .title(crate::fly::i18n::text(ctx, "fly-notifications-empty", &[]))
            .description(crate::fly::i18n::text(
                ctx,
                "fly-notifications-empty-detail",
                &[],
            ));
        RenderedFragment::capture(|sink| {
            sink.render(
                ctx.render(
                    StatusView::make(state)
                        .content(Schema::new().component(content))
                        .empty(empty)
                        .retry(ACTION_RETRY.to_owned()),
                ),
            );
        })
        .into_node()
    }
}

/// 未读与已读不只靠颜色区分：未读条目另带「未读」徽标与「标为已读」按钮。
/// 「查看」与「标为已读」是同一行的行内操作，与表格行操作同为 sm 档主色 ghost 按钮。
fn entry(ctx: &RenderCtx<'_>, item: &PanelNotification) -> TimelineItem {
    let unread = item.read_at.is_none();
    let body_text = item
        .body
        .as_ref()
        .map(|body| crate::fly::i18n::label(ctx, body));
    let has_actions = item.url.is_some() || unread;
    let open = item.url.as_ref().map(|url| {
        let label = crate::fly::i18n::text(ctx, "fly-notifications-open", &[]);
        ctx.render(
            Link::make(label, url.clone())
                .subtle()
                .size(Size::Xs)
                .color(Color::Primary),
        )
    });
    let read = unread.then(|| {
        let label = crate::fly::i18n::text(ctx, "fly-notifications-read", &[]);
        ctx.render(
            Button::make(label)
                .subtle()
                .size(Size::Xs)
                .color(Color::Primary)
                .action(ACTION_READ.to_owned())
                .arguments(vec![json!(item.id)]),
        )
    });
    let content = RenderedFragment::capture(|sink| {
        sink.render(view! {
            <div class="kxed-fly-inbox-entry">
                @if unread {
                    {ctx.render(Badge::make(crate::fly::i18n::text(
                            ctx,
                            "fly-notifications-unread-badge",
                            &[],
                        ))
                        .color(Color::Primary))}
                }
                @if let Some(body) = &body_text {
                    <p>{body}</p>
                }
                @if has_actions {
                    <div class="kxed-fly-inbox-actions">
                        {(&open, &read)}
                    </div>
                }
            </div>
        });
    });
    let datetime = iso_utc(item.created_at);
    TimelineItem::content(content)
        .title(crate::fly::i18n::label(ctx, &item.title))
        .datetime(datetime)
        .viewer_time_zone()
        .color(if unread { Color::Primary } else { Color::Gray })
}
