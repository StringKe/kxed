//! 解析 `tokens.css` 与 `color.css`，按 WCAG 2.1 相对亮度公式校验亮暗双主题下的按钮与语义配色对比度不变量。

use std::collections::HashMap;

const TOKENS_CSS: &str = include_str!("../../../../../assets/tokens.css");
const COLOR_CSS: &str = include_str!("../../../../../assets/color.css");
const WCAG_AA_TEXT: f64 = 4.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Theme {
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rgba {
    r: f64,
    g: f64,
    b: f64,
    a: f64,
}

impl Rgba {
    const WHITE: Self = Self::rgb(1.0, 1.0, 1.0);
    const BLACK: Self = Self::rgb(0.0, 0.0, 0.0);
    const TRANSPARENT: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };

    const fn rgb(r: f64, g: f64, b: f64) -> Self {
        Self { r, g, b, a: 1.0 }
    }

    fn over(self, backdrop: Self) -> Self {
        let a = self.a.clamp(0.0, 1.0);
        Self::rgb(
            self.r * a + backdrop.r * (1.0 - a),
            self.g * a + backdrop.g * (1.0 - a),
            self.b * a + backdrop.b * (1.0 - a),
        )
    }

    fn mix(self, weight_pct: f64, other: Self) -> Self {
        let p = (weight_pct / 100.0).clamp(0.0, 1.0);
        let q = 1.0 - p;
        let a = self.a * p + other.a * q;
        if a <= f64::EPSILON {
            return Self::TRANSPARENT;
        }
        Self {
            r: (self.r * self.a * p + other.r * other.a * q) / a,
            g: (self.g * self.a * p + other.g * other.a * q) / a,
            b: (self.b * self.a * p + other.b * other.a * q) / a,
            a,
        }
    }

    fn is_white(self) -> bool {
        (self.r - 1.0).abs() < 1e-6
            && (self.g - 1.0).abs() < 1e-6
            && (self.b - 1.0).abs() < 1e-6
            && (self.a - 1.0).abs() < 1e-6
    }

    fn hex(self) -> String {
        format!(
            "#{:02x}{:02x}{:02x}",
            (self.r.clamp(0.0, 1.0) * 255.0).round() as u8,
            (self.g.clamp(0.0, 1.0) * 255.0).round() as u8,
            (self.b.clamp(0.0, 1.0) * 255.0).round() as u8
        )
    }
}

fn relative_luminance(color: Rgba) -> f64 {
    fn channel(c: f64) -> f64 {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
}

fn contrast_ratio(fg: Rgba, bg: Rgba) -> f64 {
    let fg = fg.over(bg);
    let l1 = relative_luminance(fg);
    let l2 = relative_luminance(bg);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        if let Some(end) = rest[start + 2..].find("*/") {
            rest = &rest[start + 2 + end + 2..];
        } else {
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

fn parse_blocks(css: &str) -> Vec<(String, HashMap<String, String>)> {
    let clean = strip_comments(css);
    let mut blocks = Vec::new();
    let mut depth = 0usize;
    let mut sel_start = 0usize;
    let mut body_start = 0usize;
    let mut selector = String::new();
    for (idx, ch) in clean.char_indices() {
        match ch {
            '{' => {
                if depth == 0 {
                    selector = clean[sel_start..idx].trim().to_owned();
                    body_start = idx + 1;
                }
                depth += 1;
            }
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let body = &clean[body_start..idx];
                    let mut vars = HashMap::new();
                    for decl in body.split(';') {
                        if let Some((prop, val)) = decl.split_once(':') {
                            let prop = prop.trim();
                            if prop.starts_with("--") {
                                vars.insert(prop.to_owned(), val.trim().to_owned());
                            }
                        }
                    }
                    blocks.push((selector.clone(), vars));
                    sel_start = idx + 1;
                }
            }
            _ => {}
        }
    }
    blocks
}

fn build_env(role_class: Option<&str>) -> HashMap<String, String> {
    let mut env = HashMap::new();
    for (sel, vars) in parse_blocks(TOKENS_CSS) {
        if sel == ":root" {
            env.extend(vars);
        }
    }
    if let Some(target) = role_class {
        for (sel, vars) in parse_blocks(COLOR_CSS) {
            if sel.split(',').any(|part| part.trim() == target) {
                env.extend(vars);
            }
        }
    }
    env
}

fn split_top_level(input: &str, delim: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (idx, ch) in input.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            c if c == delim && depth == 0 => {
                parts.push(input[start..idx].trim());
                start = idx + c.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(input[start..].trim());
    parts
}

fn parse_hex(s: &str) -> Option<Rgba> {
    let hex = s.strip_prefix('#')?;
    match hex.len() {
        3 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            Some(Rgba::rgb(r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0))
        }
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some(Rgba::rgb(r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0))
        }
        _ => None,
    }
}

fn eval_color(expr: &str, env: &HashMap<String, String>, theme: Theme, depth: usize) -> Rgba {
    assert!(depth < 32, "cyclic CSS variable while evaluating `{expr}`");
    let expr = expr.trim();
    if let Some(rgb) = parse_hex(expr) {
        return rgb;
    }
    match expr.to_ascii_lowercase().as_str() {
        "white" => return Rgba::WHITE,
        "black" => return Rgba::BLACK,
        "transparent" => return Rgba::TRANSPARENT,
        _ => {}
    }
    if let Some(inner) = expr.strip_prefix("var(").and_then(|s| s.strip_suffix(')')) {
        let parts = split_top_level(inner, ',');
        let name = parts[0];
        if let Some(val) = env.get(name) {
            return eval_color(val, env, theme, depth + 1);
        }
        if parts.len() >= 2 {
            return eval_color(parts[1], env, theme, depth + 1);
        }
        panic!("unresolved CSS variable `{name}`");
    }
    if let Some(inner) = expr
        .strip_prefix("light-dark(")
        .and_then(|s| s.strip_suffix(')'))
    {
        let parts = split_top_level(inner, ',');
        assert_eq!(parts.len(), 2, "invalid light-dark: `{expr}`");
        let chosen = match theme {
            Theme::Light => parts[0],
            Theme::Dark => parts[1],
        };
        return eval_color(chosen, env, theme, depth + 1);
    }
    if let Some(inner) = expr
        .strip_prefix("color-mix(")
        .and_then(|s| s.strip_suffix(')'))
    {
        let parts = split_top_level(inner, ',');
        assert_eq!(parts.len(), 3, "invalid color-mix: `{expr}`");
        let (c1_expr, p1) = split_mix_arg(parts[1]);
        let (c2_expr, p2) = split_mix_arg(parts[2]);
        let c1 = eval_color(c1_expr, env, theme, depth + 1);
        let c2 = eval_color(c2_expr, env, theme, depth + 1);
        let weight = match (p1, p2) {
            (Some(w), _) => w,
            (None, Some(w)) => 100.0 - w,
            (None, None) => 50.0,
        };
        return c1.mix(weight, c2);
    }
    panic!("unsupported CSS color expression: `{expr}`");
}

fn split_mix_arg(arg: &str) -> (&str, Option<f64>) {
    let arg = arg.trim();
    if let Some(last_space) = arg.rfind(char::is_whitespace) {
        let tail = arg[last_space..].trim();
        if let Some(pct) = tail.strip_suffix('%').and_then(|n| n.parse::<f64>().ok()) {
            return (arg[..last_space].trim(), Some(pct));
        }
    }
    (arg, None)
}

fn assert_contrast(label: &str, fg: Rgba, bg: Rgba, min_ratio: f64) {
    let ratio = contrast_ratio(fg, bg);
    assert!(
        ratio >= min_ratio,
        "{label}: contrast {ratio:.2}:1 < {min_ratio:.1}:1 (fg={}, bg={})",
        fg.hex(),
        bg.hex()
    );
}

#[test]
fn semantic_solid_buttons_use_white_foreground_and_pass_wcag_aa_in_light_and_dark() {
    let semantics = [
        ".kxed-color-primary",
        ".kxed-color-success",
        ".kxed-color-warning",
        ".kxed-color-danger",
        ".kxed-color-info",
    ];
    for theme in [Theme::Light, Theme::Dark] {
        for role in semantics {
            let env = build_env(Some(role));
            let fg = eval_color("var(--kxed-role-fg)", &env, theme, 0);
            assert!(
                fg.is_white(),
                "{theme:?} {role}: semantic solid button foreground must be white, got {}",
                fg.hex()
            );
            let bg = eval_color("var(--kxed-role-bg)", &env, theme, 0);
            let hover = eval_color("var(--kxed-role-hover)", &env, theme, 0);
            let active = hover.mix(88.0, Rgba::BLACK);

            assert_contrast(&format!("{theme:?} {role} filled"), fg, bg, WCAG_AA_TEXT);
            assert_contrast(
                &format!("{theme:?} {role} filled:hover"),
                fg,
                hover,
                WCAG_AA_TEXT,
            );
            assert_contrast(
                &format!("{theme:?} {role} filled:active"),
                fg,
                active,
                WCAG_AA_TEXT,
            );
        }
    }
}

#[test]
fn all_named_and_default_solid_buttons_pass_wcag_aa_in_light_and_dark() {
    let roles = [
        ".kxed-color-default",
        ".kxed-color-dark",
        ".kxed-color-gray",
        ".kxed-color-red",
        ".kxed-color-pink",
        ".kxed-color-grape",
        ".kxed-color-violet",
        ".kxed-color-indigo",
        ".kxed-color-blue",
        ".kxed-color-cyan",
        ".kxed-color-teal",
        ".kxed-color-green",
        ".kxed-color-lime",
        ".kxed-color-yellow",
        ".kxed-color-orange",
    ];
    for theme in [Theme::Light, Theme::Dark] {
        for role in roles {
            let env = build_env(Some(role));
            let fg = eval_color("var(--kxed-role-fg)", &env, theme, 0);
            if matches!(role, ".kxed-color-green" | ".kxed-color-orange") {
                assert!(
                    fg.is_white(),
                    "{theme:?} {role}: foreground must be white, got {}",
                    fg.hex()
                );
            }
            let bg = eval_color("var(--kxed-role-bg)", &env, theme, 0);
            let hover = eval_color("var(--kxed-role-hover)", &env, theme, 0);
            let active = if role == ".kxed-color-default" {
                hover.mix(92.0, fg)
            } else if env.contains_key("--kxed-role-active") {
                eval_color("var(--kxed-role-active)", &env, theme, 0)
            } else {
                hover.mix(88.0, Rgba::BLACK)
            };

            assert_contrast(&format!("{theme:?} {role} filled"), fg, bg, WCAG_AA_TEXT);
            assert_contrast(
                &format!("{theme:?} {role} filled:hover"),
                fg,
                hover,
                WCAG_AA_TEXT,
            );
            assert_contrast(
                &format!("{theme:?} {role} filled:active"),
                fg,
                active,
                WCAG_AA_TEXT,
            );
        }
    }
}

#[test]
fn semantic_light_outline_ghost_menu_and_tooltip_pass_wcag_aa_in_light_and_dark() {
    let roles = [
        ".kxed-color-primary",
        ".kxed-color-success",
        ".kxed-color-warning",
        ".kxed-color-danger",
        ".kxed-color-info",
        ".kxed-color-default",
    ];
    for theme in [Theme::Light, Theme::Dark] {
        let root = build_env(None);
        let surface = eval_color("var(--kxed-surface)", &root, theme, 0);
        let text = eval_color("var(--kxed-text)", &root, theme, 0);
        let default_hover = eval_color("var(--kxed-default-hover)", &root, theme, 0);
        let tooltip_bg = eval_color("var(--kxed-tooltip-bg)", &root, theme, 0);
        let tooltip_fg = eval_color("var(--kxed-tooltip-fg)", &root, theme, 0);

        assert_contrast(&format!("{theme:?} menu-item"), text, surface, WCAG_AA_TEXT);
        assert_contrast(
            &format!("{theme:?} menu-item:hover"),
            text,
            default_hover,
            WCAG_AA_TEXT,
        );
        assert_contrast(
            &format!("{theme:?} tooltip"),
            tooltip_fg,
            tooltip_bg,
            WCAG_AA_TEXT,
        );

        for role in roles {
            let env = build_env(Some(role));
            let light_bg = eval_color("var(--kxed-role-light)", &env, theme, 0).over(surface);
            let light_hover =
                eval_color("var(--kxed-role-light-hover)", &env, theme, 0).over(surface);
            let light_fg = eval_color("var(--kxed-role-light-color)", &env, theme, 0);
            let outline_fg = if role == ".kxed-color-default" {
                text
            } else {
                eval_color("var(--kxed-role-outline)", &env, theme, 0)
            };
            let outline_hover =
                eval_color("var(--kxed-role-outline-hover)", &env, theme, 0).over(surface);

            assert_contrast(
                &format!("{theme:?} {role} light"),
                light_fg,
                light_bg,
                WCAG_AA_TEXT,
            );
            assert_contrast(
                &format!("{theme:?} {role} light:hover"),
                light_fg,
                light_hover,
                WCAG_AA_TEXT,
            );
            assert_contrast(
                &format!("{theme:?} {role} outlined"),
                outline_fg,
                surface,
                WCAG_AA_TEXT,
            );
            assert_contrast(
                &format!("{theme:?} {role} outlined:hover"),
                outline_fg,
                outline_hover,
                WCAG_AA_TEXT,
            );
            assert_contrast(
                &format!("{theme:?} {role} ghost"),
                light_fg,
                surface,
                WCAG_AA_TEXT,
            );
            assert_contrast(
                &format!("{theme:?} {role} ghost:hover"),
                light_fg,
                light_hover,
                WCAG_AA_TEXT,
            );
        }
    }
}

#[test]
fn contrast_formula_rejects_low_contrast_regression_pairs() {
    let old_green_6 = parse_hex("#40c057").unwrap();
    let old_green_8 = parse_hex("#2f9e44").unwrap();
    let old_orange_6 = parse_hex("#fd7e14").unwrap();
    assert!(contrast_ratio(Rgba::WHITE, old_green_6) < WCAG_AA_TEXT);
    assert!(contrast_ratio(Rgba::WHITE, old_green_8) < WCAG_AA_TEXT);
    assert!(contrast_ratio(Rgba::WHITE, old_orange_6) < WCAG_AA_TEXT);
}

#[test]
fn app_switcher_tokens_meet_wcag_aa_in_light_and_dark() {
    let env = build_env(None);
    for theme in [Theme::Light, Theme::Dark] {
        let surface = eval_color("var(--kxed-surface)", &env, theme, 0);
        let subtle = eval_color("var(--kxed-subtle)", &env, theme, 0).over(surface);
        let hover = eval_color("var(--kxed-default-hover)", &env, theme, 0).over(surface);
        let primary = eval_color("var(--kxed-primary)", &env, theme, 0).over(surface);
        let primary_light = eval_color("var(--kxed-primary-light)", &env, theme, 0).over(surface);
        let pairs = [
            ("trigger bright/surface", "var(--kxed-bright)", surface),
            ("badge fg/primary", "var(--kxed-primary-fg)", primary),
            ("item text/surface", "var(--kxed-text)", surface),
            ("item text/hover", "var(--kxed-text)", hover),
            ("desc muted/surface", "var(--kxed-muted)", surface),
            ("count text/subtle", "var(--kxed-text)", subtle),
            ("current fg/light", "var(--kxed-primary-light-color)", primary_light),
        ];
        for (label, fg_expr, bg) in pairs {
            let fg = eval_color(fg_expr, &env, theme, 0);
            assert_contrast(&format!("{theme:?} app-switcher {label}"), fg, bg, WCAG_AA_TEXT);
        }
    }
}
