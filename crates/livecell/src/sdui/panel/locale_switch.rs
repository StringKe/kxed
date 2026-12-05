//! 顶栏语言切换器组件：展示当前语言短标签（如 `中文` / `EN`），下拉切换时经 `$kxed.setLocale` 写入持久化 Cookie 并刷新页面上下文。

use crate::i18n::LOCALE_COOKIE;
use crate::sdui::account::dropdown::{self, DropdownIds};
use crate::sdui::elements::{HtmlButton, HtmlDiv, HtmlSpan, ToHtml};
use crate::sdui::schema::{ClosureCtx, SchemaComponent};
use crate::sdui::Html;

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

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        if self.options.is_empty() {
            return Html::default();
        }
        let ids = DropdownIds::new("kxed-locale-switch", "locale");
        let matched = self.match_current();
        let short = matched
            .map(|opt| opt.short_label.clone())
            .unwrap_or_else(|| default_short_label(&self.current));
        let full = matched.map_or(self.current.as_str(), |opt| opt.label.as_str());
        let aria = self
            .aria_label
            .clone()
            .unwrap_or_else(|| localized_aria_label(ctx, full));

        let trigger = dropdown::trigger(
            HtmlButton::new()
                .class("kxed-locale-switch-trigger")
                .aria("label", &aria)
                .attr("title", full),
            &ids,
        )
        .child(
            HtmlSpan::new()
                .class("kxed-locale-switch-icon")
                .aria("hidden", "true")
                .child(Html::dangerously_from_raw(GLOBE_ICON)),
        )
        .child(
            HtmlSpan::new()
                .class("kxed-locale-switch-code")
                .child(Html::text(&short)),
        );

        let panel = dropdown::panel(
            HtmlDiv::new()
                .class("kxed-menu-panel kxed-locale-switch-panel")
                .data("placement", "bottom-end"),
            &ids,
        )
        .children(
            self.options
                .iter()
                .map(|opt| self.render_option(opt, matched)),
        );

        let menu = dropdown::root(HtmlDiv::new().class("kxed-menu"))
            .data("livecell-key", "locale-switch")
            .child(trigger)
            .child(panel);

        HtmlDiv::new()
            .class("kxed-locale-switch")
            .data("kxed-locale", &self.current)
            .data("kxed-locale-cookie", &self.cookie_name)
            .child(menu)
            .to_html()
            .style(crate::sdui::menu::menu_style())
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

    fn render_option(&self, opt: &LocaleChoice, matched: Option<&LocaleChoice>) -> Html {
        let is_current = matched.is_some_and(|cur| cur.tag == opt.tag);
        let click = switch_click_expression(&opt.tag);
        HtmlButton::new()
            .r#type("button")
            .class("kxed-menu-item kxed-locale-option")
            .role("menuitem")
            .tabindex(-1)
            .data("kxed-locale-option", &opt.tag)
            .aria("current", if is_current { "true" } else { "false" })
            .attr("x-on:click", click)
            .child(
                HtmlSpan::new()
                    .class("kxed-menu-label")
                    .child(Html::text(&opt.label)),
            )
            .to_html()
    }
}

impl SchemaComponent for LocaleSwitch {
    fn render_schema(&self, ctx: &ClosureCtx<'_>) -> Html {
        self.render_with_context(ctx)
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
    match primary_subtag(ctx.locale().as_str()) {
        "zh" => format!("语言：{current}"),
        "hi" => format!("भाषा: {current}"),
        _ => format!("Language: {current}"),
    }
}

const GLOBE_ICON: &str = "<svg viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><circle cx=\"12\" cy=\"12\" r=\"9\"/><path d=\"M3 12h18\"/><path d=\"M12 3a14 14 0 0 1 0 18a14 14 0 0 1 0 -18\"/></svg>";
