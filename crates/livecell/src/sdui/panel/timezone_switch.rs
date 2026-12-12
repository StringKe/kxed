//! 顶栏时区切换器组件：展示当前业务时区与实时时钟，下拉菜单置顶常用时区并经 Livecell 动作提交切换。

use crate::sdui::account::dropdown::{self, DropdownIds};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{push_style, AttrBag, AttrBagExt, RenderSink, RenderSsr};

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
        let menu_attrs = dropdown::root(AttrBag::new().class("kxed-menu"))
            .data("livecell-key", "timezone-switch");
        let root_attrs = AttrBag::new()
            .class("kxed-timezone-switch")
            .data("kxed-timezone", &self.current)
            .data("kxed-tz-cookie", &self.cookie_name);

        let pinned: Vec<&TimezoneChoice> = self.options.iter().filter(|o| o.pinned).collect();
        let others: Vec<&TimezoneChoice> = self.options.iter().filter(|o| !o.pinned).collect();

        sink.buf.push_static("<div");
        root_attrs.write_to(sink.buf);
        sink.buf.push_static("><div");
        menu_attrs.write_to(sink.buf);
        sink.buf.push_static("><button");
        trigger_attrs.write_to(sink.buf);
        sink.buf
            .push_static("><span class=\"kxed-timezone-switch-icon\" aria-hidden=\"true\">");
        crate::sdui::icons::clock().render_to(sink);
        sink.buf
            .push_static("</span><span class=\"kxed-timezone-switch-lines\"><span class=\"kxed-timezone-switch-primary\"><span class=\"kxed-timezone-switch-name\">");
        sink.buf.push_escaped(current_label);
        sink.buf.push_static("</span>");
        if let Some(clock) = &self.clock_text {
            sink.buf
                .push_static("<time class=\"kxed-timezone-switch-clock\" data-kxed-tz-clock=\"true\" data-kxed-timezone=\"");
            sink.buf.push_attr_escaped(&self.current);
            sink.buf.push_static("\">");
            sink.buf.push_escaped(clock);
            sink.buf.push_static("</time>");
        }
        sink.buf.push_static("</span>");
        if self.clock_text.is_some() {
            sink.buf.push_static(
                "<span class=\"kxed-timezone-switch-local\" data-kxed-tz-local=\"true\" hidden=\"\"><span class=\"kxed-timezone-switch-local-name\" data-kxed-tz-local-name=\"true\"></span><time class=\"kxed-timezone-switch-local-clock\" data-kxed-tz-local-clock=\"true\"></time></span>",
            );
        }
        sink.buf.push_static("</span></button><div");
        panel_attrs.write_to(sink.buf);
        sink.buf.push_static(">");
        if !pinned.is_empty() {
            sink.buf
                .push_static("<div class=\"kxed-timezone-group\" data-kxed-tz-group=\"pinned\">");
            for opt in &pinned {
                self.render_option(opt, sink);
            }
            sink.buf.push_static("</div>");
            if !others.is_empty() {
                sink.buf
                    .push_static("<div class=\"kxed-menu-divider\" role=\"separator\"></div>");
            }
        }
        if !others.is_empty() {
            sink.buf
                .push_static("<div class=\"kxed-timezone-group\" data-kxed-tz-group=\"other\">");
            for opt in &others {
                self.render_option(opt, sink);
            }
            sink.buf.push_static("</div>");
        }
        sink.buf.push_static("</div></div></div>");

        push_style(sink, crate::sdui::menu::menu_style());
    }

    fn render_option(&self, opt: &TimezoneChoice, sink: &mut RenderSink<'_>) {
        let is_current = opt.iana == self.current;
        let params = serde_json::to_string(&[&opt.iana]).unwrap_or_else(|_| "[]".to_owned());
        let attrs = AttrBag::new()
            .attr("type", "button")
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
            .aria("current", if is_current { "true" } else { "false" });
        sink.buf.push_static("<button");
        attrs.write_to(sink.buf);
        sink.buf.push_static("><span class=\"kxed-menu-label\">");
        sink.buf.push_escaped(&opt.label);
        sink.buf.push_static("</span></button>");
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
