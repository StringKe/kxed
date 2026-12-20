//! 组件页的锁定字段：禁用的 Repeater 与带预置文件的 FileUpload、只读的 KeyValue 与 Builder 均不渲染集合操作按钮。
//! 只读与禁用的 TextInput、MarkdownEditor、RichText 与 SegmentedControl 各设一组，供浏览器回归核对锁定外观。
//! 只读的 Checkbox、Toggle、Select、Radio、Slider 与 ColorPicker 拦截点击和键盘修改；md 档字段的添加键随字段取 md 档。

use kxed::plugins::livecell::sdui::{
    Builder, BuilderBlock, BuilderType, Checkbox, Chip, ChipGroup, ChipOption, ClosureCtx,
    ColorPicker, FileUpload, KeyValue, KeyValueEntry, MarkdownEditor, Placeholder, Radio,
    RadioOption, Repeater, RepeaterItem, RichText, Schema, SegmentedControl, SegmentedOption,
    Select, SelectOption, Size, Slider, TextInput, Toggle, ToggleButtonOption, ToggleButtons,
    Transfer, TransferItem,
};
use kxed::serde_json::{json, Value};

/// 锁定的上传字段里预置的文件：锁定后这一行只剩下载链接，没有删除、重排与上传。
pub(super) fn state() -> Value {
    json!({
        "locked_files": [
            {"token": "demo/contract.pdf", "name": "contract.pdf", "content_type": "application/pdf", "size": crate::SAMPLE_CONTRACT.len()},
        ],
        "audited_lines": [
            {"sku": "A-1", "note": ""},
            {"sku": "B-2", "note": ""},
            {"sku": "C-3", "note": ""},
        ],
    })
}

/// 条目没有 id、子字段只读的 Repeater：删除与调整顺序之后，去掉 `readonly` 改 SKU 的写入仍被丢弃，同一次提交的 Note 照常写入，`audited_stored` 显示服务端的值。
fn audited(schema: Schema) -> Schema {
    schema
        .component(
            Repeater::make("audited_lines")
                .label("Audited lines")
                .schema(
                    Schema::new()
                        .component(TextInput::make("sku").label("SKU").readonly())
                        .component(TextInput::make("note").label("Note")),
                ),
        )
        .component(
            Placeholder::make("audited_stored")
                .label("Stored lines")
                .content(|ctx: &ClosureCtx| {
                    let text = |line: &Value, key: &str| {
                        line.get(key)
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned()
                    };
                    let lines = ctx.get("audited_lines").and_then(Value::as_array);
                    let stored = lines
                        .into_iter()
                        .flatten()
                        .map(|line| format!("{}:{}", text(line, "sku"), text(line, "note")));
                    stored.collect::<Vec<_>>().join(",")
                }),
        )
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
    pressables(choices(editors(audited(locked))))
        .component(
            Repeater::make("contacts_lg")
                .label("Contacts (large)")
                .schema(email())
                .items(items())
                .size(Size::Md),
        )
        .component(
            TextInput::make("secret_lg")
                .label("Secret (large)")
                .password()
                .revealable()
                .size(Size::Md),
        )
}

/// 禁用与可点的条目并排：ToggleButtons、Chip、ChipGroup 与 Transfer 的禁用、只读项按下时没有位移与叠底，可点项有。
fn pressables(schema: Schema) -> Schema {
    let layouts = || {
        [
            ToggleButtonOption::new("grid", "Grid"),
            ToggleButtonOption::new("rows", "Rows").disabled(),
        ]
    };
    schema
        .component(
            ToggleButtons::make("draft_layout")
                .label("Layout")
                .options(layouts()),
        )
        .component(
            ToggleButtons::make("frozen_layout")
                .label("Frozen layout")
                .options(layouts())
                .readonly(),
        )
        .component(Chip::make("frozen_pinned").label("Pinned").readonly())
        .component(
            Chip::make("archived_pinned")
                .label("Archived pin")
                .tooltip("Pinning is closed for archived items")
                .disabled(),
        )
        .component(
            Chip::make("draft_pinned")
                .label("Draft pin")
                .tooltip("Pin the draft to the top"),
        )
        .component(ChipGroup::make("draft_tags").label("Tags").options([
            ChipOption::new("urgent", "Urgent"),
            ChipOption::new("legacy", "Legacy").disabled(),
        ]))
        .component(Transfer::make("draft_reviewers").label("Reviewers").items([
            TransferItem::new("ada", "Ada"),
            TransferItem::new("lin", "Lin").disabled(),
        ]))
}

/// 只读的选择类控件：浏览器不认它们的 `readonly`，渲染为 `disabled` 加 `data-kxed-readonly`，点击与键盘都改不了值。
/// `draft_*` 与 `archived_*` 是同类控件的可编辑与禁用对照，浏览器回归据此核对三种外观可区分。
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
        .component(Toggle::make("frozen_muted").label("Muted").readonly())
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
        .component(views("frozen_view", "View").readonly())
        .component(views("archived_view", "Archived view").disabled())
        .component(views("draft_view", "Draft view"))
        .component(Toggle::make("draft_muted").label("Draft muted"))
        .component(
            Toggle::make("archived_muted")
                .label("Archived muted")
                .disabled(),
        )
        .component(
            Slider::make("draft_volume")
                .label("Draft volume")
                .value("40")
                .fill_track(),
        )
        .component(
            Slider::make("archived_volume")
                .label("Archived volume")
                .value("40")
                .disabled(),
        )
}

/// 只读与禁用的 SegmentedControl 各一个：只读底槽取 `--kxed-readonly`，禁用的底槽与选中项取 disabled token。
fn views(name: &str, label: &str) -> SegmentedControl {
    SegmentedControl::make(name)
        .label(label)
        .options([
            SegmentedOption::new("list", "List"),
            SegmentedOption::new("board", "Board"),
        ])
        .value("list")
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
                .value(announcement("Shipped"))
                .readonly(),
        )
        .component(
            RichText::make("archived_body")
                .label("Archived announcement")
                .value(announcement("Superseded"))
                .disabled(),
        )
}

/// 只有一段文字的富文本文档。
fn announcement(text: &str) -> Value {
    json!({
        "type": "doc",
        "content": [{"type": "paragraph", "content": [{"type": "text", "text": text}]}],
    })
}
