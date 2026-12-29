use super::support::Render;
use crate::sdui::account::auth::{
    FIELD_CURRENT_PASSWORD, FIELD_PASSWORD, FIELD_RECOVERY_ACKNOWLEDGED, FIELD_TOTP_CODE,
    FIELD_USERNAME, LoginForm, TotpChallengeForm, TotpDisableForm, TotpSetupForm,
};
use crate::sdui::{AsField, PreEscaped};
use serde_json::json;

#[test]
fn login_declares_credential_autofill_and_keeps_the_password_out_of_the_store() {
    let form = LoginForm::make().revealable();
    let html = form.render_to_string();

    assert!(html.contains("autocomplete=\"username webauthn\""));
    assert!(html.contains("autocomplete=\"current-password\""));
    assert!(html.contains("type=\"password\""));
    // 显隐键不提交表单，键盘能到达。
    let toggle = html
        .split('<')
        .find(|tag| tag.starts_with("button") && tag.contains("kxed-reveal-toggle"))
        .expect("password reveal toggle");
    assert!(
        toggle.contains("type=\"button\"") && !toggle.contains("tabindex"),
        "{toggle}"
    );
    assert!(html.contains("name=\"remember\""));
    assert!(html.contains("required"));
    assert!(form.password_field().as_field().sensitive);
    assert!(!form.username_field().as_field().sensitive);
}

#[test]
fn login_requires_both_credentials() {
    let form = LoginForm::make();

    let errors = form.validator().run(&json!({}));
    assert!(errors.contains_key(FIELD_USERNAME));
    assert!(errors.contains_key(FIELD_PASSWORD));

    let accepted = form
        .validator()
        .run(&json!({"username": "ada", "password": "lovelace"}));
    assert!(accepted.is_empty());
}

#[test]
fn login_can_drop_remember_me() {
    let html = LoginForm::make().without_remember().render_to_string();

    assert!(!html.contains("name=\"remember\""));
}

#[test]
fn totp_challenge_asks_for_a_six_digit_one_time_code() {
    let challenge = TotpChallengeForm::make();
    let html = challenge.render_to_string();

    assert!(html.contains("inputmode=\"numeric\""));
    assert!(html.contains("autocomplete=\"one-time-code\""));
    assert!(html.contains("pattern=\"[0-9]{6}\""));
    assert!(html.contains("minlength=\"6\""));
    assert!(html.contains("maxlength=\"6\""));

    assert!(!challenge.validator().run(&json!({})).is_empty());
    assert!(
        !challenge
            .validator()
            .run(&json!({"totp_code": "12a456"}))
            .is_empty()
    );
    assert!(
        !challenge
            .validator()
            .run(&json!({"totp_code": "12345"}))
            .is_empty()
    );
    assert!(
        challenge
            .validator()
            .run(&json!({"totp_code": "123456"}))
            .is_empty()
    );
}

fn setup() -> TotpSetupForm {
    TotpSetupForm::make(
        "JBSWY3DPEHPK3PXP",
        "otpauth://totp/kxed:ada?secret=JBSWY3DPEHPK3PXP",
    )
    .recovery_codes(["aaa-111", "bbb-222"])
    .qr(PreEscaped("<svg role=\"img\"></svg>".to_string()))
}

#[test]
fn totp_setup_shows_the_secret_the_uri_the_qr_slot_and_the_recovery_codes() {
    let html = setup().render_to_string();

    assert!(html.contains("kxed-totp-qr"));
    assert!(html.contains("<svg role=\"img\"></svg>"));
    assert!(html.contains("JBSWY3DPEHPK3PXP"));
    assert!(html.contains("otpauth://totp/kxed:ada?secret=JBSWY3DPEHPK3PXP"));
    assert!(html.contains("readonly"));
    assert_eq!(html.matches("kxed-recovery-code\"").count(), 2);
}

#[test]
fn the_totp_secret_never_travels_back_on_the_submit_surface() {
    let render = Render::empty();
    let ctx = render.ctx();
    let setup = setup();

    assert!(
        setup
            .secret_field()
            .as_field()
            .dehydrated(Some(&json!("JBSWY3DPEHPK3PXP")), &ctx)
            .is_none()
    );
    assert!(
        setup
            .uri_field()
            .as_field()
            .dehydrated(Some(&json!("otpauth://x")), &ctx)
            .is_none()
    );
    assert!(
        setup
            .code_field()
            .as_field()
            .dehydrated(Some(&json!("123456")), &ctx)
            .is_some()
    );
}

#[test]
fn recovery_codes_must_be_acknowledged_before_totp_is_enabled() {
    let setup = setup();

    let errors = setup.validator().run(&json!({"totp_code": "123456"}));
    assert!(errors.contains_key(FIELD_RECOVERY_ACKNOWLEDGED));

    let accepted = setup
        .validator()
        .run(&json!({"totp_code": "123456", "recovery_codes_saved": true}));
    assert!(accepted.is_empty());

    let without_codes = TotpSetupForm::make("JBSWY3DPEHPK3PXP", "otpauth://x");
    assert!(without_codes.acknowledge_field().is_none());
    assert!(
        without_codes
            .validator()
            .run(&json!({"totp_code": "123456"}))
            .is_empty()
    );
}

#[test]
fn disabling_totp_accepts_either_the_password_or_a_code() {
    let form = TotpDisableForm::make();

    let neither = form.validator().run(&json!({}));
    assert_eq!(neither.get(FIELD_CURRENT_PASSWORD).map(Vec::len), Some(1));
    assert!(!neither.contains_key(FIELD_TOTP_CODE));

    assert!(
        form.validator()
            .run(&json!({"current_password": "lovelace"}))
            .is_empty()
    );
    assert!(
        form.validator()
            .run(&json!({"totp_code": "123456"}))
            .is_empty()
    );
    assert!(
        !form
            .validator()
            .run(&json!({"totp_code": "12345"}))
            .is_empty()
    );
}

#[test]
fn the_two_of_them_message_is_customisable() {
    let form = TotpDisableForm::make().requirement_message("Need proof");
    let errors = form.validator().run(&json!({}));

    assert_eq!(
        errors.get(FIELD_CURRENT_PASSWORD).map(Vec::as_slice),
        Some(["Need proof".to_string()].as_slice())
    );
}
