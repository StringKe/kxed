//! 文件上传字段的合同：已上传列表的结构与回写参数、防篡改判定、体积与类型准入、追加模式的暂存路径。断言全部基于渲染出的 HTML 与公开 API。

use super::{FilePanelLayout, FileUpload};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{RenderOperation, SchemaComponentExt, Viewer};
use serde_json::{Value, json};
use std::collections::BTreeMap;

mod entries;
mod image_and_validation;
mod tokens;

const REJECTED: &str = "File is no longer available; upload it again";

fn render(state: Value, upload: FileUpload) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let html = upload.render_schema_to_string(&ctx);
    crate::sdui::csp_subset::assert_csp_subset(&html);
    html
}

fn file(token: &str, name: &str, content_type: &str, size: u64) -> Value {
    json!({"token": token, "name": name, "content_type": content_type, "size": size})
}

/// 签名校验之外的合同用它：只过结构检查的 token 也接受。
fn upload(name: &str) -> FileUpload {
    FileUpload::make(name).unverified_tokens()
}

fn linked(name: &str) -> FileUpload {
    upload(name).multiple().file_url(|ctx: &ClosureCtx| {
        let token = ctx.get("token").and_then(Value::as_str).unwrap_or_default();
        format!("/files/{token}")
    })
}

/// wire 参数是 JSON 字符串写进属性，属性里的双引号被转义成实体。
fn attribute(value: &Value) -> String {
    serde_json::to_string(value)
        .expect("expected params serialize")
        .replace('"', "&quot;")
}

#[test]
fn uploaded_files_render_as_a_list_with_open_and_download_targets() {
    let html = render(
        json!({"docs": [file("uploads/a.pdf", "a.pdf", "application/pdf", 2048)]}),
        linked("docs").openable().downloadable(),
    );
    assert!(html.contains("class=\"kxed-file-list\""));
    assert!(html.contains("class=\"kxed-file-item\""));
    assert!(html.contains("href=\"/files/uploads/a.pdf\""));
    assert!(html.contains("download=\"a.pdf\""));
    assert!(html.contains("2.0 KB application/pdf"));
    assert!(html.contains("data-livecell-key=\"file:docs:uploads/a.pdf\""));
}

#[test]
fn tampered_paths_are_rejected_before_any_url_is_built() {
    let html = render(
        json!({"docs": [
            file("../../etc/passwd", "passwd", "text/plain", 10),
            file("/etc/shadow", "shadow", "text/plain", 10),
            file("C:\\secrets\\a.txt", "a.txt", "text/plain", 10),
            file("https://evil.test/a", "a", "text/plain", 10),
            file("uploads/%2e%2e/a", "a", "text/plain", 10),
            file("", "a", "text/plain", 10),
        ]}),
        linked("docs").openable().downloadable(),
    );
    assert!(!html.contains("href="));
    assert!(!html.contains("etc/passwd"));
    assert!(!html.contains("etc/shadow"));
    assert_eq!(html.matches("kxed-file-rejected").count(), 6);
    assert_eq!(html.matches(REJECTED).count(), 6);
}

/// URL 闭包把 token 原样透传是常见写法，因此脚本 scheme 既要在 token 判定里挡掉，也要在写进 href 与 src 前再过一次 scheme 白名单。
#[test]
fn script_schemes_never_reach_an_href_or_src() {
    let passthrough = |name: &str| {
        upload(name)
            .multiple()
            .openable()
            .downloadable()
            .file_url(|ctx: &ClosureCtx| {
                let token = ctx.get("token").and_then(Value::as_str).unwrap_or_default();
                token.to_string()
            })
    };
    let html = render(
        json!({"docs": [
            file("javascript:alert(1)", "a.txt", "text/plain", 10),
            file("data:text/html,<b>x</b>", "b.txt", "text/plain", 10),
            file("vbscript:msgbox", "c.txt", "text/plain", 10),
        ]}),
        passthrough("docs"),
    );
    assert_eq!(html.matches(REJECTED).count(), 3, "{html}");
    assert!(!html.contains("href="), "{html}");

    let html = render(
        json!({"gallery": [file("g/a.png", "a.png", "image/png", 10)]}),
        upload("gallery")
            .multiple()
            .openable()
            .file_url("javascript:alert(1)")
            .preview_url("data:text/html,x"),
    );
    assert!(!html.contains("javascript:"), "{html}");
    assert!(!html.contains("data:text/html"), "{html}");
    assert!(html.contains("class=\"kxed-file-name\""), "{html}");
}

#[test]
fn a_tampered_entry_never_reaches_the_wire_payload_of_its_neighbours() {
    let html = render(
        json!({"docs": [
            file("../../etc/passwd", "passwd", "text/plain", 10),
            file("uploads/b.txt", "b.txt", "text/plain", 20),
        ]}),
        linked("docs"),
    );
    let delete = json!(["docs", 1, {"token": "uploads/b.txt"}]);
    assert!(html.contains(&attribute(&delete)), "{html}");
    assert!(html.contains(&attribute(&json!(["docs", 0]))), "{html}");
    assert!(!html.contains("passwd&quot;"));
}

#[test]
fn size_limits_reject_out_of_range_descriptors() {
    let large = render(
        json!({"docs": [file("t/a.bin", "a.bin", "application/octet-stream", 5_242_880)]}),
        linked("docs").max_size(1024_u64),
    );
    let small = render(
        json!({"docs": [file("t/a.bin", "a.bin", "application/octet-stream", 10)]}),
        linked("docs").min_size(1_u64),
    );
    assert!(large.contains("File is too large"));
    assert!(small.contains("File is too small"));
}

#[test]
fn image_mode_restricts_types_and_renders_previews() {
    let html = render(
        json!({"gallery": [
            file("g/a.png", "a.png", "image/png", 4096),
            file("g/b.txt", "b.txt", "text/plain", 10),
        ]}),
        upload("gallery")
            .multiple()
            .image()
            .preview_url(|ctx: &ClosureCtx| {
                let token = ctx.get("token").and_then(Value::as_str).unwrap_or_default();
                format!("/thumb/{token}")
            }),
    );
    assert!(html.contains("accept=\"image/*\""));
    assert!(html.contains("data-upload-entry=\"wall\""), "{html}");
    assert!(html.contains("src=\"/thumb/g/a.png\""));
    // 非图片条目在墙上是一块写着原因的方块，不外泄 token；文件名只用来区分删除键。
    let html = crate::sdui::strip_kx_anchors(&html);
    assert!(html.contains("<span class=\"kxed-image-tile-reason\">Unsupported file type</span>"));
    assert!(html.contains("aria-label=\"Remove b.txt\""), "{html}");
    assert_eq!(html.matches("b.txt").count(), 1, "{html}");
}

#[test]
fn avatar_mode_is_a_single_compact_image() {
    let html = render(
        json!({"avatar": file("a/1.png", "1.png", "image/png", 2048)}),
        upload("avatar").avatar().preview_url("/thumb/1.png"),
    );
    assert!(!html.contains(" multiple"));
    // 头像是一块正方形、裁切铺满的图片墙方块。
    assert!(html.contains("kxed-file-avatar"));
    assert!(
        html.contains("style=\"--kxed-tile-ratio:1.0000\" data-fit=\"cover\""),
        "{html}"
    );
    assert!(html.contains("accept=\"image/*\""));
    assert!(html.contains("src=\"/thumb/1.png\""));
}

#[test]
fn panel_layout_only_changes_the_list_container() {
    let html = render(
        json!({"docs": [file("t/a.png", "a.png", "image/png", 1024)]}),
        linked("docs").panel_layout(FilePanelLayout::Grid),
    );
    assert!(html.contains("kxed-file-list-grid"));
    assert!(html.contains("class=\"kxed-file-item\""));
}

#[test]
fn delete_and_reorder_name_the_file_they_act_on() {
    let html = render(
        json!({"docs": [file("t/a", "a", "text/plain", 1), file("t/b", "b", "text/plain", 2)]}),
        linked("docs").reorderable(),
    );
    assert!(
        !html.contains("data-livecell-click=\"$field.select\""),
        "{html}"
    );
    for params in [
        json!(["docs", 0, {"token": "t/a"}]),
        json!(["docs", 1, {"token": "t/b"}]),
        json!(["docs", 0, 1, {"token": "t/a"}]),
        json!(["docs", 1, -1, {"token": "t/b"}]),
    ] {
        assert!(html.contains(&attribute(&params)), "{params} {html}");
    }
}

#[test]
fn a_single_file_field_clears_itself_instead_of_writing_an_array() {
    let html = render(
        json!({"avatar": file("a/1.png", "1.png", "image/png", 1024)}),
        upload("avatar"),
    );
    assert!(html.contains(&attribute(&json!(["avatar", null]))));
    assert!(
        html.contains("kxed-action-icon kxed-color-danger kxed-button-subtle"),
        "{html}"
    );
}

#[test]
fn append_mode_hands_the_merge_to_the_server_instead_of_reading_get() {
    let appended = render(
        json!({}),
        FileUpload::make("docs").multiple().keep_existing_files(),
    );
    let replaced = render(json!({}), FileUpload::make("docs").multiple());
    assert!(appended.contains("data-livecell-upload=\"field:docs\""));
    assert!(appended.contains("data-livecell-upload-mode=\"append\""));
    assert!(!appended.contains("$get("));
    assert!(replaced.contains("data-livecell-upload=\"field:docs\""));
    assert!(!replaced.contains("data-livecell-upload-mode"));
}

#[test]
fn direct_mode_marks_the_picker_and_keeps_the_same_field_target() {
    let direct = render(json!({}), FileUpload::make("docs").multiple().direct());
    let relayed = render(json!({}), FileUpload::make("docs").multiple());
    assert!(direct.contains("data-livecell-upload=\"field:docs\""));
    assert!(direct.contains("data-livecell-upload-direct"));
    assert!(!relayed.contains("data-livecell-upload-direct"));
}

#[test]
fn list_actions_can_be_turned_off() {
    let html = render(
        json!({"docs": [file("t/a.png", "a.png", "image/png", 1024)]}),
        linked("docs").without_delete_button().without_preview(),
    );
    assert!(!html.contains("kxed-action-icon"));
    assert!(!html.contains("kxed-file-preview"));
    assert!(html.contains("class=\"kxed-file-name\""));
}

#[test]
fn descriptors_with_a_non_numeric_size_are_rejected() {
    let html = render(
        json!({"docs": [{"token": "t/a", "name": "a", "content_type": "text/plain", "size": "10"}]}),
        linked("docs"),
    );
    assert!(html.contains(REJECTED));
}

#[test]
fn display_names_keep_only_their_last_path_segment() {
    let html = render(
        json!({"docs": [file("t/a.txt", "../../etc/passwd", "text/plain", 10)]}),
        linked("docs"),
    );
    assert!(html.contains("><!--kx:t-->passwd<!--/kx:t--></span>"));
    assert!(!html.contains("etc/passwd"));
}

#[test]
fn every_shape_that_could_leave_the_upload_root_is_rejected() {
    let html = render(
        json!({"docs": [
            file("uploads/../../etc/passwd", "note.txt", "text/plain", 10),
            file("up\\loads/note.txt", "note.txt", "text/plain", 10),
            file("~/.ssh/id_rsa", "note.txt", "text/plain", 10),
            file("uploads/%2Fetc/passwd", "note.txt", "text/plain", 10),
            file("uploads//note.txt", "note.txt", "text/plain", 10),
        ]}),
        linked("docs").openable().downloadable(),
    );
    assert_eq!(html.matches("kxed-file-rejected").count(), 5, "{html}");
    assert!(!html.contains("href="), "{html}");
    assert!(!html.contains("passwd"), "{html}");
    assert!(!html.contains("id_rsa"), "{html}");
    assert!(!html.contains("uploads"), "{html}");
}

#[test]
fn a_missing_name_or_a_malformed_type_fails_the_same_way_as_a_bad_path() {
    let html = render(
        json!({"docs": [
            {"token": "t/a.txt", "name": "", "content_type": "text/plain", "size": 10},
            file("t/b.txt", "b.txt", "text/plain; charset=utf-8", 10),
            file("t/c.txt", "c.txt", "text/plain/extra", 10),
            "t/d.txt",
        ]}),
        linked("docs").openable(),
    );
    assert_eq!(html.matches("kxed-file-rejected").count(), 4, "{html}");
    assert_eq!(html.matches(REJECTED).count(), 4, "{html}");
    assert!(!html.contains("href="), "{html}");
}

#[test]
fn a_single_file_field_never_looks_past_the_first_entry() {
    let html = render(
        json!({"avatar": [
            file("a/1.png", "1.png", "image/png", 1024),
            file("../../etc/passwd", "passwd", "text/plain", 10),
        ]}),
        upload("avatar").openable().file_url(|ctx: &ClosureCtx| {
            let token = ctx.get("token").and_then(Value::as_str).unwrap_or_default();
            format!("/files/{token}")
        }),
    );
    assert_eq!(
        html.matches("class=\"kxed-file-item\"").count(),
        1,
        "{html}"
    );
    assert!(!html.contains("kxed-file-rejected"), "{html}");
    assert!(html.contains("href=\"/files/a/1.png\""), "{html}");
}

#[test]
fn upload_ships_an_empty_live_region_for_start_and_completion() {
    let html = render(json!({}), upload("docs"));
    assert!(
        html.contains(
            "<span class=\"kxed-sr-only\" role=\"status\" x-text=\"announcement\"></span>"
        ),
        "{html}"
    );
    assert!(html.contains("data-started-label=\"Uploading\""), "{html}");
    assert!(
        html.contains("data-completed-label=\"Upload complete\""),
        "{html}"
    );
}

#[test]
fn upload_root_links_to_its_field_label_with_group_role() {
    let html = render(json!({}), upload("docs").label("Documents"));
    assert!(html.contains("id=\"docs-label\""), "{html}");
    assert!(html.contains("aria-labelledby=\"docs-label\""), "{html}");
    assert!(html.contains("role=\"group\""), "{html}");
}
