use super::*;
use nsh_core::AutoFill;
use serde_json::json;

#[test]
fn initial_length_limit_accounts_for_utf16_and_private_values() {
    let mut items = Vec::new();
    for (id, secure) in [(2, false), (3, true)] {
        items.extend([
            create(id, ViewKind::Input),
            insert(ROOT_ID, id),
            MountItem::Input {
                id,
                config: Box::new(InputConfig {
                    secure,
                    max_length: Some(4),
                    ..Default::default()
                }),
            },
            MountItem::InputValue {
                id,
                text: "甲🌊".into(),
                count: 0,
            },
        ]);
    }
    let html = mount(items).render(&Value::Null).unwrap();
    let (plain, password) = html.split_once(r#"type="password""#).unwrap();
    assert!(plain.contains(r#"maxlength="5""#));
    assert!(password.contains(r#"maxlength="4""#));
    assert!(!password.contains("甲🌊"));
}

fn input_content(id: NodeId, x: f32, y: f32, w: f32, h: f32) -> MountItem {
    MountItem::InputContent {
        id,
        content: Bounds::new(
            Point::new(Points(x), Points(y)),
            Size::new(Points(w), Points(h)),
        ),
    }
}

#[test]
fn places_single_line_content_relative_to_its_own_frame() {
    let page = mount(vec![
        create(2, ViewKind::Input),
        insert(ROOT_ID, 2),
        frame(2, 24.0, 390.0, 342.0, 48.0),
        input_content(2, 12.0, 0.0, 318.0, 48.0),
    ]);
    let html = page.render(&Value::Null).unwrap();
    let (wrapper, field) = html.split_once("<input ").unwrap();
    assert!(wrapper.contains("min-height:48px;"));
    assert!(field.contains("height:48px;padding:0px 12px 0px 12px;"));
    assert!(!field.contains("width:342px;"));
}

#[test]
fn excludes_the_wrapper_border_from_textarea_height_and_padding() {
    let mut style = ViewStyle::default();
    style.borders.widths.top = Points(4.0);
    style.borders.widths.right = Points(6.0);
    style.borders.widths.bottom = Points(2.0);
    style.borders.widths.left = Points(8.0);
    let page = mount(vec![
        create(2, ViewKind::Input),
        insert(ROOT_ID, 2),
        MountItem::Input {
            id: 2,
            config: Box::new(InputConfig {
                multiline: true,
                ..InputConfig::default()
            }),
        },
        MountItem::ViewStyle {
            id: 2,
            style: Box::new(style),
        },
        input_content(2, 14.0, 13.0, 150.0, 62.0),
        frame(2, 8.0, 12.0, 180.0, 90.0),
    ]);
    let html = page.render(&Value::Null).unwrap();
    let (wrapper, field) = html.split_once("<textarea ").unwrap();
    assert!(wrapper.contains("border-width:4px 6px 2px 8px;"));
    assert!(field.contains("height:84px;padding:9px 10px 13px 6px;"));
}

#[test]
fn waits_for_the_input_frame_and_replays_later_content_changes() {
    let mut page = mount(vec![create(2, ViewKind::Input), insert(ROOT_ID, 2)]);
    assert!(!page.render(&Value::Null).unwrap().contains("padding:"));
    page.apply(MountBatch {
        items: vec![frame(2, 0.0, 0.0, 100.0, 32.0)],
    });
    assert!(
        page.render(&Value::Null)
            .unwrap()
            .contains("height:32px;padding:0;")
    );
    page.apply(MountBatch {
        items: vec![input_content(2, 8.0, 4.0, 92.5, 28.5)],
    });
    assert!(
        page.render(&Value::Null)
            .unwrap()
            .contains("height:32px;padding:4px 0px 0px 8px;")
    );
}

#[test]
fn resolves_bundled_images_and_omits_non_web_sources() {
    let mut items = Vec::new();
    for (id, uri) in [
        (2, "asset:///photos/1.webp"),
        (3, "asset:/icon.png"),
        (4, "file:/secret"),
        (5, "data:image/gif;base64,QUJD"),
    ] {
        items.extend([
            create(id, ViewKind::Image),
            insert(ROOT_ID, id),
            MountItem::AccessibilityLabel {
                id,
                label: Some("图&表".into()),
            },
            MountItem::Image {
                id,
                source: Some(
                    ImageSource {
                        uri: uri.into(),
                        ..ImageSource::default()
                    }
                    .inline(),
                ),
                resize_mode: ResizeMode::Contain,
                options: Default::default(),
            },
        ]);
    }
    let page = mount(items);
    let html = page
        .render(&json!({"photos/1.webp": "/static/img.webp?q=1&a=2"}))
        .unwrap();
    assert!(html.contains("src=\"/static/img.webp?q=1&amp;a=2\""));
    assert!(html.contains("src=\"/icon.png\""));
    assert!(html.contains("src=\"data:image/gif;base64,QUJD\""));
    assert_eq!(html.matches("alt=\"图&amp;表\"").count(), 4);
    assert_eq!(html.matches("src=").count(), 3);
}

#[test]
fn includes_plain_input_and_textarea_but_excludes_sensitive_values() {
    let mut items = Vec::new();
    for (id, value, config) in [
        (2, "\"<>", InputConfig::default()),
        (
            3,
            "\n</textarea>",
            InputConfig {
                multiline: true,
                ..InputConfig::default()
            },
        ),
        (
            4,
            "私密密码",
            InputConfig {
                secure: true,
                ..InputConfig::default()
            },
        ),
        (
            5,
            "短信验证码",
            InputConfig {
                auto_fill: AutoFill::OneTimeCode,
                ..InputConfig::default()
            },
        ),
    ] {
        items.extend([
            create(id, ViewKind::Input),
            insert(ROOT_ID, id),
            MountItem::InputValue {
                id,
                text: value.into(),
                count: 0,
            },
            MountItem::Input {
                id,
                config: Box::new(config),
            },
        ]);
    }
    let html = mount(items).render(&Value::Null).unwrap();
    assert!(html.contains("value=\"&quot;&lt;&gt;\""));
    assert!(html.contains("<textarea class=\"nsh-field\""));
    assert!(html.contains(">\n\n&lt;/textarea&gt;</textarea>"));
    assert!(html.contains("type=\"password\""));
    assert!(!html.contains("私密密码") && !html.contains("短信验证码"));
}

#[test]
fn reserves_the_size_of_an_empty_canvas_placeholder() {
    let page = mount(vec![
        create(2, ViewKind::View),
        insert(ROOT_ID, 2),
        keyed(2, "chart"),
        frame(2, 0.0, 0.0, 350.0, 200.0),
    ]);
    let html = page.render(&Value::Null).unwrap();
    assert!(html.contains("data-testid=\"chart\""));
    assert!(html.contains("min-height:200px;"));
    assert!(html.contains("width:min(100%,350px);"));
}
