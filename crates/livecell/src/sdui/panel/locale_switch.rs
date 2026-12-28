//! 顶栏语言切换器组件：展示当前语言短标签（如 `中文` / `EN`），下拉切换时经 `$kxed.setLocale` 写入持久化 Cookie 并刷新页面上下文。

use crate::i18n::LOCALE_COOKIE;
use crate::sdui::account::dropdown::{self, DropdownIds};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr, push_style, view};

/// 语言切换下拉菜单中的一个候选项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocaleChoice {
    tag: String,
    label: String,
    short_label: String,
}

impl LocaleChoice {
    pub fn new(tag: impl Into<String>, label: impl Into<String>) -> Self {
        let tag = tag.into();
        let short_label = default_short_label(&tag);
        Self {
            tag,
            label: label.into(),
            short_label,
        }
    }

    pub fn short_label(mut self, short: impl Into<String>) -> Self {
        let short = short.into();
        if !short.trim().is_empty() {
            self.short_label = short;
        }
        self
    }

    pub fn tag(&self) -> &str {
        &self.tag
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn short_label_text(&self) -> &str {
        &self.short_label
    }
}

/// 顶栏语言切换器（SDUI 视图层）。
#[derive(Clone, Debug)]
pub struct LocaleSwitch {
    current: String,
    cookie_name: String,
    aria_label: Option<String>,
    options: Vec<LocaleChoice>,
}

impl LocaleSwitch {
    pub fn make(
        current: impl Into<String>,
        options: impl IntoIterator<Item = LocaleChoice>,
    ) -> Self {
        Self {
            current: current.into(),
            cookie_name: LOCALE_COOKIE.to_owned(),
            aria_label: None,
            options: options.into_iter().collect(),
        }
    }

    pub fn cookie_name(mut self, name: impl Into<String>) -> Self {
        let name = name.into();
        if !name.trim().is_empty() {
            self.cookie_name = name;
        }
        self
    }

    pub fn aria_label(mut self, label: impl Into<String>) -> Self {
        self.aria_label = Some(label.into());
        self
    }

    pub fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if self.options.is_empty() {
            return;
        }
        let ids = DropdownIds::new("kxed-locale-switch", "locale");
        let matched = self.match_current();
        let short = matched
            .map(|opt| opt.short_label.clone())
            .unwrap_or_else(|| default_short_label(&self.current));
        let full = matched.map_or(self.current.as_str(), |opt| opt.label.as_str());
        // 可见文本（语言代码）必须出现在可访问名里，否则 axe label-content-name-mismatch 报错。
        let aria = format!(
            "{short} {}",
            self.aria_label
                .clone()
                .unwrap_or_else(|| localized_aria_label(ctx, full))
        );

        let trigger_attrs = dropdown::trigger(
            AttrBag::new()
                .class("kxed-locale-switch-trigger")
                .aria("label", &aria)
                .title(full),
            &ids,
        );
        let panel_attrs = dropdown::panel(
            AttrBag::new()
                .class("kxed-menu-panel kxed-locale-switch-panel")
                .data("placement", "bottom-end"),
            &ids,
        );
        let menu_attrs = dropdown::root(AttrBag::new().class("kxed-menu"), sink)
            .data("livecell-key", "locale-switch");
        let root_attrs = AttrBag::new()
            .class("kxed-locale-switch")
            .data("kxed-locale", &self.current)
            .data("kxed-locale-cookie", &self.cookie_name);

        view! {
            <div ..&root_attrs>
                <div ..&menu_attrs>
                    <button ..&trigger_attrs>
                        <span class="kxed-locale-switch-icon" aria-hidden="true">
                            {crate::sdui::icons::globe()}
                        </span>
                        <span class="kxed-locale-switch-code">{&short}</span>
                    </button>
                    <div ..&panel_attrs>
                        {Lazy::new(|s| {
                            for opt in &self.options {
                                self.render_option(opt, matched, s);
                            }
                        })}
                    </div>
                </div>
            </div>
        }
        .render_to(sink);

        push_style(sink, crate::sdui::menu::menu_style());
    }

    fn match_current(&self) -> Option<&LocaleChoice> {
        self.options
            .iter()
            .find(|opt| opt.tag.eq_ignore_ascii_case(&self.current))
            .or_else(|| {
                let target_lang = primary_subtag(&self.current);
                self.options
                    .iter()
                    .find(|opt| primary_subtag(&opt.tag).eq_ignore_ascii_case(target_lang))
            })
    }

    fn render_option(
        &self,
        opt: &LocaleChoice,
        matched: Option<&LocaleChoice>,
        sink: &mut RenderSink<'_>,
    ) {
        let is_current = matched.is_some_and(|cur| cur.tag == opt.tag);
        let click = switch_click_expression(&opt.tag);
        let attrs = AttrBag::new()
            .attr("type", "button")
            .class("kxed-menu-item kxed-locale-option")
            .role("menuitemradio")
            .tabindex(-1)
            .data("kxed-locale-option", &opt.tag)
            .aria("checked", if is_current { "true" } else { "false" })
            .attr("x-on:click", click);
        view! {
            <button ..&attrs>
                <span class="kxed-menu-label">{opt.label.as_str()}</span>
            </button>
        }
        .render_to(sink);
    }
}

fn switch_click_expression(tag: &str) -> String {
    let quoted_tag = serde_json::to_string(tag).unwrap_or_else(|_| "\"en\"".to_owned());
    format!("$kxed.setLocale({quoted_tag})")
}

fn primary_subtag(tag: &str) -> &str {
    tag.split(['-', '_']).next().unwrap_or(tag)
}

pub(crate) fn default_short_label(tag: &str) -> String {
    let lower = tag.trim().to_ascii_lowercase();
    if lower.starts_with("zh-tw") || lower.starts_with("zh-hk") || lower.starts_with("zh-hant") {
        return "繁體".to_owned();
    }
    match primary_subtag(&lower) {
        "zh" => "中文".to_owned(),
        "en" => "EN".to_owned(),
        "hi" => "हिन्दी".to_owned(),
        "ja" => "日本語".to_owned(),
        "ko" => "한국어".to_owned(),
        other if !other.is_empty() => other.to_ascii_uppercase(),
        _ => "EN".to_owned(),
    }
}

fn localized_aria_label(ctx: &ClosureCtx<'_>, current: &str) -> String {
    ctx.sdui_with("sdui-locale-current", &[("locale", current.into())])
}
