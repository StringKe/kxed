//! `Notification`：服务端构造的一条富通知。构造面对齐 Filament 的 `Notification::make()`，
//! 投递仍走 runtime 层的会话通道，跨页扇出、每会话上限与关闭语义因此不必在 schema 层重写。

use super::duration::NotificationDuration;
use super::payload::{encode, NotificationPayload};
use crate::actions::Action;
use crate::schema::Color;
use kxed_livecell::{EventContext, Html, LivecellRuntime, NotificationRecord, RuntimeError};

/// 内置 level。level 原样写进 `data-level`，主题据它取边色，产品也可以用 `level` 声明自己的取值。
pub const LEVEL_INFO: &str = "info";
pub const LEVEL_SUCCESS: &str = "success";
pub const LEVEL_WARNING: &str = "warning";
pub const LEVEL_DANGER: &str = "danger";

/// 一条待投递的通知。不取数也不写状态，标题、正文与动作都在构造时定好，
/// 渲染发生在 runtime 的通知槽位里，与组件 render 不共享上下文。
/// 数据库通知与广播通知都不做：前者要持久化 schema，后者用 kxed 已有的 realtime push 发。
#[derive(Clone, Debug)]
pub struct Notification {
    level: String,
    payload: NotificationPayload,
    assertive: Option<bool>,
}

impl Notification {
    /// 唯一构造入口，默认 level 是 `info`、时长 5 秒、不带语义色。
    pub fn make(title: impl Into<String>) -> Self {
        Self {
            level: LEVEL_INFO.to_string(),
            payload: NotificationPayload {
                title: title.into(),
                ..NotificationPayload::default()
            },
            assertive: None,
        }
    }

    pub fn success(title: impl Into<String>) -> Self {
        Self::make(title).level(LEVEL_SUCCESS).color(Color::Success)
    }

    pub fn warning(title: impl Into<String>) -> Self {
        Self::make(title).level(LEVEL_WARNING).color(Color::Warning)
    }

    /// 失败通知默认常驻，只能由用户关闭：几秒后自动消失的失败提示容易被错过。需要自动消失时再调 `seconds`。
    pub fn danger(title: impl Into<String>) -> Self {
        Self::make(title)
            .level(LEVEL_DANGER)
            .color(Color::Danger)
            .persistent()
    }

    pub fn info(title: impl Into<String>) -> Self {
        Self::make(title).level(LEVEL_INFO).color(Color::Info)
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.payload.title = title.into();
        self
    }

    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.payload.body = Some(body.into());
        self
    }

    /// 图标是调用方给出的 `Html`，通常是一段 inline SVG，渲染时挂 `aria-hidden`。
    pub fn icon(mut self, icon: Html) -> Self {
        self.payload.icon = Some(icon.__rendered().to_string());
        self
    }

    /// 语义色。写出的是 `Color::class()`，边色与图标色都由它推出，不写死颜色值。
    pub fn color(mut self, color: Color) -> Self {
        self.payload.color = Some(color.class().to_string());
        self
    }

    /// `data-level` 的取值。预制构造已经设好，只有自定义语义级别才需要调用。
    pub fn level(mut self, level: impl Into<String>) -> Self {
        self.level = level.into();
        self
    }

    pub fn extra_class(mut self, class: impl Into<String>) -> Self {
        self.payload.classes.push(class.into());
        self
    }

    pub fn duration(mut self, duration: NotificationDuration) -> Self {
        self.payload.duration = duration;
        self
    }

    pub fn seconds(self, seconds: u64) -> Self {
        self.duration(NotificationDuration::seconds(seconds))
    }

    pub fn milliseconds(self, milliseconds: u64) -> Self {
        self.duration(NotificationDuration::milliseconds(milliseconds))
    }

    /// 不自动消失，只能由用户关闭。
    pub fn persistent(self) -> Self {
        self.duration(NotificationDuration::Persistent)
    }

    /// 进 `role="alert"` 的 assertive live region，打断读屏当前朗读。`danger` 默认就在这里。
    pub fn alert(mut self) -> Self {
        self.assertive = Some(true);
        self
    }

    /// 进 `role="status"` 的 polite live region，等读屏空闲再播报。
    pub fn status(mut self) -> Self {
        self.assertive = Some(false);
        self
    }

    /// 追加一个动作。`Action` 在这里就渲染成 HTML 并随载荷投递，因此闭包按空上下文求值，
    /// 动作自带的 `style`/`script` 资产不会随通知下发，需要资产的动作请把它注册在页面上。
    pub fn action(mut self, action: &Action) -> Self {
        self.push_html(action.render());
        self
    }

    pub fn actions(mut self, actions: &[Action]) -> Self {
        for action in actions {
            self = self.action(action);
        }
        self
    }

    /// 动作区的通用出口，`Button::render()` 与 `Link::render()` 的产物都能直接放进来。
    pub fn action_html(mut self, html: Html) -> Self {
        self.push_html(html);
        self
    }

    /// 投递用的 level，原样进 `data-level`。
    pub fn level_name(&self) -> &str {
        &self.level
    }

    /// 编码后的载荷，任何接受字符串 message 的通知通道都能携带它。
    pub fn message(&self) -> String {
        encode(&self.resolved())
    }

    /// 在事件处理里投递。runtime 随本次响应把通知推给会话下全部在线页面。
    pub fn send(&self, context: &mut EventContext<'_>) {
        context.notify(self.level.clone(), self.message());
    }

    /// 在事件之外投递到本进程持有的会话，例如 Task 完成后推给某个会话；会话不在本进程时回
    /// `SessionNotFound`。跨进程投递把 `level_name()` 与 `message()` 交给 plugin 的 `LivecellFanout::notify`。
    pub fn push(
        &self,
        runtime: &LivecellRuntime,
        session: &str,
    ) -> Result<NotificationRecord, RuntimeError> {
        runtime.notify(session, self.level.clone(), self.message())
    }

    fn push_html(&mut self, html: Html) {
        if !html.__rendered().is_empty() {
            self.payload.actions.push(html.__rendered().to_string());
        }
    }

    /// 未显式声明紧急度时按 level 推断：只有危险级打断读屏。
    fn resolved(&self) -> NotificationPayload {
        let mut payload = self.payload.clone();
        payload.assertive = self
            .assertive
            .unwrap_or(self.level == LEVEL_DANGER || self.level == "error");
        payload
    }
}
