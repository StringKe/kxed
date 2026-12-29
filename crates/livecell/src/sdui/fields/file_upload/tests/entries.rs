//! 三种上传入口的合同：普通文件字段默认是按钮加文件行，`dropzone()` 换成整块拖放区，图片字段是图片墙。

use super::{file, render, upload};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{ImageUpload, RenderOperation, SchemaComponentExt, Viewer};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn plain(html: String) -> String {
    crate::sdui::strip_kx_anchors(&html)
}

fn wall(state: Value, field: ImageUpload) -> String {
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false);
    let html = field.unverified_tokens().render_schema_to_string(&ctx);
    crate::sdui::csp_subset::assert_csp_subset(&html);
    plain(html)
}

fn image(token: &str, url: Option<&str>) -> Value {
    let mut value = file(token, "photo.png", "image/png", 4096);
    if let Some(url) = url {
        value["url"] = url.into();
    }
    value
}

fn count(html: &str, needle: &str) -> usize {
    html.matches(needle).count()
}

#[test]
fn plain_file_field_is_a_button_with_file_rows() {
    let html = plain(render(
        json!({"report": file("r/1.pdf", "report.pdf", "application/pdf", 2048)}),
        upload("report")
            .accept(&[".pdf", "application/vnd.ms-excel"][..])
            .max_size(1024_u64),
    ));
    assert!(html.contains("data-upload-entry=\"button\""), "{html}");
    // file input 整个藏起来，由按钮打开选择框；上传中按钮禁用。
    let input = &html[html.find("<input").expect("input")..];
    let input = &input[..input.find('>').expect("input end")];
    assert!(
        input.contains(" hidden") && input.contains("type=\"file\""),
        "{input}"
    );
    let button = &html[html.find("<button").expect("button")..];
    let button = &button[..button.find("</button>").expect("button end")];
    assert!(
        button.contains("x-on:click=\"pick()\"")
            && button.contains("x-bind:disabled=\"uploading\"")
            && button.contains("Choose file"),
        "{button}"
    );
    // 扩展名写成大写短名，带厂商前缀的子类型没有短名字，略去。
    assert!(
        html.contains(concat!(
            "<span class=\"kxed-upload-hint\">",
            "<span data-hint-kind=\"accept\">Accepts PDF</span>",
            "<span data-hint-kind=\"max-size\">Up to 1.0 MB each</span></span>",
        )),
        "{html}"
    );
    // 已上传的文件是一行：图标、文件名、大小与类型。
    assert!(
        html.contains("<span class=\"kxed-file-icon\" aria-hidden=\"true\"><svg"),
        "{html}"
    );
    assert!(html.contains("2.0 KB application/pdf"), "{html}");
    // 本次选中的文件行与失败说明只由前端状态驱动：进度、原因、重试、移除。
    assert!(
        html.contains("<template x-for=\"item in items\" x-bind:key=\"item.id\">"),
        "{html}"
    );
    let error = &html[html.find("class=\"kxed-upload-error\"").expect("error")..];
    assert!(
        error.contains("x-on:click=\"retry()\"")
            && error.contains("x-show=\"retryable\"")
            && error.contains("x-on:click=\"dismiss()\""),
        "{error}"
    );
    assert!(!html.contains("kxed-file-dropzone"), "{html}");
}

#[test]
fn dropzone_entry_wraps_the_input_and_states_the_limits() {
    let html = plain(render(
        json!({}),
        upload("packages").dropzone().multiple().max_files(3_usize),
    ));
    assert!(html.contains("data-upload-entry=\"dropzone\""), "{html}");
    // 拖放区的 input 留着接键盘焦点，不带 hidden。
    let zone = &html[html
        .find("<label class=\"kxed-file-dropzone\"><input")
        .expect("zone")..];
    let input = &zone[..zone.find('>').expect("label end") + 1];
    let input_end = zone[input.len()..].find('>').expect("input end");
    assert!(
        !zone[input.len()..input.len() + input_end].contains(" hidden"),
        "{zone}"
    );
    assert!(
        zone.contains(concat!(
            "<span class=\"kxed-file-dropzone-title\">Click or drag files here to upload</span>",
            "<span class=\"kxed-upload-hint\"><span data-hint-kind=\"max-files\">Up to 3 files</span></span></label>",
        )),
        "{zone}"
    );
    assert!(!html.contains("pick()"), "{html}");

    // 只读字段没有按钮可点，也不留本次选中的文件行和失败说明。
    let locked = plain(render(json!({}), upload("report").disabled()));
    assert!(locked.contains(" disabled"), "{locked}");
    assert!(!locked.contains("x-bind:disabled"), "{locked}");
    assert!(!locked.contains("kxed-upload-pending"), "{locked}");
    assert!(!locked.contains("kxed-upload-error"), "{locked}");
}

#[test]
fn replacing_a_single_image_drops_the_previous_url() {
    let loaded = json!({"cover": image("c/1.png", Some("/media/1.png"))});
    let mut replaced = image("c/2.png", None);
    replaced["url"] = Value::Null;
    let state = crate::store::merge_schema(loaded, &json!({"cover": replaced}));
    let html = wall(state.clone(), ImageUpload::new("cover"));
    assert!(html.contains("data-upload-token=\"c/2.png\""), "{html}");
    assert!(!html.contains("/media/1.png"), "{html}");
    // 声明了 preview_url 时，新图地址按新 token 算。
    let html = wall(
        state,
        ImageUpload::new("cover").preview_url(|ctx: &ClosureCtx<'_>| {
            let token = ctx.get("token").and_then(Value::as_str);
            format!("/cdn/{}", token.unwrap_or_default())
        }),
    );
    assert!(html.contains("src=\"/cdn/c/2.png\""), "{html}");
}

#[test]
fn single_image_wall_swaps_the_add_tile_for_the_image() {
    let empty = wall(json!({}), ImageUpload::new("cover").aspect_ratio("3:4"));
    assert!(empty.contains("data-upload-entry=\"wall\""), "{empty}");
    assert!(
        empty.contains("style=\"--kxed-tile-ratio:0.7500\" data-fit=\"cover\""),
        "{empty}"
    );
    assert!(!empty.contains(" data-filled"), "{empty}");
    assert_eq!(count(&empty, "kxed-image-add"), 1, "{empty}");
    assert!(
        empty.contains(
            "aria-label=\"Upload image\" x-on:click=\"pick()\" x-bind:disabled=\"uploading\""
        ),
        "{empty}"
    );
    assert!(!empty.contains("data-upload-token"), "{empty}");

    let filled = wall(
        json!({"cover": image("c/1.png", Some("/media/1.png"))}),
        ImageUpload::new("cover"),
    );
    // 没声明比例：正方形方块，图片完整显示不裁切。
    assert!(
        filled.contains("style=\"--kxed-tile-ratio:1.0000\" data-fit=\"contain\""),
        "{filled}"
    );
    assert!(
        filled.contains(" data-single") && filled.contains(" data-filled"),
        "{filled}"
    );
    assert_eq!(count(&filled, "kxed-image-add"), 0, "{filled}");
    let tile = &filled[filled.find("<li class=\"kxed-image-tile\"").expect("tile")..];
    let tile = &tile[..tile.find("</li>").expect("tile end")];
    assert!(tile.contains("data-upload-token=\"c/1.png\""), "{tile}");
    // 换图在原方块上进行：进度盖在原图上，刚传上来的那份按 token 接着显示。
    assert!(
        tile.contains("class=\"kxed-image-tile-progress\" x-show=\"uploading\""),
        "{tile}"
    );
    assert!(
        tile.contains("class=\"kxed-image-tile-fresh\" alt=\"\" x-show=\"freshUrl($el)\" x-cloak=\"\" x-bind:src=\"freshUrl($el)\""),
        "{tile}"
    );
    assert!(
        tile.contains("aria-label=\"Replace\"") && tile.contains("x-on:click=\"pick()\""),
        "{tile}"
    );
    assert!(tile.contains("aria-label=\"Remove photo.png\""), "{tile}");
    assert!(tile.contains("x-bind:aria-label=\"fileNames()\""), "{tile}");

    // 取不到访问地址的图是一枚占位图标，文件名留给读屏。
    let bare = wall(
        json!({"cover": image("c/2.png", None)}),
        ImageUpload::new("cover"),
    );
    assert!(
        bare.contains(
            "<span class=\"kxed-image-tile-view\" role=\"img\" aria-label=\"photo.png\"><svg"
        ),
        "{bare}"
    );
}

#[test]
fn file_buttons_follow_the_language_word_order_and_keep_custom_labels() {
    let hi = crate::sdui::i18n::Locale::parse("hi").unwrap();
    let page = crate::sdui::RenderCtx::new("p", 0).with_locale(&hi, None);
    let state = json!({"gallery": [image("g/1.png", None), image("g/2.png", None)]});
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(&errors, &state, &viewer, RenderOperation::Direct, false)
        .with_page_language(page);
    let html = ImageUpload::new("gallery")
        .multiple()
        .keep_existing_files()
        .reorderable()
        .delete_label("Discard")
        .unverified_tokens()
        .render_schema_to_string(&ctx);
    assert!(
        html.contains("aria-label=\"photo.png ऊपर ले जाएं\""),
        "{html}"
    );
    assert!(html.contains("aria-label=\"Discard photo.png\""), "{html}");
}

#[test]
fn multi_image_wall_keeps_the_add_tile_until_the_limit() {
    let two = json!({"gallery": [image("g/1.png", Some("/m/1.png")), image("g/2.png", Some("/m/2.png"))]});
    let gallery = || ImageUpload::new("gallery").multiple().keep_existing_files();
    let open = wall(two.clone(), gallery().max_files(3_usize));
    assert_eq!(count(&open, "data-upload-token="), 2, "{open}");
    // 加号排在已有图片和本次选中的图片之后。
    let tiles = open.find("data-upload-token=\"g/2.png\"").expect("tile");
    let pending = open.find("kxed-upload-pending").expect("pending");
    let add = open.find("kxed-image-add").expect("add");
    assert!(tiles < pending && pending < add, "{open}");
    // 多图不在原方块上换图，方块里没有进度和替换键。
    assert!(!open.contains("aria-label=\"Replace\""), "{open}");
    assert_eq!(count(&open, "kxed-image-tile-progress"), 1, "{open}");
    assert!(open.contains("x-bind:aria-label=\"item.name\""), "{open}");

    // 到了数量上限：加号消失，file input 禁用，拖进来的文件也不接。
    let full = wall(two.clone(), gallery().max_files(2_usize));
    assert_eq!(count(&full, "kxed-image-add"), 0, "{full}");
    assert!(full.contains(" disabled"), "{full}");
    assert_eq!(count(&full, "aria-label=\"Remove photo.png\""), 2, "{full}");

    // 只读：只剩图片，没有加号、操作键和提示。
    let locked = wall(two, gallery().max_files(3_usize).readonly());
    assert_eq!(count(&locked, "data-upload-token="), 2, "{locked}");
    for gone in [
        "kxed-image-add",
        "<button",
        "kxed-upload-hint",
        "kxed-upload-pending",
        "kxed-upload-error",
    ] {
        assert!(!locked.contains(gone), "{gone}: {locked}");
    }
}
