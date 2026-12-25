//! token 的签名校验：字段值是浏览器可写的，没有接 `verify_token` 也没有声明 `unverified_tokens` 时任何条目都被拒绝。

use super::{file, linked, render, upload};
use crate::sdui::schema::Validator;
use crate::sdui::{FileUpload, RenderOperation, Viewer};
use serde_json::json;

#[test]
fn a_field_without_a_token_check_rejects_every_entry() {
    let state = json!({"docs": [file("uploads/a.png", "a.png", "image/png", 1024)]});
    let unwired = render(state.clone(), FileUpload::make("docs").multiple());
    let opted_out = render(state.clone(), upload("docs").multiple());
    assert!(unwired.contains("kxed-file-rejected"), "{unwired}");
    assert!(!opted_out.contains("kxed-file-rejected"), "{opted_out}");
    let field = FileUpload::make("docs").multiple();
    let validator = Validator::new().field(&field);
    let tenant = Viewer::authenticated("a").with_tenant("7");
    assert!(
        !validator
            .run_as(&state, &tenant, RenderOperation::Event)
            .is_empty()
    );
}

#[test]
fn token_prefix_and_verify_token_only_narrow_the_policy() {
    let state = json!({"docs": [file("tenants/7/a.png", "a.png", "image/png", 1024)]});
    let matching = render(state.clone(), linked("docs").token_prefix("tenants/7/"));
    let foreign = render(state.clone(), linked("docs").token_prefix("tenants/9/"));
    let signed = render(
        state.clone(),
        linked("docs").verify_token(|token, _| token.ends_with(".png")),
    );
    let unsigned = render(state, linked("docs").verify_token(|_, _| false));
    assert!(!matching.contains("kxed-file-rejected"));
    assert!(foreign.contains("kxed-file-rejected"));
    assert!(!signed.contains("kxed-file-rejected"));
    assert!(unsigned.contains("kxed-file-rejected"));
}

/// `verify_token` 优先于 `unverified_tokens`：两个都写时仍按签名判定。
#[test]
fn verify_token_sees_the_viewer_the_validator_runs_as() {
    let field = linked("docs").verify_token(|_, viewer| viewer.tenant() == Some("7"));
    let validator = Validator::new().field(&field);
    let state = json!({"docs": [file("tenants/7/a.png", "a.png", "image/png", 1)]});
    let tenant = Viewer::authenticated("a").with_tenant("7");
    assert!(
        validator
            .run_as(&state, &tenant, RenderOperation::Event)
            .is_empty()
    );
    assert!(!validator.run(&state).is_empty());
}

#[test]
fn sealed_upload_tokens_reject_client_tampered_size_or_mime() {
    let key = crate::UploadTokenKey::from_secret(&[7; 32]).unwrap();
    let viewer = Viewer::authenticated("alice")
        .with_guard("member")
        .with_tenant("7");
    let pdf_token = key.sign_file("uploads/p/huge.pdf", 5_242_880, "application/pdf", &viewer);
    let png_token = key.sign_file("uploads/p/avatar.png", 512, "image/png", &viewer);
    let verify_key = key.clone();
    let field = FileUpload::make("avatar")
        .image()
        .max_size(1_u64)
        .verify_token(move |token, who| {
            crate::UploadTokenKey::metadata(token).is_some()
                && verify_key.open(token, who).is_some()
        });
    let validator = Validator::new().field(&field);

    let genuine = json!({"avatar": file(&png_token, "avatar.png", "image/png", 512)});
    assert!(
        validator
            .run_as(&genuine, &viewer, RenderOperation::Event)
            .is_empty()
    );

    let forged_meta = json!({"avatar": file(&pdf_token, "avatar.png", "image/png", 100)});
    assert!(
        !validator
            .run_as(&forged_meta, &viewer, RenderOperation::Event)
            .is_empty()
    );

    let forged_seal = pdf_token.replacen("/m.5242880.", "/m.100.", 1).replacen(
        "6170706c69636174696f6e2f706466",
        "696d6167652f706e67",
        1,
    );
    let forged_both = json!({"avatar": file(&forged_seal, "avatar.png", "image/png", 100)});
    assert!(
        !validator
            .run_as(&forged_both, &viewer, RenderOperation::Event)
            .is_empty()
    );

    let staff = Viewer::authenticated("alice")
        .with_guard("staff")
        .with_tenant("7");
    assert!(
        !validator
            .run_as(&genuine, &staff, RenderOperation::Event)
            .is_empty()
    );
}
