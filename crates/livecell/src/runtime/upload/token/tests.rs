use super::UploadTokenKey;
use crate::Viewer;

fn key(byte: u8) -> UploadTokenKey {
    UploadTokenKey::from_secret(&[byte; 32]).unwrap()
}

#[test]
fn a_signed_token_opens_only_for_the_same_key_guard_and_tenant() {
    let alice = Viewer::authenticated("alice").with_tenant("7");
    let colleague = Viewer::authenticated("bob").with_tenant("7");
    let token = key(1).sign("uploads/page/file.pdf", &alice);
    assert_eq!(key(1).open(&token, &alice), Some("uploads/page/file.pdf"));
    assert_eq!(
        key(1).open(&token, &colleague),
        Some("uploads/page/file.pdf")
    );
    assert_eq!(key(2).open(&token, &alice), None);
    let other_tenant = Viewer::authenticated("alice").with_tenant("9");
    assert_eq!(key(1).open(&token, &other_tenant), None);
    assert_eq!(key(1).open(&token, &Viewer::anonymous()), None);

    let staff = Viewer::authenticated("42")
        .with_guard("staff")
        .with_tenant("7");
    let member = Viewer::authenticated("42")
        .with_guard("member")
        .with_tenant("7");
    let staff_token = key(1).sign("uploads/page/staff.pdf", &staff);
    assert_eq!(
        key(1).open(&staff_token, &staff),
        Some("uploads/page/staff.pdf")
    );
    assert_eq!(key(1).open(&staff_token, &member), None);
    assert_eq!(key(1).open(&staff_token, &alice), None);
}

#[test]
fn tenantless_tokens_isolate_subjects_and_guards() {
    let staff = Viewer::authenticated("42").with_guard("staff");
    let member = Viewer::authenticated("42").with_guard("member");
    let neighbor = Viewer::authenticated("43").with_guard("member");
    let guest = Viewer::anonymous().with_guard("member");
    let token = key(1).sign("uploads/page/private.pdf", &member);
    assert_eq!(
        key(1).open(&token, &member),
        Some("uploads/page/private.pdf")
    );
    assert_eq!(key(1).open(&token, &staff), None);
    assert_eq!(key(1).open(&token, &neighbor), None);
    assert_eq!(key(1).open(&token, &guest), None);
}

#[test]
fn file_tokens_bind_size_and_content_type_into_the_mac() {
    let viewer = Viewer::authenticated("alice")
        .with_guard("web")
        .with_tenant("7");
    let token = key(1).sign_file(
        "uploads/page/doc.pdf",
        52_428_800,
        "application/pdf",
        &viewer,
    );
    assert_eq!(
        UploadTokenKey::metadata(&token),
        Some((52_428_800, "application/pdf".to_owned()))
    );
    assert_eq!(key(1).open(&token, &viewer), Some("uploads/page/doc.pdf"));
    let other_guard = Viewer::authenticated("alice")
        .with_guard("staff")
        .with_tenant("7");
    assert_eq!(key(1).open(&token, &other_guard), None);

    let shrunk = token.replacen("/m.52428800.", "/m.100.", 1);
    assert_eq!(key(1).open(&shrunk, &viewer), None);
    let retyped = token.replacen("6170706c69636174696f6e2f706466", "696d6167652f706e67", 1);
    assert_eq!(key(1).open(&retyped, &viewer), None);
    let (_, mac) = token.rsplit_once('.').unwrap();
    let stripped = format!("uploads/page/doc.pdf/{mac}");
    assert_eq!(key(1).open(&stripped, &viewer), None);
}

#[test]
fn a_rotated_key_signs_with_the_new_secret_and_still_opens_old_tokens() {
    let viewer = Viewer::authenticated("alice").with_tenant("7");
    let old = key(1).sign("uploads/page/old.pdf", &viewer);
    let rotated = key(2).with_previous(&key(1));
    assert_eq!(rotated.open(&old, &viewer), Some("uploads/page/old.pdf"));
    let fresh = rotated.sign("uploads/page/new.pdf", &viewer);
    assert_eq!(key(2).open(&fresh, &viewer), Some("uploads/page/new.pdf"));
    assert_eq!(key(1).open(&fresh, &viewer), None);
    let other_tenant = Viewer::authenticated("alice").with_tenant("9");
    assert_eq!(rotated.open(&old, &other_tenant), None);
    assert_eq!(key(2).open(&old, &viewer), None);
}

#[test]
fn unsigned_tampered_and_malformed_tokens_are_rejected() {
    let viewer = Viewer::anonymous();
    let token = key(1).sign("uploads/page/file.pdf", &viewer);
    let moved = token.replacen("file.pdf", "other.pdf", 1);
    let mut flipped = token.clone();
    let last = flipped.pop().unwrap();
    flipped.push(if last == '0' { '1' } else { '0' });
    let mac_only = format!("/{}", &token[token.len() - 64..]);
    let upper = format!(
        "uploads/page/file.pdf/{}",
        token[token.len() - 64..].to_ascii_uppercase()
    );
    for forged in [
        "uploads/page/file.pdf",
        moved.as_str(),
        flipped.as_str(),
        "",
        "/",
        &token[..token.len() - 1],
        mac_only.as_str(),
        upper.as_str(),
    ] {
        assert_eq!(key(1).open(forged, &viewer), None, "{forged}");
    }
    assert!(UploadTokenKey::from_secret(&[0; 31]).is_none());
    assert_eq!(format!("{:?}", key(1)), "UploadTokenKey([REDACTED])");
}

#[test]
fn a_scoped_token_opens_only_for_its_scope_and_never_as_a_plain_token() {
    let viewer = Viewer::authenticated("alice").with_tenant("7");
    let scope = ["page-1", "field:attachment"];
    let grant = key(1).sign_scoped("uploads/page-1/file.pdf/42", &scope, &viewer);
    assert_eq!(
        key(1).open_scoped(&grant, &scope, &viewer),
        Some("uploads/page-1/file.pdf/42")
    );
    let rotated = key(2).with_previous(&key(1));
    assert!(rotated.open_scoped(&grant, &scope, &viewer).is_some());
    assert_eq!(key(1).open(&grant, &viewer), None);
    let plain = key(1).sign("uploads/page-1/file.pdf/42", &viewer);
    assert_eq!(key(1).open_scoped(&plain, &scope, &viewer), None);
    let other_tenant = Viewer::authenticated("alice").with_tenant("9");
    assert_eq!(key(1).open_scoped(&grant, &scope, &other_tenant), None);
    let other_guard = Viewer::authenticated("alice")
        .with_guard("staff")
        .with_tenant("7");
    assert_eq!(key(1).open_scoped(&grant, &scope, &other_guard), None);
    for other in [
        ["page-2", "field:attachment"].as_slice(),
        &["page-1", "field:avatar"],
        &["page-1field:", "attachment"],
        &["page-1"],
    ] {
        assert_eq!(
            key(1).open_scoped(&grant, other, &viewer),
            None,
            "{other:?}"
        );
    }
    let resized = grant.replacen("/42/", "/43/", 1);
    assert_eq!(key(1).open_scoped(&resized, &scope, &viewer), None);
}
