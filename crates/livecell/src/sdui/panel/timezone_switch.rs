//! 顶栏时区切换器组件：展示当前业务时区与实时时钟，下拉菜单置顶常用时区并经 Livecell 动作提交切换。

use crate::sdui::account::dropdown::{self, DropdownIds};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{push_style, view, AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr};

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

    pub fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if self.options.is_empty() {
            return;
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

        let trigger_attrs = dropdown::trigger(
            AttrBag::new()
                .class("kxed-timezone-switch-trigger")
                .aria("label", &aria)
                .title(current_label),
            &ids,
        );
        let panel_attrs = dropdown::panel(
            AttrBag::new()
                .class("kxed-menu-panel kxed-timezone-switch-panel")
                .data("placement", "bottom-end"),
            &ids,
        );
        let menu_attrs = dropdown::root(AttrBag::new().class("kxed-menu"), sink)
            .data("livecell-key", "timezone-switch");
        let root_attrs = AttrBag::new()
            .class("kxed-timezone-switch")
            .data("kxed-timezone", &self.current)
            .data("kxed-tz-cookie", &self.cookie_name);

        let pinned: Vec<&TimezoneChoice> = self.options.iter().filter(|o| o.pinned).collect();
        let others: Vec<&TimezoneChoice> = self.options.iter().filter(|o| !o.pinned).collect();
        let pinned_ref = pinned.as_slice();
        let others_ref = others.as_slice();
        let has_pinned = !pinned.is_empty();
        let has_others = !others.is_empty();
        let clock_ref = self.clock_text.as_deref();
        let current_tz = self.current.as_str();

        view! {
            <div ..&root_attrs>
                <div ..&menu_attrs>
                    <button ..&trigger_attrs>
                        <span class="kxed-timezone-switch-icon" aria-hidden="true">
                            {crate::sdui::icons::clock()}
                        </span>
                        <span class="kxed-timezone-switch-lines">
                            <span class="kxed-timezone-switch-primary">
                                <span class="kxed-timezone-switch-name">{current_label}</span>
                                @if let Some(clock) = clock_ref {
                                    <time
                                        class="kxed-timezone-switch-clock"
                                        data-kxed-tz-clock="true"
                                        data-kxed-timezone={current_tz}
                                    >
                                        {clock}
                                    </time>
                                }
                            </span>
                            @if clock_ref.is_some() {
                                <span
                                    class="kxed-timezone-switch-local"
                                    data-kxed-tz-local="true"
                                    hidden
                                >
                                    <span
                                        class="kxed-timezone-switch-local-name"
                                        data-kxed-tz-local-name="true"
                                    ></span>
                                    <time
                                        class="kxed-timezone-switch-local-clock"
                                        data-kxed-tz-local-clock="true"
                                    ></time>
                                </span>
                            }
                        </span>
                    </button>
                    <div ..&panel_attrs>
                        @if has_pinned {
                            <div class="kxed-timezone-group" data-kxed-tz-group="pinned">
                                {Lazy::new(|s| {
                                    for opt in pinned_ref {
                                        self.render_option(opt, s);
                                    }
                                })}
                            </div>
                            @if has_others {
                                <div class="kxed-menu-divider" role="separator"></div>
                            }
                        }
                        @if has_others {
                            <div class="kxed-timezone-group" data-kxed-tz-group="other">
                                {Lazy::new(|s| {
                                    for opt in others_ref {
                                        self.render_option(opt, s);
                                    }
                                })}
                            </div>
                        }
                    </div>
                </div>
            </div>
        }
        .render_to(sink);

        push_style(sink, crate::sdui::menu::menu_style());
    }

    fn render_option(&self, opt: &TimezoneChoice, sink: &mut RenderSink<'_>) {
        let is_current = opt.iana == self.current;
        let params = serde_json::to_string(&[&opt.iana]).unwrap_or_else(|_| "[]".to_owned());
        let attrs = AttrBag::new()
            .attr("type", "button")
            .class("kxed-menu-item kxed-timezone-option")
            .role("menuitemradio")
            .tabindex(-1)
            .data("kxed-timezone-option", &opt.iana)
            .data(
                "kxed-timezone-pinned",
                if opt.pinned { "true" } else { "false" },
            )
            .data("livecell-click", &self.action)
            .data("livecell-params", params)
            .aria("checked", if is_current { "true" } else { "false" });
        view! {
            <button ..&attrs>
                <span class="kxed-menu-label">{opt.label.as_str()}</span>
            </button>
        }
        .render_to(sink);
    }
}

fn localized_timezone_label(ctx: &ClosureCtx<'_>, current: &str) -> String {
    ctx.sdui_with("sdui-timezone-current", &[("timezone", current.into())])
}

#[cfg(test)]
mod tests {
    use super::{TimezoneChoice, TimezoneSwitch};

    #[test]
    fn renders_primary_and_hidden_local_comparison_line_when_clock_enabled() {
        let html = TimezoneSwitch::make(
            "Asia/Kolkata",
            [
                TimezoneChoice::new("Asia/Kolkata", "印度 IST").pinned(),
                TimezoneChoice::new("Asia/Dubai", "迪拜 GST"),
            ],
        )
        .clock_text("2026-12-10 19:25:30")
        .render_to_string();

        assert!(html.contains("kxed-timezone-switch-lines"));
        assert!(html.contains("kxed-timezone-switch-primary"));
        assert!(html.contains("data-kxed-tz-clock=\"true\""));
        assert!(html.contains("2026-12-10 19:25:30"));
        assert!(html.contains("data-kxed-tz-local=\"true\""));
        assert!(html.contains("data-kxed-tz-local-name=\"true\""));
        assert!(html.contains("data-kxed-tz-local-clock=\"true\""));
    }
}
