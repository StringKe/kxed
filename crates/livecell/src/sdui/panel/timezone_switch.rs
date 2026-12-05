//! 顶栏时区切换器组件：展示当前业务时区与实时时钟，下拉菜单置顶常用时区并经 Livecell 动作提交切换。

use crate::sdui::account::dropdown::{self, DropdownIds};
use crate::sdui::elements::{HtmlButton, HtmlDiv, HtmlElement, HtmlSpan, ToHtml};
use crate::sdui::schema::{ClosureCtx, SchemaComponent};
use crate::sdui::Html;

/// 时区下拉菜单中的一个候选项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimezoneChoice {
    iana: String,
    label: String,
    pinned: bool,
}

impl TimezoneChoice {
    pub fn new(iana: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            iana: iana.into(),
            label: label.into(),
            pinned: false,
        }
    }

    pub fn pinned(mut self) -> Self {
        self.pinned = true;
        self
    }

    pub fn iana(&self) -> &str {
        &self.iana
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub const fn is_pinned(&self) -> bool {
        self.pinned
    }
}

/// 顶栏业务时区切换器（SDUI 视图层）。
#[derive(Clone, Debug)]
pub struct TimezoneSwitch {
    current: String,
    clock_text: Option<String>,
    aria_label: Option<String>,
    action: String,
    cookie_name: String,
    options: Vec<TimezoneChoice>,
}

impl TimezoneSwitch {
    pub fn make(
        current: impl Into<String>,
        options: impl IntoIterator<Item = TimezoneChoice>,
    ) -> Self {
        Self {
            current: current.into(),
            clock_text: None,
            aria_label: None,
            action: "$panel.set_timezone".to_owned(),
            cookie_name: "kxed_tz".to_owned(),
            options: options.into_iter().collect(),
        }
    }

    pub fn clock_text(mut self, text: impl Into<String>) -> Self {
        self.clock_text = Some(text.into());
        self
    }

    pub fn aria_label(mut self, label: impl Into<String>) -> Self {
        self.aria_label = Some(label.into());
        self
    }

    pub fn action(mut self, action: impl Into<String>) -> Self {
        self.action = action.into();
        self
    }

    pub fn cookie_name(mut self, name: impl Into<String>) -> Self {
        self.cookie_name = name.into();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        if self.options.is_empty() {
            return Html::default();
        }
        let ids = DropdownIds::new("kxed-timezone-switch", "timezone");
        let current_label = self
            .options
            .iter()
            .find(|opt| opt.iana == self.current)
            .map_or(self.current.as_str(), |opt| opt.label.as_str());
        let aria = self
            .aria_label
            .clone()
            .unwrap_or_else(|| localized_timezone_label(ctx, current_label));

        let mut trigger = dropdown::trigger(
            HtmlButton::new()
                .class("kxed-timezone-switch-trigger")
                .aria("label", &aria)
                .attr("title", current_label),
            &ids,
        )
        .child(
            HtmlSpan::new()
                .class("kxed-timezone-switch-icon")
                .aria("hidden", "true")
                .child(Html::dangerously_from_raw(CLOCK_ICON)),
        )
        .child(
            HtmlSpan::new()
                .class("kxed-timezone-switch-name")
                .child(Html::text(current_label)),
        );

        if let Some(clock) = &self.clock_text {
            trigger = trigger.child(
                HtmlElement::new("time")
                    .class("kxed-timezone-switch-clock")
                    .data("kxed-tz-clock", "true")
                    .data("kxed-timezone", &self.current)
                    .child(Html::text(clock)),
            );
        }

        let pinned: Vec<&TimezoneChoice> = self.options.iter().filter(|o| o.pinned).collect();
        let others: Vec<&TimezoneChoice> = self.options.iter().filter(|o| !o.pinned).collect();

        let mut panel = dropdown::panel(
            HtmlDiv::new()
                .class("kxed-menu-panel kxed-timezone-switch-panel")
                .data("placement", "bottom-end"),
            &ids,
        );
        if !pinned.is_empty() {
            panel = panel.child(
                HtmlDiv::new()
                    .class("kxed-timezone-group")
                    .data("kxed-tz-group", "pinned")
                    .children(pinned.iter().map(|opt| self.render_option(opt))),
            );
            if !others.is_empty() {
                panel = panel.child(HtmlDiv::new().class("kxed-menu-divider").role("separator"));
            }
        }
        if !others.is_empty() {
            panel = panel.child(
                HtmlDiv::new()
                    .class("kxed-timezone-group")
                    .data("kxed-tz-group", "other")
                    .children(others.iter().map(|opt| self.render_option(opt))),
            );
        }

        let menu = dropdown::root(HtmlDiv::new().class("kxed-menu"))
            .data("livecell-key", "timezone-switch")
            .child(trigger)
            .child(panel);

        HtmlDiv::new()
            .class("kxed-timezone-switch")
            .data("kxed-timezone", &self.current)
            .data("kxed-tz-cookie", &self.cookie_name)
            .child(menu)
            .to_html()
            .style(crate::sdui::menu::menu_style())
    }

    fn render_option(&self, opt: &TimezoneChoice) -> Html {
        let is_current = opt.iana == self.current;
        let params = serde_json::to_string(&[&opt.iana]).unwrap_or_else(|_| "[]".to_owned());
        HtmlButton::new()
            .r#type("button")
            .class("kxed-menu-item kxed-timezone-option")
            .role("menuitem")
            .tabindex(-1)
            .data("kxed-timezone-option", &opt.iana)
            .data(
                "kxed-timezone-pinned",
                if opt.pinned { "true" } else { "false" },
            )
            .data("livecell-click", &self.action)
            .data("livecell-params", params)
            .aria("current", if is_current { "true" } else { "false" })
            .child(
                HtmlSpan::new()
                    .class("kxed-menu-label")
                    .child(Html::text(&opt.label)),
            )
            .to_html()
    }
}

impl SchemaComponent for TimezoneSwitch {
    fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
        self.render_with_context(ctx)
    }
}

fn localized_timezone_label(ctx: &ClosureCtx<'_>, current: &str) -> String {
    match ctx
        .locale()
        .as_str()
        .split(['-', '_'])
        .next()
        .unwrap_or("en")
    {
        "zh" => format!("时区：{current}"),
        "hi" => format!("समय क्षेत्र: {current}"),
        _ => format!("Timezone: {current}"),
    }
}

const CLOCK_ICON: &str = "<svg viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><circle cx=\"12\" cy=\"12\" r=\"9\"/><path d=\"M12 7v5l3 2\"/></svg>";
