use crate::sdui::schema::ClosureCtx;
use crate::sdui::{
    Dehydrator, RenderOperation, Schema, SecretInput, Viewer, SECRET_EXISTING_SENTINEL,
    SECRET_MASK_PLACEHOLDER,
};
use crate::Locale;
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[test]
fn secret_input_create_mode_renders_password_with_toggle_and_required() {
    let html = SecretInput::make("api_key")
        .label("API Key")
        .placeholder("Enter API key")
        .required()
        .revealable()
        .render()
        .into_string();

    assert!(html.contains("type=\"password\""), "{html}");
    assert!(html.contains("value=\"\""), "{html}");
    assert!(html.contains("placeholder=\"Enter API key\""), "{html}");
    assert!(html.contains("required"), "{html}");
    assert!(html.contains("autocomplete=\"new-password\""), "{html}");
    assert!(
        html.contains(":type=\"reveal ? &#39;text&#39; : &#39;password&#39;\""),
        "{html}"
    );
    assert!(html.contains("kxed-icon-eye"), "{html}");
    assert!(!html.contains("data-kxed-secret-existing"), "{html}");
    assert!(!html.contains("data-livecell-restore"), "{html}");
}

#[test]
fn secret_input_edit_mode_never_echoes_existing_value_and_localizes_placeholder() {
    let errors = BTreeMap::new();
    let state = json!({ "api_key": "enc:v1:super-secret-ciphertext" });
    let viewer = Viewer::anonymous();
    let zh = Locale::parse("zh-CN").unwrap();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false)
        .with_language(&zh, None);

    let field = SecretInput::make("api_key").required();
    let html = field.render_with_context(&ctx).into_string();

    assert!(!html.contains("enc:v1:super-secret-ciphertext"), "{html}");
    assert!(html.contains("value=\"\""), "{html}");
    assert!(
        html.contains("data-kxed-secret-existing=\"true\""),
        "{html}"
    );
    assert!(
        html.contains("placeholder=\"••••••••（已配置，留空保持不变）\""),
        "{html}"
    );
    assert!(!html.contains(" required"), "{html}");
}

#[test]
fn secret_input_explicit_has_existing_and_custom_placeholder() {
    let errors = BTreeMap::new();
    let state = json!({ "has_webhook_secret": true });
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);

    let field = SecretInput::make("webhook_secret")
        .has_existing_if(|ctx: &ClosureCtx<'_>| {
            ctx.get("has_webhook_secret") == Some(&Value::Bool(true))
        })
        .existing_placeholder("•••••••• (saved)");
    let html = field.render_with_context(&ctx).into_string();

    assert!(html.contains("value=\"\""), "{html}");
    assert!(
        html.contains("data-kxed-secret-existing=\"true\""),
        "{html}"
    );
    assert!(html.contains("placeholder=\"•••••••• (saved)\""), "{html}");
}

#[test]
fn secret_input_dehydrates_blank_and_sentinels_to_null_and_preserves_new_secret() {
    let schema = Schema::new().component(SecretInput::make("api_key"));
    let dehydrator = Dehydrator::from_schema(schema);

    assert_eq!(
        dehydrator.apply(&json!({ "api_key": "" })),
        json!({ "api_key": null })
    );
    assert_eq!(
        dehydrator.apply(&json!({ "api_key": "   " })),
        json!({ "api_key": null })
    );
    assert_eq!(
        dehydrator.apply(&json!({ "api_key": SECRET_EXISTING_SENTINEL })),
        json!({ "api_key": null })
    );
    assert_eq!(
        dehydrator.apply(&json!({ "api_key": SECRET_MASK_PLACEHOLDER })),
        json!({ "api_key": null })
    );
    assert_eq!(
        dehydrator.apply(&json!({ "api_key": true })),
        json!({ "api_key": null })
    );
    assert_eq!(
        dehydrator.apply(&json!({ "api_key": "sk-new-rotated-key" })),
        json!({ "api_key": "sk-new-rotated-key" })
    );
}
