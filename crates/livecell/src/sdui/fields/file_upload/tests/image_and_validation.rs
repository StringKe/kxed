//! `FileUpload` 与 `ImageUpload` 原生组件的渲染、校验、预览与 XSS 防护合同。

use super::{render, upload};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{
    DEFAULT_IMAGE_MIME_TYPES, FileUpload, ImageUpload, RenderOperation, SchemaComponentExt,
    Validator, Viewer,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn render_image(state: Value, field: ImageUpload) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let html = field.render_schema_to_string(&ctx);
    crate::sdui::csp_subset::assert_csp_subset(&html);
    html
}

fn descriptor(token: &str, name: &str, content_type: &str, size: u64) -> Value {
    json!({"token": token, "name": name, "content_type": content_type, "size": size})
}

#[test]
fn file_upload_new_accept_max_size_bytes_and_max_files_enforce_both_sides() {
    let field = FileUpload::new("attachments")
        .unverified_tokens()
        .label("Attachments")
        .multiple()
        .keep_existing_files()
        .accept(&["application/pdf", ".csv"])
        .max_size_bytes(2048)
        .max_files(2);

    let existing = json!({
        "attachments": [descriptor("uploads/a.pdf", "a.pdf", "application/pdf", 1024)]
    });
    let html = render(existing, field);
    assert!(html.contains("accept=\"application/pdf,.csv\""), "{html}");
    assert!(
        html.contains("data-livecell-upload-max-bytes=\"2048\""),
        "{html}"
    );
    assert!(
        html.contains("data-livecell-upload-max-files=\"2\""),
        "{html}"
    );
    assert!(
        html.contains("data-livecell-upload-existing=\"1\""),
        "{html}"
    );

    let validated = FileUpload::new("attachments")
        .unverified_tokens()
        .label("Attachments")
        .multiple()
        .accept(&["application/pdf", ".csv"])
        .max_size_bytes(2048)
        .max_files(2);
    let validator = Validator::new().field(&validated);

    // 合法：MIME 命中 + 扩展名命中，且不超过 2 个和 2048B
    assert!(validator.is_valid(&json!({
        "attachments": [
            descriptor("uploads/a.pdf", "report.pdf", "application/pdf", 2048),
            descriptor("uploads/b.csv", "data.CSV", "text/plain", 512),
        ]
    })));
    assert_eq!(
        validator.run(&json!({
            "attachments": [descriptor("uploads/a.pdf", "report.pdf", "application/pdf", 2049)]
        }))["attachments"],
        ["The Attachments file is larger than allowed"]
    );
    assert_eq!(
        validator.run(&json!({
            "attachments": [descriptor("uploads/a.exe", "evil.exe", "application/octet-stream", 100)]
        }))["attachments"],
        ["The Attachments file type is not supported"]
    );
    assert_eq!(
        validator.run(&json!({
            "attachments": [
                descriptor("uploads/1.pdf", "1.pdf", "application/pdf", 100),
                descriptor("uploads/2.pdf", "2.pdf", "application/pdf", 100),
                descriptor("uploads/3.pdf", "3.pdf", "application/pdf", 100),
            ]
        }))["attachments"],
        ["The Attachments field exceeds the maximum number of files"]
    );
}

#[test]
fn upload_url_and_presign_url_render_safely_and_block_xss_schemes() {
    let multipart = render(json!({}), upload("doc").upload_url("/api/v1/uploads"));
    assert!(
        multipart.contains("data-livecell-upload-url=\"/api/v1/uploads\""),
        "{multipart}"
    );
    assert!(!multipart.contains("data-livecell-upload-direct"));

    let presigned = render(
        json!({}),
        upload("asset").presign_url("/api/v1/uploads/presign"),
    );
    assert!(
        presigned.contains("data-livecell-upload-direct"),
        "{presigned}"
    );
    assert!(
        presigned.contains("data-livecell-upload-presign-url=\"/api/v1/uploads/presign\""),
        "{presigned}"
    );

    let xss = render(
        json!({}),
        upload("evil")
            .upload_url("javascript:alert(1)")
            .presign_url("data:text/html,<script>alert(1)</script>"),
    );
    assert!(!xss.contains("javascript:"), "{xss}");
    assert!(!xss.contains("data:text/html"), "{xss}");
    assert!(!xss.contains("data-livecell-upload-url="), "{xss}");
    assert!(!xss.contains("data-livecell-upload-presign-url="), "{xss}");
}

#[test]
fn image_tile_is_single_and_offers_only_delete_on_a_deletable_tile() {
    let state =
        json!({"cover": descriptor("uploads/cover.webp", "cover.webp", "image/webp", 4096)});
    let tile = || ImageUpload::new("cover").unverified_tokens().tile();

    let html = render_image(state.clone(), tile());
    assert!(html.contains("data-upload-tile"), "{html}");
    assert!(html.contains("data-single"), "{html}");
    assert!(!html.contains("x-on:click=\"pick()\""), "{html}");

    let html = render_image(state, tile().without_delete_button());
    assert!(html.contains("x-on:click=\"pick()\""), "{html}");
}

#[test]
fn image_upload_defaults_mime_whitelist_local_preview_hints_and_url_echo() {
    let state = json!({
        "cover": {
            "token": "uploads/cover.webp",
            "name": "cover.webp",
            "content_type": "image/webp",
            "size": 4096,
            "url": "/media/cover.webp"
        }
    });
    let html = render_image(
        state,
        ImageUpload::new("cover")
            .unverified_tokens()
            .aspect_ratio("16:9")
            .recommended_size(1200, 675)
            .max_size_bytes(5 * 1024 * 1024),
    );
    assert!(
        html.contains(&format!(
            "accept=\"{}\"",
            DEFAULT_IMAGE_MIME_TYPES.join(",")
        )),
        "{html}"
    );
    let plain = crate::sdui::strip_kx_anchors(&html);
    // 图片字段是图片墙，开着本地预览；方块按声明的比例定宽并裁切铺满。
    assert!(
        plain.contains("x-data=\"kxedUploadStatus({&quot;field&quot;:&quot;field:cover&quot;,&quot;preview&quot;:true})\""),
        "{plain}"
    );
    assert!(
        plain.contains(
            "<div class=\"kxed-image-wall\" style=\"--kxed-tile-ratio:1.7778\" data-fit=\"cover\">"
        ),
        "{plain}"
    );
    // 已有的图直接占方块，点开看原图；方块里不出文件名、大小和类型。
    assert!(
        plain.contains(concat!(
            "<a class=\"kxed-image-tile-view\" href=\"/media/cover.webp\" target=\"_blank\" rel=\"noopener noreferrer\">",
            "<img src=\"/media/cover.webp\" alt=\"cover.webp\" loading=\"lazy\"></a>",
        )),
        "{plain}"
    );
    assert!(!plain.contains("4.0 KB"), "{plain}");
    assert!(!plain.contains(">cover.webp<"), "{plain}");
    // 提示在墙的末尾，每一项都来自字段声明的准入条件。
    assert!(
        plain.contains(concat!(
            "<span class=\"kxed-upload-hint\">",
            "<span data-hint-kind=\"accept\">Accepts JPEG, PNG, WEBP, GIF</span>",
            "<span data-hint-kind=\"max-size\">Up to 5.0 MB each</span>",
            "<span data-hint-kind=\"dimensions\">Recommended 1200 × 675 px</span>",
            "<span data-hint-kind=\"aspect-ratio\">Ratio 16:9</span>",
            "</span></div>",
        )),
        "{plain}"
    );
    assert!(
        html.contains("kxed-action-icon kxed-color-danger kxed-button-subtle"),
        "{html}"
    );
}

#[test]
fn image_upload_validator_blocks_non_whitelisted_mime_and_xss_descriptor_urls() {
    let field = ImageUpload::new("photo")
        .unverified_tokens()
        .label("Photo")
        .max_size_bytes(1024 * 1024);
    let validator = Validator::new().field(&field);

    // 默认白名单接受 JPEG/PNG/WebP/GIF
    assert!(validator.is_valid(&json!({
        "photo": {
            "token": "uploads/ok.png",
            "name": "ok.png",
            "content_type": "image/png",
            "size": 2048,
            "url": "https://cdn.example.com/ok.png"
        }
    })));
    // 默认白名单拒绝 SVG（防 SVG 内联脚本 XSS）与 PDF
    assert_eq!(
        validator.run(&json!({
            "photo": descriptor("uploads/x.svg", "x.svg", "image/svg+xml", 256)
        }))["photo"],
        ["The Photo file type is not supported"]
    );
    assert_eq!(
        validator.run(&json!({
            "photo": descriptor("uploads/x.pdf", "x.pdf", "application/pdf", 256)
        }))["photo"],
        ["The Photo file type is not supported"]
    );
    // 拦截描述符里注入的 javascript: / data: XSS URL
    for bad_url in [
        "javascript:alert(1)",
        "JAVASCRIPT:alert(1)",
        "data:text/html,<script>alert(1)</script>",
        "vbscript:msgbox(1)",
    ] {
        let state = json!({
            "photo": {
                "token": "uploads/ok.png",
                "name": "ok.png",
                "content_type": "image/png",
                "size": 512,
                "url": bad_url
            }
        });
        assert_eq!(
            validator.run(&state)["photo"],
            ["The Photo file is no longer available; upload it again"],
            "expected {bad_url} to be rejected"
        );
        let html = render_image(state, ImageUpload::new("photo").unverified_tokens());
        assert!(!html.contains("javascript:"), "{html}");
        assert!(!html.contains("vbscript:"), "{html}");
        assert!(!html.contains("data:text/html"), "{html}");
        assert!(html.contains("kxed-file-rejected"), "{html}");
    }
}
