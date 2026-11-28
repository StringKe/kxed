//! 步骤状态与步骤条外观。状态默认从步进进度推出，也可以逐步覆盖，例如异步流程在服务端判定某一步失败后把它标成 `Error`。

use super::Progress;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure};
use crate::sdui::{Html, HtmlElement, ToHtml};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepStatus {
    Wait,
    Process,
    Finish,
    Error,
}

impl StepStatus {
    pub(super) const fn class(self) -> &'static str {
        match self {
            Self::Wait => "kxed-wizard-step-wait",
            Self::Process => "kxed-wizard-step-process",
            Self::Finish => "kxed-wizard-step-finish",
            Self::Error => "kxed-wizard-step-error",
        }
    }
}

/// 已完成步骤的序号位换成对勾，读者不必靠填充色分辨完成与进行中。
pub(super) fn finish_icon() -> Html {
    HtmlElement::new("svg")
        .attr("xmlns", "http://www.w3.org/2000/svg")
        .attr("viewBox", "0 0 16 16")
        .attr("width", "1em")
        .attr("height", "1em")
        .attr("fill", "none")
        .attr("stroke", "currentColor")
        .attr("stroke-width", "2")
        .attr("stroke-linecap", "round")
        .attr("stroke-linejoin", "round")
        .aria("hidden", "true")
        .child(HtmlElement::new("path").attr("d", "M3.5 8.5 6.5 11.5 12.5 4.5"))
        .to_html()
}

impl<F> IntoClosure<StepStatus> for F
where
    F: Fn(&ClosureCtx<'_>) -> StepStatus + Send + Sync + 'static,
{
    fn into_closure(self) -> Closure<StepStatus> {
        Closure::new(self)
    }
}

/// 步骤条外观：默认的编号圆点、只有小圆点的 `Dot`，以及每步都像导航项的 `Navigation`。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StepsVariant {
    #[default]
    Default,
    Dot,
    Navigation,
}

impl StepsVariant {
    pub(super) const fn class(self) -> Option<&'static str> {
        match self {
            Self::Default => None,
            Self::Dot => Some("kxed-wizard-dot"),
            Self::Navigation => Some("kxed-wizard-navigation"),
        }
    }
}

/// 状态只靠颜色区分对读屏软件无效，每一步都带一段隐藏的状态文字。
pub(super) struct StatusLabels {
    pub wait: Closure<String>,
    pub process: Closure<String>,
    pub finish: Closure<String>,
    pub error: Closure<String>,
}

impl Default for StatusLabels {
    fn default() -> Self {
        Self {
            wait: crate::sdui::i18n::msg("sdui-step-wait"),
            process: crate::sdui::i18n::msg("sdui-step-process"),
            finish: crate::sdui::i18n::msg("sdui-step-finish"),
            error: crate::sdui::i18n::msg("sdui-step-error"),
        }
    }
}

impl StatusLabels {
    pub fn set(&mut self, status: StepStatus, label: Closure<String>) {
        match status {
            StepStatus::Wait => self.wait = label,
            StepStatus::Process => self.process = label,
            StepStatus::Finish => self.finish = label,
            StepStatus::Error => self.error = label,
        }
    }

    pub fn get(&self, status: StepStatus, ctx: &ClosureCtx<'_>) -> String {
        match status {
            StepStatus::Wait => self.wait.get(ctx),
            StepStatus::Process => self.process.get(ctx),
            StepStatus::Finish => self.finish.get(ctx),
            StepStatus::Error => self.error.get(ctx),
        }
    }
}

impl Progress {
    /// 当前步之前算完成，之后算等待；当前步被校验拦下时是错误，否则是进行中。
    pub(super) fn status_of(&self, index: usize) -> StepStatus {
        match index.cmp(&self.active) {
            std::cmp::Ordering::Less => StepStatus::Finish,
            std::cmp::Ordering::Greater => StepStatus::Wait,
            std::cmp::Ordering::Equal if self.messages.is_empty() => StepStatus::Process,
            std::cmp::Ordering::Equal => StepStatus::Error,
        }
    }
}
