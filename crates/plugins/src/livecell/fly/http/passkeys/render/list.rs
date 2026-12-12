use crate::auth::PasskeyCredential;
use crate::livecell::fly::http::status::RenderedFragment;
use crate::livecell::fly::http::words::Words;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::sdui::{render_timestamp_in_tz, Color, EmptyState, Link, Schema, Size};
use kxed_livecell::{MessageArg, RenderSink, RenderSsr};

pub(super) fn credential_list(
    accounts: &FlyAccounts,
    words: &Words,
    credentials: &[PasskeyCredential],
    csrf: &str,
    return_to: Option<&str>,
    impersonating: bool,
) -> RenderedFragment {
    RenderedFragment::render(|sink| {
        let heading = words.t("fly-passkeys-list-heading");
        let never_used = words.t("fly-passkeys-never-used");
        let never_used_str = never_used.as_str();
        sink.render(kxed_view::view! {
            <div class="kxed-account-form">
                <h2>{heading.as_str()}</h2>
                @if credentials.is_empty() {
                    {kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
                        let mut empty = EmptyState::make()
                            .title(words.t("fly-passkeys-empty"))
                            .description(words.t("fly-passkeys-register-hint"));
                        if !impersonating {
                            empty = empty.actions(
                                Schema::new().component(
                                    Link::make(
                                        words.t_or(
                                            "fly-passkeys-empty-cta",
                                            "添加通行密钥",
                                            "Add passkey",
                                        ),
                                        "#kxed-passkey-name",
                                    )
                                    .external()
                                    .button()
                                    .color(Color::Primary)
                                    .size(Size::Sm),
                                ),
                            );
                        }
                        empty.render_to(sink);
                    })}
                } else {
                    <div class="kxed-sessions-list">
                        @for cred in credentials key=cred.id {
                            <div class="kxed-session-item">
                                <div class="kxed-session-info">
                                    <div class="kxed-session-device">{cred.name.as_str()}</div>
                                    <div class="kxed-session-meta">
                                        {kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
                                            render_labeled_time(
                                                words,
                                                "fly-passkeys-created-at",
                                                cred.created_at,
                                                sink,
                                            );
                                        })}
                                        @match cred.last_used_at {
                                            Some(ts) => {
                                                {kxed_view::Lazy::new(move |sink: &mut RenderSink<'_>| {
                                                    render_labeled_time(
                                                        words,
                                                        "fly-passkeys-last-used-at",
                                                        ts,
                                                        sink,
                                                    );
                                                })}
                                            },
                                            None => {
                                                <span>{never_used_str}</span>
                                            },
                                        }
                                        @if !cred.transports.is_empty() {
                                            <span class="kxed-badge">
                                                {cred
                                                    .transports
                                                    .iter()
                                                    .map(|tr| transport_label(words, tr))
                                                    .collect::<Vec<_>>()
                                                    .join(", ")}
                                            </span>
                                        }
                                    </div>
                                </div>
                                @if !impersonating {
                                    <div class="kxed-session-actions">
                                        {kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
                                            render_delete_passkey_control(
                                                accounts,
                                                words,
                                                cred.id,
                                                csrf,
                                                return_to,
                                                sink,
                                            );
                                        })}
                                    </div>
                                }
                            </div>
                        }
                    </div>
                }
            </div>
        });
    })
}

fn transport_label(words: &Words, transport: &str) -> String {
    match transport.trim().to_ascii_lowercase().as_str() {
        "internal" => words.t_or("fly-passkeys-transport-internal", "本机设备", "This device"),
        "hybrid" => words.t_or(
            "fly-passkeys-transport-hybrid",
            "手机或跨设备",
            "Phone or cross-device",
        ),
        "usb" => words.t_or(
            "fly-passkeys-transport-usb",
            "USB 安全密钥",
            "USB security key",
        ),
        "nfc" => words.t_or(
            "fly-passkeys-transport-nfc",
            "NFC 安全密钥",
            "NFC security key",
        ),
        "ble" => words.t_or(
            "fly-passkeys-transport-ble",
            "蓝牙安全密钥",
            "Bluetooth security key",
        ),
        other => other.to_owned(),
    }
}

fn render_delete_passkey_control(
    accounts: &FlyAccounts,
    words: &Words,
    cred_id: i64,
    csrf: &str,
    return_to: Option<&str>,
    sink: &mut RenderSink<'_>,
) {
    let resource = words.t("fly-passkeys-default-name");
    let confirm_heading = words.t_with(
        "fly-delete-confirm",
        &[
            ("resource", MessageArg::from(resource.clone())),
            ("resource_inline", MessageArg::from(resource.to_lowercase())),
        ],
    );
    let confirm_text = format!("{confirm_heading} {}", words.t("fly-delete-irreversible"));
    let delete_action = accounts.path("passkeys/delete");
    let cred_id_str = cred_id.to_string();
    let delete_button = words.t("fly-passkeys-delete-button");
    let delete_confirm_action = words.t_or(
        "fly-passkeys-delete-confirm-action",
        "确认删除",
        "Delete passkey",
    );
    let back = return_to.and_then(|p| accounts.return_path(p));
    let back_str = back.as_deref();
    sink.render(kxed_view::view! {
        <details class="kxed-fly-sessions-details">
            <summary class="kxed-button kxed-button-outlined kxed-color-danger" data-kxed-size="sm">
                {delete_button.as_str()}
            </summary>
            <p class="kxed-fly-sessions-confirm">{confirm_text.as_str()}</p>
            <form method="post" action={delete_action.as_str()} data-kxed-submit-guard="true">
                <input type="hidden" name="csrf" value={csrf}>
                <input type="hidden" name="id" value={cred_id_str.as_str()}>
                @match back_str {
                    Some(back_val) => {
                        <input type="hidden" name="return_to" value={back_val}>
                    },
                    None => {},
                }
                <button type="submit" class="kxed-button kxed-color-danger" data-kxed-size="sm">
                    {delete_confirm_action.as_str()}
                </button>
            </form>
        </details>
    });
}

fn render_labeled_time(words: &Words, key: &str, unix_secs: i64, sink: &mut RenderSink<'_>) {
    const TIME_SLOT: &str = "\u{E000}";
    let template = words.t_with(key, &[("time", MessageArg::from(TIME_SLOT))]);
    let template_str = template.as_str();
    let time_html = render_timestamp_in_tz(unix_secs, words.timezone());
    let time_ref = &time_html;
    let parts = template_str.split_once(TIME_SLOT);
    sink.render(kxed_view::view! {
        <span>
            @match parts {
                Some((before, after)) => {
                    @if !before.is_empty() {
                        {before}
                    }
                    {kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
                        time_ref.render_to(sink);
                    })}
                    @if !after.is_empty() {
                        {after}
                    }
                },
                None => {
                    {template_str}
                    {kxed_view::Lazy::new(|sink: &mut RenderSink<'_>| {
                        time_ref.render_to(sink);
                    })}
                },
            }
        </span>
    });
}
