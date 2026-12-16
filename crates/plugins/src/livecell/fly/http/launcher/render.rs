use super::{normalize_launcher_path, AppLauncherCard, AppLauncherConfig};
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::switcher_sync::is_safe_switcher_url;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::fly::{ViewerTimezone, ADMIN_STYLE};
use kxed_livecell::sdui::panel::TimezoneSwitch;
use kxed_livecell::sdui::{
    AppLayout, Brand, ClosureCtx, Color, Link, PostForm, PreEscaped, RenderCtx, RenderOperation,
    RenderSink, RenderSsr, SchemaComponent, SchemaRender, Size, UserMenu, Viewer, ViewerProfile,
};
use kxed_utils::codec::encode_url_component;

#[allow(clippy::too_many_arguments)]
pub(super) fn render_launcher_document(
    words: &Words,
    accounts: Option<&FlyAccounts>,
    viewer: &Viewer,
    profile: &ViewerProfile,
    cards: &[AppLauncherCard],
    config: &AppLauncherConfig,
    accounts_base: &str,
    csrf_token: Option<&str>,
) -> String {
    let state = serde_json::Value::Null;
    let base_ctx = RenderCtx::new("kxed-fly-launcher", 0)
        .with_locale(words.language().locale(), words.language().catalog());
    let schema_ctx = base_ctx.with_schema(&state, viewer, RenderOperation::Direct);
    let ctx = schema_ctx.with_viewer_profile(profile);

    let route_path = normalize_launcher_path(&config.path);
    let brand_title = config
        .brand
        .clone()
        .unwrap_or_else(|| words.t("fly-app-launcher"));
    let heading = config
        .heading
        .clone()
        .unwrap_or_else(|| words.t("fly-launcher-heading"));
    let subheading = config
        .subheading
        .clone()
        .unwrap_or_else(|| words.t("fly-launcher-subheading"));

    let mut brand = Brand::make(brand_title.clone()).url(route_path.clone());
    if let Some(logo) = config.brand_logo_html.as_ref() {
        brand = brand.logo(PreEscaped(logo.clone()));
    } else if let Some(explicit) = accounts.and_then(FlyAccounts::account_brand) {
        brand = brand.logo(PreEscaped(explicit.to_owned())).hidden_name();
    }

    let body = LauncherCardsGrid {
        cards: cards.to_vec(),
        strict_production_urls: config.strict_production_urls,
        empty_title: words.t("fly-launcher-empty-title"),
        empty_body: words.t("fly-launcher-empty-body"),
        unavailable_label: words.t("fly-launcher-unavailable"),
        open_label: words.t("fly-launcher-open-app"),
    };
    let mut layout = AppLayout::make()
        .brand(brand)
        .heading(heading.clone())
        .subheading(subheading)
        .wide()
        .child(body);

    if let Some(url) = config
        .console_url
        .as_deref()
        .filter(|url| is_safe_switcher_url(url, config.strict_production_urls))
    {
        let label = config
            .console_label
            .clone()
            .unwrap_or_else(|| words.t("fly-launcher-console"));
        layout = layout.topbar_end(
            Link::make(label, url)
                .button()
                .color(Color::Primary)
                .size(Size::Sm),
        );
    }

    if let Some(switcher) = accounts.and_then(FlyAccounts::configured_timezone_switcher) {
        let current_tz = words
            .timezone()
            .and_then(|raw| ViewerTimezone::new(raw).ok())
            .unwrap_or_else(|| switcher.current_default_timezone().clone());
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let tz_widget = TimezoneSwitch::make(
            current_tz.as_str(),
            switcher.current_options().iter().cloned(),
        )
        .clock_text(current_tz.format_datetime(now_secs))
        .cookie_name(switcher.current_cookie_name())
        .aria_label(words.t("fly-timezone-switch"));
        layout = layout.topbar_end(tz_widget);
    }

    let base = accounts_base.trim_end_matches('/');
    let back = format!("return_to={}", encode_url_component(&route_path));
    let mut user_menu = UserMenu::from_profile(profile)
        .key("fly-launcher-account")
        .align_end()
        .link(Link::make(
            words.t("fly-account-profile"),
            format!("{base}/profile?{back}"),
        ))
        .link(Link::make(
            words.t("fly-account-session"),
            format!("{base}/sessions?{back}"),
        ));
    if accounts.is_none_or(|a| a.api_tokens_enabled() || a.is_stateless_spoke()) {
        user_menu = user_menu.link(Link::make(
            words.t("fly-api-tokens-title"),
            format!("{base}/tokens?{back}"),
        ));
    }
    user_menu = user_menu.divider();
    let sign_out_label = words.t("fly-account-sign-out");
    let user_menu = match csrf_token.filter(|token| !token.is_empty()) {
        Some(token) => user_menu.post_form(
            PostForm::make(sign_out_label, format!("{base}/logout")).csrf(token),
        ),
        None => user_menu.link(Link::make(sign_out_label, format!("{base}/logout?{back}"))),
    };
    layout = layout.topbar_end(user_menu);

    let title = format!("{heading} · {brand_title}");
    let rendered = kxed_view::view! {
        <div class="kxed-fly">
            {ctx.render_ref(&layout)}
        </div>
    };
    words.render_panel_document(&title, rendered, true, &[ADMIN_STYLE])
}

struct LauncherCardsGrid {
    cards: Vec<AppLauncherCard>,
    strict_production_urls: bool,
    empty_title: String,
    empty_body: String,
    unavailable_label: String,
    open_label: String,
}

impl SchemaComponent for LauncherCardsGrid {
    fn render_schema(&self, _ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let view = kxed_view::view! {
            @if self.cards.is_empty() {
                <div class="kxed-fly-launcher-empty" data-launcher-empty="true" style="padding:40px 24px;text-align:center;border:1px dashed var(--kxed-border,rgba(148,163,184,0.35));border-radius:12px;">
                    <div style="font-size:1rem;font-weight:600;margin-bottom:6px;">{self.empty_title.as_str()}</div>
                    <div style="font-size:0.875rem;color:var(--kxed-text-muted,#64748b);">{self.empty_body.as_str()}</div>
                </div>
            } else {
                <div class="kxed-fly-launcher-grid" style="display:grid;grid-template-columns:repeat(auto-fill,minmax(280px,1fr));align-items:stretch;gap:16px;">
                    @for card in &self.cards {
                        @if is_safe_switcher_url(&card.url, self.strict_production_urls) {
                            <a
                                data-launcher-app={card.slug.as_str()}
                                href={card.url.as_str()}
                                class="kxed-fly-launcher-card"
                                style="display:flex;flex-direction:column;justify-content:space-between;height:100%;box-sizing:border-box;padding:18px;border-radius:12px;border:1px solid var(--kxed-border,rgba(148,163,184,0.28));background:var(--kxed-surface,transparent);text-decoration:none;color:inherit;"
                            >
                                {render_card_inner(card, Some(self.open_label.as_str()), None)}
                            </a>
                        } else {
                            <div
                                data-launcher-app={card.slug.as_str()}
                                data-launcher-unavailable="true"
                                aria-disabled="true"
                                class="kxed-fly-launcher-card kxed-fly-launcher-card--disabled"
                                style="display:flex;flex-direction:column;justify-content:space-between;height:100%;box-sizing:border-box;padding:18px;border-radius:12px;border:1px solid var(--kxed-border,rgba(148,163,184,0.28));opacity:0.65;"
                            >
                                {render_card_inner(card, None, Some(self.unavailable_label.as_str()))}
                            </div>
                        }
                    }
                </div>
            }
        };
        view.render_to(sink);
    }
}

fn render_card_inner<'a>(
    card: &'a AppLauncherCard,
    open_label: Option<&'a str>,
    unavailable_label: Option<&'a str>,
) -> impl RenderSsr + 'a {
    kxed_view::view! {
        <div>
            <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;margin-bottom:8px;">
                <div style="display:flex;align-items:center;gap:10px;min-width:0;">
                    @if let Some(icon) = card.icon_html.as_deref() {
                        <span style="display:inline-flex;align-items:center;justify-content:center;flex-shrink:0;">{PreEscaped(icon)}</span>
                    }
                    <span style="font-size:1rem;font-weight:600;">{card.name.as_str()}</span>
                </div>
                @if let Some(badge) = card.badge.as_deref() {
                    <span class="kxed-badge">{badge}</span>
                }
            </div>
            @if let Some(category) = card.category.as_deref() {
                <div style="font-size:0.75rem;color:var(--kxed-text-muted,#64748b);margin-bottom:6px;">{category}</div>
            }
            @if let Some(description) = card.description.as_deref() {
                <div style="font-size:0.875rem;color:var(--kxed-text-muted,#64748b);line-height:1.5;">{description}</div>
            }
        </div>
        <div style="margin-top:14px;font-size:0.8125rem;font-weight:500;">
            @if let Some(open) = open_label {
                <span>{open}</span>
            } else if let Some(unavailable) = unavailable_label {
                <span style="color:var(--kxed-text-muted,#64748b);">{unavailable}</span>
            }
        </div>
    }
}
