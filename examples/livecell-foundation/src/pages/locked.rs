//! 组件页的锁定字段：禁用的 Repeater 与带已有文件的 FileUpload、只读的 KeyValue 与 Builder 不出集合按钮；
//! 只读与禁用的 TextInput、MarkdownEditor 与 RichText 各一个，浏览器回归据此核对两种锁定外观；只读的 Checkbox、Toggle、
//! Select、Radio、Slider 与 ColorPicker 核对点击与键盘改不了值；lg 档的行内按钮随字段放大。

use kxed::plugins::livecell::sdui::{
    Builder, BuilderBlock, BuilderType, Checkbox, ClosureCtx, ColorPicker, FileUpload, KeyValue,
    KeyValueEntry, MarkdownEditor, Radio, RadioOption, Repeater, RepeaterItem, RichText, Schema,
    Select, SelectOption, Size, Slider, TextInput, Toggle,
};
use kxed::serde_json::{json, Value};

/// 锁定的上传字段里预置的文件：锁定后这一行只剩下载链接，没有删除、重排与上传。
pub(super) fn state() -> Value {
    json!({
        "locked_files": [
            {"token": "demo/contract.pdf", "name": "contract.pdf", "content_type": "application/pdf", "size": 2048},
        ],
    })
}

pub(super) fn collections() -> Schema {
    let email = || Schema::new().component(TextInput::make("email").label("Email"));
    let headline = || Schema::new().component(TextInput::make("headline").label("Headline"));
    let items = || {
        [
            RepeaterItem::make("first").schema(email()),
            RepeaterItem::make("second").schema(email()),
        ]
    };
    let locked = Schema::new()
        .component(
            Repeater::make("shipped_lines")
                .label("Shipped lines")
                .schema(email())
                .items(items())
                .disabled(),
        )
        .component(
            KeyValue::make("frozen_meta")
                .label("Frozen metadata")
                .entries([KeyValueEntry::new("env", "prod")])
                .readonly(),
        )
        .component(
            Builder::make("frozen_sections")
                .label("Frozen sections")
                .types([BuilderType::new("hero", "Hero").schema(headline())])
                .blocks([BuilderBlock::make("intro", "hero")
                    .label("Intro")
                    .schema(headline())])
                .readonly(),
        )
        .component(
            FileUpload::make("locked_files")
                .label("Locked attachments")
                .unverified_tokens()
                .multiple()
                .reorderable()
                .downloadable()
                .file_url(|ctx: &ClosureCtx| {
                    let token = ctx.get("token").and_then(Value::as_str).unwrap_or_default();
                    format!("/files/{token}")
                })
                .disabled(),
        );
    choices(editors(locked))
        .component(
            Repeater::make("contacts_lg")
                .label("Contacts (large)")
                .schema(email())
                .items(items())
                .size(Size::Lg),
        )
        .component(
            TextInput::make("secret_lg")
                .label("Secret (large)")
                .password()
                .revealable()
                .size(Size::Lg),
        )
}

/// 只读的选择类控件：浏览器不认它们的 `readonly`，渲染为 `disabled` 加 `data-kxed-readonly`，点击与键盘都改不了值。
fn choices(schema: Schema) -> Schema {
    let status = [
        SelectOption::new("open", "Open"),
        SelectOption::new("closed", "Closed"),
    ];
    let tiers = [
        RadioOption::new("basic", "Basic"),
        RadioOption::new("pro", "Pro"),
    ];
    schema
        .component(
            Checkbox::make("frozen_agree")
                .label("Terms accepted")
                .checked(true)
                .readonly(),
        )
        .component(
            Toggle::make("frozen_active")
                .label("Active")
                .checked(true)
                .readonly(),
        )
        .component(
            Select::make("frozen_status")
                .label("Status")
                .options(status)
                .value("open")
                .readonly(),
        )
        .component(
            Radio::make("frozen_tier")
                .label("Tier")
                .options(tiers)
                .value("basic")
                .readonly(),
        )
        .component(
            Slider::make("frozen_volume")
                .label("Volume")
                .value("40")
                .readonly(),
        )
        .component(
            ColorPicker::make("frozen_color")
                .label("Brand color")
                .value("#228be6")
                .readonly(),
        )
}

/// 只读与禁用各一组：只读外框取 `--kxed-readonly`，禁用取三个 disabled token，编辑器的工具栏两种都禁用。
fn editors(schema: Schema) -> Schema {
    schema
        .component(
            TextInput::make("frozen_code")
                .label("Order code")
                .value("A-1042")
                .readonly(),
        )
        .component(
            TextInput::make("archived_code")
                .label("Archived code")
                .value("B-0007")
                .disabled(),
        )
        .component(
            MarkdownEditor::make("frozen_notes")
                .label("Release notes")
                .value("**Shipped** on Monday")
                .readonly(),
        )
        .component(
            MarkdownEditor::make("archived_notes")
                .label("Archived notes")
                .value("Superseded")
                .disabled(),
        )
        .component(
            RichText::make("frozen_body")
                .label("Announcement")
                .value("<div>Shipped</div>")
                .readonly(),
        )
        .component(
            RichText::make("archived_body")
                .label("Archived announcement")
                .value("<div>Superseded</div>")
                .disabled(),
        )
}
