//! 解析 `tokens.css`、`color.css` 与 `button-variants.css`，在亮暗双主题下校验实心变体的前景色，并按 WCAG 2.1 相对亮度公式校验正文类文字的对比度。

use std::collections::HashMap;

const TOKENS_CSS: &str = include_str!("../../../../../assets/tokens.css");
const COLOR_CSS: &str = concat!(
    include_str!("../../../../../assets/color.css"),
    include_str!("../../../../../assets/button-variants.css"),
);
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
                    let head = clean[sel_start..idx].trim();
                    if head.starts_with("@layer") {
                        sel_start = idx + 1;
                        continue;
                    }
                    selector = head.to_owned();
                    body_start = idx + 1;
                }
                depth += 1;
            }
            // 层的外壳不计深度，所以这里只会遇到层顺序声明的分号与外壳的右括号。
            ';' | '}' if depth == 0 => sel_start = idx + 1,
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
            Some(Rgba::rgb(
                r as f64 / 255.0,
                g as f64 / 255.0,
                b as f64 / 255.0,
            ))
        }
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some(Rgba::rgb(
                r as f64 / 255.0,
                g as f64 / 255.0,
                b as f64 / 255.0,
            ))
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

/// Mantine 不开 autoContrast，实心变体在任何颜色上都配白字；中性按钮用 bright（亮黑暗白）。
#[test]
fn solid_buttons_use_white_foreground_and_default_uses_bright_text() {
    let roles = [
        ".kxed-color-primary",
        ".kxed-color-success",
        ".kxed-color-warning",
        ".kxed-color-danger",
        ".kxed-color-info",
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
            assert!(
                fg.is_white(),
                "{theme:?} {role}: solid foreground must be white, got {}",
                fg.hex()
            );
        }
        let default_fg = eval_color(
            "var(--kxed-button-color)",
            &build_env(Some(".kxed-button-default")),
            theme,
            0,
        );
        let bright = eval_color("var(--kxed-bright)", &build_env(None), theme, 0);
        assert_eq!(
            default_fg.hex(),
            bright.hex(),
            "{theme:?} default foreground"
        );
    }
}

/// 状态色的实心、浅底与描边按 Mantine 取值，不要求 4.5:1；正文、菜单、提示与中性按钮的文字在 Mantine 取值下仍满足 AA，由本用例校验。
#[test]
fn neutral_text_meets_wcag_aa_on_every_surface_in_light_and_dark() {
    let env = build_env(None);
    for theme in [Theme::Light, Theme::Dark] {
        let surface = eval_color("var(--kxed-surface)", &env, theme, 0);
        for (label, fg_expr, bg_expr) in [
            ("text/body", "var(--kxed-text)", "var(--kxed-body)"),
            ("text/surface", "var(--kxed-text)", "var(--kxed-surface)"),
            (
                "text/elevated",
                "var(--kxed-text)",
                "var(--kxed-surface-elevated)",
            ),
            ("text/subtle", "var(--kxed-text)", "var(--kxed-subtle)"),
            (
                "text/default-hover",
                "var(--kxed-text)",
                "var(--kxed-default-hover)",
            ),
            (
                "bright/surface",
                "var(--kxed-bright)",
                "var(--kxed-surface)",
            ),
            (
                "tooltip",
                "var(--kxed-tooltip-fg)",
                "var(--kxed-tooltip-bg)",
            ),
        ] {
            let fg = eval_color(fg_expr, &env, theme, 0);
            let bg = eval_color(bg_expr, &env, theme, 0).over(surface);
            assert_contrast(&format!("{theme:?} {label}"), fg, bg, WCAG_AA_TEXT);
        }
    }
}
