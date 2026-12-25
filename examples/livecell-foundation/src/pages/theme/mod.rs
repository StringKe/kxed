//! 主题页：把 tokens.css 的色板、语义色、表面色、圆角、间距、字号、标题与阴影逐项摆出来，配一张按钮变体矩阵和 kxed 与 Mantine 的变量对照表，亮暗可切，供对着 mantine.dev 逐项核对。

mod mapping;

use kxed::plugins::livecell::sdui::{
    ActionIcon, Button, Color, LiveComponent, RenderCtx, RenderSsr, SchemaRender, Variant, icons,
};
use kxed::view::{View, view};

const PALETTE: [&str; 14] = [
    "dark", "gray", "red", "pink", "grape", "violet", "indigo", "blue", "cyan", "teal", "green",
    "lime", "yellow", "orange",
];
const SEMANTIC: [&str; 5] = ["primary", "success", "warning", "danger", "info"];
const SEMANTIC_SUFFIXES: [&str; 7] = [
    "",
    "-hover",
    "-light",
    "-light-hover",
    "-light-color",
    "-text",
    "-outline-hover",
];
const SURFACES: [&str; 26] = [
    "body",
    "surface",
    "surface-elevated",
    "subtle",
    "default-hover",
    "readonly",
    "text",
    "bright",
    "muted",
    "placeholder",
    "border",
    "divider",
    "code-bg",
    "track",
    "skeleton",
    "disabled",
    "disabled-color",
    "disabled-border",
    "tooltip-bg",
    "overlay",
    "mark-bg",
    "table-head-bg",
    "segmented-bg",
    "segmented-thumb",
    "rating-empty",
    "rating-fill",
];
const SIZES: [&str; 5] = ["xs", "sm", "md", "lg", "xl"];
const HEADINGS: [&str; 6] = ["h1", "h2", "h3", "h4", "h5", "h6"];
const VARIANTS: [(Variant, &str); 7] = [
    (Variant::Default, "default"),
    (Variant::Filled, "filled"),
    (Variant::Light, "light"),
    (Variant::Outline, "outline"),
    (Variant::Subtle, "subtle"),
    (Variant::Transparent, "transparent"),
    (Variant::White, "white"),
];
const BUTTON_COLORS: [(Color, &str); 19] = [
    (Color::Primary, "primary"),
    (Color::Success, "success"),
    (Color::Warning, "warning"),
    (Color::Danger, "danger"),
    (Color::Info, "info"),
    (Color::Dark, "dark"),
    (Color::Gray, "gray"),
    (Color::Red, "red"),
    (Color::Pink, "pink"),
    (Color::Grape, "grape"),
    (Color::Violet, "violet"),
    (Color::Indigo, "indigo"),
    (Color::Blue, "blue"),
    (Color::Cyan, "cyan"),
    (Color::Teal, "teal"),
    (Color::Green, "green"),
    (Color::Lime, "lime"),
    (Color::Yellow, "yellow"),
    (Color::Orange, "orange"),
];

#[derive(Default)]
pub struct ThemePage;

impl LiveComponent for ThemePage {
    fn title(&self) -> Option<String> {
        Some("Theme".to_string())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        view! {
            <section class="theme-page">
                {super::chrome::nav_bar("/theme")}
                <h1>"Theme"</h1>
                <p class="foundation-lead">"tokens.css 的取值以 Mantine 9.9.1 默认主题为准，切换亮暗后逐项对照 https://mantine.dev/theming/colors/ 。"</p>
                <div class="foundation-row" x-data="{mode: $theme.mode}">
                    @for mode in ["light", "dark", "system"] key=mode {
                        <button type="button" class="kxed-button kxed-button-default" data-theme-mode={mode}
                            x-bind:aria-pressed={format!("mode === '{mode}'")}
                            x-on:click={format!("mode = $theme.set('{mode}')")}>{mode}</button>
                    }
                </div>
                {palette()}
                {semantic()}
                {buttons(ctx)}
                {surfaces()}
                {scales()}
                {typography()}
                {mapping_table()}
            </section>
        }
    }
}

fn swatch(var: String, label: String) -> impl View {
    let style = format!("background:var({var})");
    view! {
        <div class="theme-swatch" title={var.as_str()}>
            <span class="theme-swatch-color" style={style.as_str()}></span>
            <span class="theme-swatch-label">{label.as_str()}</span>
        </div>
    }
}

fn palette() -> impl View {
    view! {
        <h2>"Palette"</h2>
        <div class="theme-grid">
            @for color in PALETTE key=color {
                <div class="theme-row" data-theme-palette={color}>
                    <span class="theme-row-name">{color}</span>
                    @for shade in 0..10 key=shade {
                        {swatch(format!("--kxed-{color}-{shade}"), shade.to_string())}
                    }
                </div>
            }
        </div>
    }
}

fn semantic() -> impl View {
    view! {
        <h2>"Semantic"</h2>
        <div class="theme-grid">
            @for role in SEMANTIC key=role {
                <div class="theme-row" data-theme-semantic={role}>
                    <span class="theme-row-name">{role}</span>
                    @for suffix in SEMANTIC_SUFFIXES key=suffix {
                        {swatch(format!("--kxed-{role}{suffix}"), suffix.trim_start_matches('-').to_string())}
                    }
                </div>
            }
        </div>
    }
}

/// 首行是变体与颜色都不写的默认按钮；其下是变体 × 颜色矩阵，最后一列是禁用态。变体名与 Mantine Button 的 variant 一一对应，default 行颜色不参与。
fn buttons(ctx: RenderCtx<'_>) -> impl View + '_ {
    view! {
        <h2>"Button variants"</h2>
        <div class="theme-matrix">
            <div class="theme-row" data-theme-variant="unset">
                <span class="theme-row-name">"unset"</span>
                {ctx.render(Button::make("Button"))}
                {ctx.render(Button::make("disabled").disabled())}
            </div>
            @for (variant, vname) in VARIANTS key=vname {
                <div class="theme-row" data-theme-variant={vname}>
                    <span class="theme-row-name">{vname}</span>
                    @for (color, cname) in BUTTON_COLORS key=cname {
                        {ctx.render(Button::make(cname).color(color).variant(variant))}
                    }
                    {ctx.render(Button::make("disabled").variant(variant).disabled())}
                </div>
            }
        </div>
        <h2>"ActionIcon variants"</h2>
        <div class="theme-matrix">
            <div class="theme-row" data-theme-action-icon="unset">
                <span class="theme-row-name">"unset"</span>
                {ctx.render(ActionIcon::make("Settings", icons::settings()))}
                {ctx.render(ActionIcon::make("disabled", icons::settings()).disabled())}
            </div>
            @for (variant, vname) in VARIANTS key=vname {
                <div class="theme-row" data-theme-action-icon={vname}>
                    <span class="theme-row-name">{vname}</span>
                    @for (color, cname) in BUTTON_COLORS key=cname {
                        {ctx.render(ActionIcon::make(cname, icons::settings()).color(color).variant(variant))}
                    }
                    {ctx.render(ActionIcon::make("disabled", icons::settings()).variant(variant).disabled())}
                </div>
            }
        </div>
    }
}

fn surfaces() -> impl View {
    view! {
        <h2>"Surfaces & text"</h2>
        <div class="theme-row theme-wrap">
            @for name in SURFACES key=name {
                {swatch(format!("--kxed-{name}"), name.to_string())}
            }
        </div>
    }
}

fn scales() -> impl View {
    view! {
        <h2>"Radius"</h2>
        <div class="theme-row theme-wrap">
            @for size in SIZES key=size {
                <div class="theme-radius" style={format!("border-radius:var(--kxed-radius-{size})")}>{size}</div>
            }
        </div>
        <h2>"Spacing"</h2>
        <div class="theme-grid">
            @for size in SIZES key=size {
                <div class="theme-row">
                    <span class="theme-row-name">{size}</span>
                    <span class="theme-spacing" style={format!("width:var(--kxed-spacing-{size})")}></span>
                </div>
            }
        </div>
        <h2>"Shadows"</h2>
        <div class="theme-row theme-wrap">
            @for size in SIZES key=size {
                <div class="theme-shadow" style={format!("box-shadow:var(--kxed-shadow-{size})")}>{size}</div>
            }
        </div>
    }
}

fn typography() -> impl View {
    view! {
        <h2>"Font sizes"</h2>
        @for size in SIZES key=size {
            <p class="theme-type" style={format!("font-size:var(--kxed-font-size-{size});line-height:var(--kxed-line-height-{size})")}>
                {format!("{size}: The quick brown fox 敏捷的棕色狐狸")}
            </p>
        }
        <h2>"Headings"</h2>
        @for level in HEADINGS key=level {
            <p class="theme-type theme-heading" style={format!("font-size:var(--kxed-font-size-{level});line-height:var(--kxed-line-height-{level})")}>
                {format!("{level} Livecell 主题")}
            </p>
        }
    }
}

fn mapping_table() -> impl View {
    view! {
        <h2>"kxed -> Mantine"</h2>
        <table class="theme-table">
            <thead><tr><th>"kxed"</th><th>"Mantine 9.9.1"</th><th>"说明"</th></tr></thead>
            <tbody>
                @for (kxed, mantine, note) in mapping::MAPPED.iter().copied() key=kxed {
                    <tr><td><code>{kxed}</code></td><td><code>{mantine}</code></td><td>{note}</td></tr>
                }
            </tbody>
        </table>
        <h2>"取值不同或没有对应物"</h2>
        <table class="theme-table">
            <thead><tr><th>"kxed"</th><th>"原因"</th></tr></thead>
            <tbody>
                @for (kxed, why) in mapping::UNMAPPED.iter().copied() key=kxed {
                    <tr><td><code>{kxed}</code></td><td>{why}</td></tr>
                }
            </tbody>
        </table>
    }
}
