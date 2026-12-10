//! Rust 级主题定制：`PanelTheme` 生成主色派生 CSS 变量、圆角与自定义 token，并在首屏 `theme_script` 注入默认明暗策略。

use crate::{AssetSource, HeadTag, Script, ScriptOrder};
use std::collections::BTreeMap;

/// 默认暗色模式的首屏阻塞主题脚本（本地无偏好时生效 `dark`，用户显式选择 `light`/`dark`/`system` 后跟随偏好）。
pub(crate) const THEME_SCRIPT_DARK: &str = r#";(function () {
  var root = document.documentElement
  var mode = 'dark'
  try {
    var stored = window.localStorage.getItem('kxed-theme')
    if (stored === 'light' || stored === 'dark') {
      mode = stored
    } else if (stored === 'system') {
      mode = window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light'
    }
  } catch (error) {}
  root.setAttribute('data-kxed-theme', mode)
  document.addEventListener('click', function (event) {
    var target = event.target
    if (!target || typeof target.closest !== 'function') return
    var btn = target.closest('[data-kxed-password-toggle]')
    if (!btn) return
    var id = btn.getAttribute('data-kxed-password-toggle')
    var input = id ? document.getElementById(id) : null
    if (!input) return
    var showing = input.type === 'password'
    input.type = showing ? 'text' : 'password'
    var label = btn.getAttribute(showing ? 'data-kxed-hide-label' : 'data-kxed-show-label') || (showing ? 'Hide' : 'Show')
    btn.setAttribute('aria-pressed', showing ? 'true' : 'false')
    btn.setAttribute('aria-label', label)
    btn.setAttribute('title', label)
  })
})()
"#;

/// 默认浅色模式的首屏阻塞主题脚本（本地无偏好时生效 `light`，用户显式选择 `light`/`dark`/`system` 后跟随偏好）。
pub(crate) const THEME_SCRIPT_LIGHT: &str = r#";(function () {
  var root = document.documentElement
  var mode = 'light'
  try {
    var stored = window.localStorage.getItem('kxed-theme')
    if (stored === 'light' || stored === 'dark') {
      mode = stored
    } else if (stored === 'system') {
      mode = window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light'
    }
  } catch (error) {}
  root.setAttribute('data-kxed-theme', mode)
  document.addEventListener('click', function (event) {
    var target = event.target
    if (!target || typeof target.closest !== 'function') return
    var btn = target.closest('[data-kxed-password-toggle]')
    if (!btn) return
    var id = btn.getAttribute('data-kxed-password-toggle')
    var input = id ? document.getElementById(id) : null
    if (!input) return
    var showing = input.type === 'password'
    input.type = showing ? 'text' : 'password'
    var label = btn.getAttribute(showing ? 'data-kxed-hide-label' : 'data-kxed-show-label') || (showing ? 'Hide' : 'Show')
    btn.setAttribute('aria-pressed', showing ? 'true' : 'false')
    btn.setAttribute('aria-label', label)
    btn.setAttribute('title', label)
  })
})()
"#;

/// 主题圆角预设，映射到 `--kxed-radius`。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Radius {
    None,
    Xs,
    Sm,
    Md,
    Lg,
    Xl,
    Pill,
}

impl Radius {
    pub const fn css_value(self) -> &'static str {
        match self {
            Self::None => "0px",
            Self::Xs => "var(--kxed-radius-xs)",
            Self::Sm => "var(--kxed-radius-sm)",
            Self::Md => "var(--kxed-radius-md)",
            Self::Lg => "var(--kxed-radius-lg, 0.875rem)",
            Self::Xl => "var(--kxed-radius-xl)",
            Self::Pill => "var(--kxed-radius-pill)",
        }
    }
}

/// 本地无偏好时的默认配色策略（开启 `sdui` feature 时可直接传入 `sdui::ThemeMode`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemePreference {
    pub const fn value(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

#[cfg(feature = "sdui")]
impl From<crate::sdui::ThemeMode> for ThemePreference {
    fn from(mode: crate::sdui::ThemeMode) -> Self {
        match mode {
            crate::sdui::ThemeMode::System => Self::System,
            crate::sdui::ThemeMode::Light => Self::Light,
            crate::sdui::ThemeMode::Dark => Self::Dark,
        }
    }
}

/// 品牌主色：支持内置色板名（如 `Color::Indigo` / `"teal"`）或合法 CSS 颜色字面量（如 `"#4f46e5"`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrimaryColor {
    Palette(&'static str),
    Custom(String),
}

impl PrimaryColor {
    fn from_name_or_css(raw: &str) -> Self {
        let trimmed = raw.trim();
        if let Some(palette) = parse_palette_name(trimmed) {
            Self::Palette(palette)
        } else {
            Self::Custom(trimmed.to_owned())
        }
    }
}

impl From<&str> for PrimaryColor {
    fn from(value: &str) -> Self {
        Self::from_name_or_css(value)
    }
}

impl From<String> for PrimaryColor {
    fn from(value: String) -> Self {
        Self::from_name_or_css(&value)
    }
}

#[cfg(feature = "sdui")]
impl From<crate::sdui::Color> for PrimaryColor {
    fn from(color: crate::sdui::Color) -> Self {
        let name = color
            .class()
            .strip_prefix("kxed-color-")
            .unwrap_or(color.class());
        if let Some(palette) = parse_palette_name(name) {
            return Self::Palette(palette);
        }
        Self::Custom(color.css_var().to_owned())
    }
}

fn parse_palette_name(raw: &str) -> Option<&'static str> {
    match raw.to_ascii_lowercase().as_str() {
        "primary" | "blue" => Some("blue"),
        "danger" | "red" => Some("red"),
        "success" | "green" => Some("green"),
        "warning" | "orange" => Some("orange"),
        "info" | "cyan" => Some("cyan"),
        "indigo" => Some("indigo"),
        "violet" => Some("violet"),
        "grape" => Some("grape"),
        "pink" => Some("pink"),
        "teal" => Some("teal"),
        "lime" => Some("lime"),
        "yellow" => Some("yellow"),
        "gray" => Some("gray"),
        "dark" => Some("dark"),
        _ => None,
    }
}

/// Rust 级主题配置：在 `page::Layout::theme` 与 `fly::Panel::theme` 中声明品牌主色、圆角、默认明暗策略及自定义 CSS token。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PanelTheme {
    primary: Option<PrimaryColor>,
    radius: Option<Radius>,
    default_mode: Option<ThemePreference>,
    tokens: BTreeMap<String, String>,
}

impl PanelTheme {
    pub fn new() -> Self {
        Self::default()
    }

    /// 设置品牌主色，自动派生 `--kxed-primary`、`--kxed-primary-hover`、`--kxed-primary-fg`、`--kxed-primary-light*`、`--kxed-primary-text`、`--kxed-primary-outline-hover` 与 `--kxed-ring`。
    pub fn primary(mut self, color: impl Into<PrimaryColor>) -> Self {
        self.primary = Some(color.into());
        self
    }

    /// 设置全局基础圆角 `--kxed-radius`。
    pub fn radius(mut self, radius: Radius) -> Self {
        self.radius = Some(radius);
        self
    }

    /// 设置本地无偏好时的默认配色模式（`ThemeMode::Dark` / `ThemeMode::Light` / `ThemeMode::System`），并注入首屏同步 `theme_script` 防止闪烁。
    pub fn default_mode(mut self, mode: impl Into<ThemePreference>) -> Self {
        self.default_mode = Some(mode.into());
        self
    }

    /// 覆写任意 `--kxed-*` 或自定义 CSS 变量；非法变量名或含注入字符的值会被安全忽略。
    pub fn token(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        let name = name.into();
        let value = value.into();
        let trimmed_name = name.trim();
        let trimmed_value = value.trim();
        if is_safe_css_var_name(trimmed_name) && is_safe_css_value(trimmed_value) {
            self.tokens
                .insert(trimmed_name.to_owned(), trimmed_value.to_owned());
        }
        self
    }

    pub fn current_default_mode(&self) -> ThemePreference {
        self.default_mode.unwrap_or(ThemePreference::System)
    }

    pub fn current_radius(&self) -> Option<Radius> {
        self.radius
    }

    pub fn current_primary(&self) -> Option<&PrimaryColor> {
        self.primary.as_ref()
    }

    pub fn custom_tokens(&self) -> &BTreeMap<String, String> {
        &self.tokens
    }

    /// 供 `page::Layout` 替换同源 `assets/theme.js` 的首屏脚本；`System` 沿用内置默认脚本返回 `None`。
    pub(crate) fn theme_script(&self) -> Option<Script> {
        let content = match self.current_default_mode() {
            ThemePreference::System => return None,
            ThemePreference::Dark => THEME_SCRIPT_DARK,
            ThemePreference::Light => THEME_SCRIPT_LIGHT,
        };
        Some(Script {
            source: AssetSource::File {
                logical_path: "assets/theme.js",
                content,
            },
            defer: false,
            module: false,
            order: ScriptOrder::BeforeAlpine,
        })
    }

    /// 生成 `:root { ... }` CSS 覆写规则；无任何视觉 token 改动时返回 `None`。
    pub fn to_css(&self) -> Option<String> {
        let mut declarations = Vec::new();
        if let Some(primary) = &self.primary {
            append_primary_declarations(&mut declarations, primary);
        }
        if let Some(radius) = self.radius {
            declarations.push(format!("--kxed-radius:{};", radius.css_value()));
        }
        for (name, value) in &self.tokens {
            declarations.push(format!("{name}:{value};"));
        }
        if declarations.is_empty() {
            return None;
        }
        Some(format!(":root{{{}}}", declarations.concat()))
    }

    /// 生成可放入 `<head>` 的内联 `<style data-kxed-theme-vars="true">` 标签。
    pub fn style_tag(&self) -> Option<HeadTag> {
        let css = self.to_css()?;
        let mut tag = HeadTag::inline_style(css);
        if let Some(attrs) = tag.attributes_mut() {
            attrs.insert("data-kxed-theme-vars".to_owned(), "true".to_owned());
        }
        Some(tag)
    }
}

fn append_primary_declarations(out: &mut Vec<String>, primary: &PrimaryColor) {
    match primary {
        PrimaryColor::Palette(p) => {
            let (solid, hover) = if *p == "cyan" {
                (
                    "var(--kxed-cyan-9)".to_owned(),
                    "color-mix(in srgb, var(--kxed-cyan-9) 88%, black)".to_owned(),
                )
            } else {
                (format!("var(--kxed-{p}-8)"), format!("var(--kxed-{p}-9)"))
            };
            out.push(format!("--kxed-primary:{solid};"));
            out.push(format!("--kxed-primary-hover:{hover};"));
            out.push("--kxed-primary-fg:var(--kxed-white);".to_owned());
            out.push(format!(
                "--kxed-primary-light:color-mix(in srgb, var(--kxed-{p}-6) 10%, transparent);"
            ));
            out.push(format!(
                "--kxed-primary-light:light-dark(color-mix(in srgb, var(--kxed-{p}-6) 10%, transparent), color-mix(in srgb, var(--kxed-{p}-6) 15%, transparent));"
            ));
            out.push(format!(
                "--kxed-primary-light-hover:color-mix(in srgb, var(--kxed-{p}-6) 12%, transparent);"
            ));
            out.push(format!(
                "--kxed-primary-light-hover:light-dark(color-mix(in srgb, var(--kxed-{p}-6) 12%, transparent), color-mix(in srgb, var(--kxed-{p}-6) 20%, transparent));"
            ));
            out.push(format!(
                "--kxed-primary-light-color:light-dark(var(--kxed-{p}-9), var(--kxed-{p}-3));"
            ));
            out.push(format!("--kxed-primary-text:var(--kxed-{p}-text);"));
            out.push(format!(
                "--kxed-primary-outline-hover:light-dark(color-mix(in srgb, var(--kxed-{p}-6) 5%, transparent), color-mix(in srgb, var(--kxed-{p}-4) 5%, transparent));"
            ));
            out.push(format!(
                "--kxed-ring:light-dark(var(--kxed-primary), var(--kxed-{p}-4));"
            ));
        }
        PrimaryColor::Custom(value) => {
            if !is_safe_css_value(value) {
                return;
            }
            out.push(format!("--kxed-primary:{value};"));
            out.push(format!(
                "--kxed-primary-hover:color-mix(in srgb, {value} 88%, black);"
            ));
            out.push("--kxed-primary-fg:var(--kxed-white);".to_owned());
            out.push(format!(
                "--kxed-primary-light:light-dark(color-mix(in srgb, {value} 10%, transparent), color-mix(in srgb, {value} 15%, transparent));"
            ));
            out.push(format!(
                "--kxed-primary-light-hover:light-dark(color-mix(in srgb, {value} 12%, transparent), color-mix(in srgb, {value} 20%, transparent));"
            ));
            out.push(format!(
                "--kxed-primary-light-color:light-dark({value}, color-mix(in srgb, {value} 72%, white));"
            ));
            out.push(format!(
                "--kxed-primary-text:light-dark({value}, color-mix(in srgb, {value} 72%, white));"
            ));
            out.push(format!(
                "--kxed-primary-outline-hover:light-dark(color-mix(in srgb, {value} 5%, transparent), color-mix(in srgb, {value} 10%, transparent));"
            ));
            out.push(format!(
                "--kxed-ring:light-dark({value}, color-mix(in srgb, {value} 70%, white));"
            ));
        }
    }
}

fn is_safe_css_var_name(name: &str) -> bool {
    name.starts_with("--")
        && name.len() > 2
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn is_safe_css_value(value: &str) -> bool {
    !value.is_empty()
        && !value
            .chars()
            .any(|c| matches!(c, '{' | '}' | ';' | '<' | '>' | '\n' | '\r' | '\0'))
        && !value.to_ascii_lowercase().contains("</style")
}
