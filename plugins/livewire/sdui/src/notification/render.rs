//! 通知列表的渲染。产出的结构接在 runtime 的 `livewire-notifications` 槽位里，
//! 关闭仍走 runtime 已有的 `$notifications.close` 目标，schema 层不引入第二条通知协议。

use super::payload::{decode, NotificationPayload};
use super::style::NOTIFICATION_STYLE;
use crate::schema::ElementKind;
use crate::{Html, HtmlButton, HtmlDiv, HtmlP, HtmlSection, HtmlSpan, ToHtml};
use kxed_livewire::{Notification as NotificationRecord, NotificationRenderer};

/// 自动消失的计时步长，毫秒。悬停与聚焦暂停靠停表再续，不需要更细的粒度。
const TICK: &str = "250";
const DISMISS_MARKER: &str = "kxed-notification-dismiss";
const DISMISS_DATA: &str = "{left:__MS__,timer:0,root:null,start(){this.stop();if(this.left<=0)return;this.timer=setInterval(()=>this.tick(),__TICK__)},stop(){if(this.timer){clearInterval(this.timer);this.timer=0}},tick(){if(!this.root||!this.root.isConnected){this.stop();return}this.left-=__TICK__;if(this.left>0)return;this.stop();this.root.querySelector('[data-__MARKER__]')?.click()}}";

/// 通知列表的渲染配置。只有关闭键的可访问名需要按语言换，
/// 其余外观全部由 `ElementKind` 槽位与样式表决定。
#[derive(Clone, Debug)]
pub struct NotificationTheme {
    close_label: String,
}

impl NotificationTheme {
    pub fn new() -> Self {
        Self {
            close_label: "Close notification".to_string(),
        }
    }

    pub fn close_label(mut self, label: impl Into<String>) -> Self {
        self.close_label = label.into();
        self
    }

    /// 两个 live region 始终渲染，哪怕当前没有通知：读屏只播报已存在区域内部的变化，
    /// 区域跟内容一起插入等于不播报。空区域没有子元素，因此也不占高度。
    pub fn render(&self, notifications: &[NotificationRecord]) -> Html {
        let mut alert = region("alert", "assertive");
        let mut status = region("status", "polite");
        for record in notifications {
            let payload = decode(&record.message);
            let item = self.item(record, &payload);
            if payload.assertive {
                alert = alert.child(item);
            } else {
                status = status.child(item);
            }
        }
        HtmlDiv::new()
            .class(ElementKind::NOTIFICATION_LIST.default_classes())
            .data("livewire-key", "notifications")
            .child(alert.to_html())
            .child(status.to_html())
            .to_html()
            .style(NOTIFICATION_STYLE)
    }

    pub fn renderer(self) -> NotificationRenderer {
        NotificationRenderer::new(move |notifications| self.render(notifications))
    }

    /// 两个子元素的顺序就是 `.kxed-notification` 两列网格的顺序：正文占第一列，关闭键占第二列。
    fn item(&self, record: &NotificationRecord, payload: &NotificationPayload) -> Html {
        let id = safe_id(&record.id);
        let mut item = HtmlDiv::new()
            .class(ElementKind::NOTIFICATION.default_classes())
            .data("livewire-key", format!("notification:{id}"))
            .data("notification-id", &record.id)
            .data("level", &record.level)
            .data("read", record.read.to_string());
        if let Some(color) = &payload.color {
            item = item.class(color);
        }
        for class in &payload.classes {
            item = item.class(class);
        }
        item = timer(item, &id, payload);
        item = item.child(content(payload));
        if !id.is_empty() {
            item = item.child(self.close_button(&id));
        }
        item.to_html()
    }

    fn close_button(&self, id: &str) -> Html {
        HtmlButton::new()
            .r#type("button")
            .class(ElementKind::NOTIFICATION_CLOSE.default_classes())
            .data(DISMISS_MARKER, "")
            .aria("label", &self.close_label)
            .attr(
                "x-on:click.stop",
                format!("$kxed.send('$notifications.close', {{id: '{id}'}})"),
            )
            .child(
                HtmlSpan::new()
                    .aria("hidden", "true")
                    .child(Html::text("×"))
                    .to_html(),
            )
            .to_html()
    }
}

impl Default for NotificationTheme {
    fn default() -> Self {
        Self::new()
    }
}

/// 默认渲染器，注册方式是 runtime 或 plugin 的 `notification_renderer`。
pub fn notification_renderer() -> NotificationRenderer {
    NotificationTheme::new().renderer()
}

/// 区域与单条通知都带 `data-livewire-key`：morph 按 key 复用节点，
/// 已经在读秒的通知不会因为列表里新增一条就被替换掉重新计时。
fn region(role: &str, live: &str) -> HtmlSection {
    HtmlSection::new()
        .class(ElementKind::NOTIFICATION_REGION.default_classes())
        .data("livewire-key", format!("notifications:{role}"))
        .role(role)
        .aria("live", live)
}

/// 没有 id 就不挂计时器：到点后的关闭指令要拿 id 当入参，发不出去的计时器只会白转。
fn timer(item: HtmlDiv, id: &str, payload: &NotificationPayload) -> HtmlDiv {
    let Some(milliseconds) = payload.duration.auto_dismiss_milliseconds() else {
        return item;
    };
    if id.is_empty() {
        return item;
    }
    item.attr("x-data", dismiss_data(milliseconds))
        .attr("x-init", "root = $el; start()")
        .attr("x-on:mouseenter", "stop()")
        .attr("x-on:mouseleave", "start()")
        .attr("x-on:focusin", "stop()")
        .attr("x-on:focusout", "start()")
}

/// 图标与动作是服务端自己渲染好的 HTML，转义在产出时已经做过，这里按可信内容原样输出。
fn content(payload: &NotificationPayload) -> Html {
    let mut text = HtmlDiv::new().class(ElementKind::NOTIFICATION_CONTENT.default_classes());
    if !payload.title.is_empty() {
        text = text.child(paragraph(ElementKind::NOTIFICATION_TITLE, &payload.title));
    }
    if let Some(body) = &payload.body {
        text = text.child(paragraph(ElementKind::NOTIFICATION_BODY, body));
    }
    if !payload.actions.is_empty() {
        let mut actions = HtmlDiv::new().class(ElementKind::NOTIFICATION_ACTIONS.default_classes());
        for action in &payload.actions {
            actions = actions.child(Html::trusted(action));
        }
        text = text.child(actions.to_html());
    }
    let mut main = HtmlDiv::new().class(ElementKind::NOTIFICATION_MAIN.default_classes());
    if let Some(icon) = &payload.icon {
        main = main.child(
            HtmlSpan::new()
                .class(ElementKind::NOTIFICATION_ICON.default_classes())
                .aria("hidden", "true")
                .child(Html::trusted(icon))
                .to_html(),
        );
    }
    main.child(text.to_html()).to_html()
}

fn paragraph(kind: ElementKind, value: &str) -> Html {
    HtmlP::new()
        .class(kind.default_classes())
        .child(Html::text(value))
        .to_html()
}

/// 计时到点后点一下关闭键，而不是在 x-data 方法里直接调 `$kxed`：
/// 关闭指令因此只有 `x-on:click` 一条求值路径，两种触发方式发出的报文完全一致。
fn dismiss_data(milliseconds: u64) -> String {
    DISMISS_DATA
        .replace("__MS__", &milliseconds.to_string())
        .replace("__TICK__", TICK)
        .replace("__MARKER__", DISMISS_MARKER)
}

/// id 进 Alpine 表达式前收敛到字母数字。runtime 产出的 id 本来就是十六进制串，
/// 但表达式是拼出来的字符串，把字符集写死才谈得上「拼不出别的东西」。
fn safe_id(id: &str) -> String {
    id.chars().filter(char::is_ascii_alphanumeric).collect()
}
