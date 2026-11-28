use kxed_livecell::sdui::{FileUpload, Validator};
use serde_json::{json, Value};

fn file(token: &str, content_type: &str, size: u64) -> Value {
    json!({"token": token, "name": "upload.bin", "content_type": content_type, "size": size})
}

#[test]
fn descriptors_rejected_by_the_upload_policy_fail_validation() {
    let avatar = FileUpload::make("avatar")
        .unverified_tokens()
        .label("Avatar")
        .image()
        .max_size(512);
    let validator = Validator::new().field(&avatar);

    let pdf = json!({"avatar": file("uploads/a.pdf", "application/pdf", 5 * 1024 * 1024)});
    assert_eq!(
        validator.run(&pdf)["avatar"],
        ["The Avatar file type is not supported"]
    );
    let large = json!({"avatar": file("uploads/a.png", "image/png", 600 * 1024)});
    assert_eq!(
        validator.run(&large)["avatar"],
        ["The Avatar file is larger than allowed"]
    );
    let tampered = json!({"avatar": file("../../etc/passwd", "image/png", 1)});
    assert_eq!(
        validator.run(&tampered)["avatar"],
        ["The Avatar file is no longer available; upload it again"]
    );
    let smuggled = json!({"avatar": [file("uploads/a.png", "image/png", 1), file("uploads/b.pdf", "application/pdf", 1)]});
    assert!(validator.run(&smuggled).contains_key("avatar"));

    assert!(validator.is_valid(&json!({"avatar": file("uploads/a.png", "image/png", 1024)})));
    assert!(validator.is_valid(&json!({})));
}

#[test]
fn multiple_uploads_reject_any_single_bad_descriptor() {
    let docs = FileUpload::make("docs")
        .unverified_tokens()
        .validation_attribute("attachment")
        .multiple()
        .min_size(1)
        .token_prefix("uploads/");
    let validator = Validator::new().field(&docs);

    let ok = json!({"docs": [file("uploads/a.pdf", "application/pdf", 2048), file("uploads/b.pdf", "application/pdf", 4096)]});
    assert!(validator.is_valid(&ok));
    let small = json!({"docs": [file("uploads/a.pdf", "application/pdf", 2048), file("uploads/b.pdf", "application/pdf", 10)]});
    assert_eq!(
        validator.run(&small)["docs"],
        ["The attachment file is smaller than allowed"]
    );
    let foreign = json!({"docs": [file("other/a.pdf", "application/pdf", 2048)]});
    assert_eq!(
        validator.run(&foreign)["docs"],
        ["The attachment file is no longer available; upload it again"]
    );
}
