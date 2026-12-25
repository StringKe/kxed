use super::derived::{field_errors, runtime_for};
use super::support::Drafts;
use crate::sdui::{modal_field, Viewer};
use serde_json::json;

/// 弹窗下拉带初始值，用户没动它就提交：必填校验通过，提交数据包含页面显示的初始值。
#[tokio::test]
async fn an_untouched_modal_select_submits_its_displayed_default() {
    for action in ["$resource.action.tag", "$resource.action.tag_required"] {
        let drafts = Drafts::seed();
        let runtime = runtime_for(&drafts);
        let mut page = runtime
            .test("/draft-notes", Viewer::anonymous())
            .await
            .unwrap();
        let reply = page.submit(action).await.unwrap();
        assert_eq!(field_errors(reply), Vec::<String>::new(), "{action}");
        assert_eq!(
            drafts.data().actions,
            [json!({"kind": "first"})],
            "{action}"
        );
    }
}

/// 弹窗下拉用户改选后以用户的值为准；主动清空可清空的下拉时提交空值，不回到初始值。
#[tokio::test]
async fn a_modal_select_keeps_user_selection_and_explicit_clear() {
    const TAG: &str = "$resource.action.tag";
    const TAG_REQUIRED: &str = "$resource.action.tag_required";

    let drafts = Drafts::seed();
    let runtime = runtime_for(&drafts);
    let mut page = runtime
        .test("/draft-notes", Viewer::anonymous())
        .await
        .unwrap();
    let kind = modal_field(TAG, "kind");
    let reply = page
        .set(format!("field:{kind}"), "second")
        .submit(TAG)
        .await
        .unwrap();
    assert_eq!(field_errors(reply), Vec::<String>::new());
    assert_eq!(drafts.data().actions, [json!({"kind": "second"})]);

    let drafts = Drafts::seed();
    let runtime = runtime_for(&drafts);
    let mut page = runtime
        .test("/draft-notes", Viewer::anonymous())
        .await
        .unwrap();
    let reply = page
        .set(format!("field:{kind}"), "")
        .submit(TAG)
        .await
        .unwrap();
    assert_eq!(field_errors(reply), Vec::<String>::new());
    assert_eq!(drafts.data().actions, [json!({"kind": ""})]);

    let drafts = Drafts::seed();
    let runtime = runtime_for(&drafts);
    let mut page = runtime
        .test("/draft-notes", Viewer::anonymous())
        .await
        .unwrap();
    let required_kind = modal_field(TAG_REQUIRED, "kind");
    let refused = page
        .set(format!("field:{required_kind}"), "")
        .submit(TAG_REQUIRED)
        .await
        .unwrap();
    assert_eq!(field_errors(refused), [required_kind]);
    assert!(drafts.data().actions.is_empty());
}

/// 初始值驱动联动字段时，渲染与提交保持一致：
/// 1) 初始值让必填字段 `detail` 显示；2) 初始值让必填字段 `other` 隐藏；3) 改选后联动翻转。
#[tokio::test]
async fn modal_default_drives_linked_visibility_consistently_on_render_and_submit() {
    const LINKED: &str = "$resource.action.tag_linked";
    let drafts = Drafts::seed();
    let runtime = runtime_for(&drafts);
    let mut page = runtime
        .test("/draft-notes", Viewer::anonymous())
        .await
        .unwrap();

    let kind = modal_field(LINKED, "kind");
    let detail = modal_field(LINKED, "detail");
    let other = modal_field(LINKED, "other");

    // 打开弹窗后的初始渲染：kind 初始值为 first -> detail 可见，other 隐藏。
    let html = super::modals::open_all(&mut page, "tag_linked").await;
    assert!(
        html.contains(&format!(r#"data-livecell-field="{detail}""#)),
        "expected detail field visible on initial render"
    );
    assert!(
        !html.contains(&format!(r#"data-livecell-field="{other}""#)),
        "expected other field hidden on initial render"
    );

    // 未填 detail 直接提交：只报可见的 detail 必填，不报隐藏的 other。
    let refused = page.submit(LINKED).await.unwrap();
    assert_eq!(field_errors(refused), std::slice::from_ref(&detail));
    assert!(drafts.data().actions.is_empty());

    // 填了 detail 后提交：通过并收到 kind + detail（不含 other）。
    let accepted = page
        .set(format!("field:{detail}"), "alpha")
        .submit(LINKED)
        .await
        .unwrap();
    assert_eq!(field_errors(accepted), Vec::<String>::new());
    assert_eq!(
        drafts.data().actions,
        [json!({"kind": "first", "detail": "alpha"})]
    );

    // 用户改选 kind 为 second：渲染切换为 detail 隐藏、other 可见；提交按新可见性校验与输出。
    let drafts = Drafts::seed();
    let runtime = runtime_for(&drafts);
    let mut page = runtime
        .test("/draft-notes", Viewer::anonymous())
        .await
        .unwrap();
    super::modals::open_all(&mut page, "tag_linked").await;
    page.set(format!("field:{kind}"), "second")
        .sync()
        .await
        .unwrap();
    let html = page.html().to_owned();
    assert!(
        !html.contains(&format!(r#"data-livecell-field="{detail}""#)),
        "expected detail hidden after switching to second"
    );
    assert!(
        html.contains(&format!(r#"data-livecell-field="{other}""#)),
        "expected other visible after switching to second"
    );
    let refused = page.submit(LINKED).await.unwrap();
    assert_eq!(field_errors(refused), std::slice::from_ref(&other));
    let accepted = page
        .set(format!("field:{other}"), "beta")
        .submit(LINKED)
        .await
        .unwrap();
    assert_eq!(field_errors(accepted), Vec::<String>::new());
    assert_eq!(
        drafts.data().actions,
        [json!({"kind": "second", "other": "beta"})]
    );
}

/// 编辑记录列值为 null 且字段有声明初始值时，渲染与提交一致回退到初始值（普通与必填均一致）；
/// 用户显式清空写入空串/空数组/false 时仍以清空为准，不回到初始值。
#[test]
fn null_record_values_fall_back_to_declared_defaults_on_render_and_submit() {
    use crate::sdui::fields::{Cascader, CascaderOption, Checkbox, Select, SelectOption};
    use crate::sdui::schema::{ClosureCtx, Dehydrator, Schema, Validator};
    use crate::sdui::{RenderOperation, TextInput, Viewer};
    use std::collections::BTreeMap;

    let schema = Schema::new()
        .component(Select::make("kind").value("first").clearable().options([
            SelectOption::new("first", "First"),
            SelectOption::new("second", "Second"),
        ]))
        .component(
            Select::make("kind_required")
                .value("first")
                .clearable()
                .options([
                    SelectOption::new("first", "First"),
                    SelectOption::new("second", "Second"),
                ])
                .required(),
        )
        .component(TextInput::make("note").value("hello"))
        .component(TextInput::make("note_required").value("hello").required())
        .component(Checkbox::make("agree").checked(true))
        .component(
            Cascader::make("region")
                .value(["zj", "hz"])
                .options([CascaderOption::new("zj", "Zhejiang")
                    .children([CascaderOption::new("hz", "Hangzhou")])])
                .required(),
        );

    let null_record = json!({
        "kind": null,
        "kind_required": null,
        "note": null,
        "note_required": null,
        "agree": null,
        "region": null,
    });

    // 渲染时 null 记录值全部展示为声明初始值。
    let errors = BTreeMap::new();
    let viewer = Viewer::anonymous();
    let ctx = ClosureCtx::for_render(
        &errors,
        &null_record,
        &viewer,
        RenderOperation::Direct,
        false,
    );
    let html = schema.render_to_string(&ctx);
    assert!(html.contains(">First<"), "{html}");
    assert!(html.contains(r#"value="hello""#), "{html}");
    assert!(html.contains("checked"), "{html}");
    assert!(html.contains("Hangzhou"), "{html}");

    // 提交时校验与脱水与渲染一致：必填通过，输出初始值而非 null。
    let validator = Validator::from_schema(schema.clone());
    let dehydrator = Dehydrator::from_schema(schema);
    assert_eq!(validator.run(&null_record), BTreeMap::new());
    assert_eq!(
        dehydrator.apply(&null_record),
        json!({
            "kind": "first",
            "kind_required": "first",
            "note": "hello",
            "note_required": "hello",
            "agree": true,
            "region": ["zj", "hz"],
        })
    );

    // 主动清空写空串/空数组/false 时，仍以清空为准。
    let cleared = json!({
        "kind": "",
        "kind_required": "",
        "note": "",
        "note_required": "",
        "agree": false,
        "region": [],
    });
    let errs = validator.run(&cleared);
    assert!(errs.contains_key("kind_required"), "{errs:?}");
    assert!(errs.contains_key("note_required"), "{errs:?}");
    assert!(errs.contains_key("region"), "{errs:?}");
    assert!(!errs.contains_key("kind"), "{errs:?}");
    assert!(!errs.contains_key("note"), "{errs:?}");
    assert_eq!(
        dehydrator.apply(&cleared),
        json!({
            "kind": "",
            "kind_required": "",
            "note": "",
            "note_required": "",
            "agree": false,
            "region": [],
        })
    );
}

/// 同类带 `.value(..)` / `.values(..)` / `.checked(..)` 的字段走同一条校验与脱水路径：
/// 未触碰时提交声明初始值，用户改写或主动清空时以用户值为准，disabled 字段仍排除出提交面。
#[test]
fn declared_field_defaults_validate_and_dehydrate_across_field_kinds() {
    use crate::sdui::fields::{
        Cascader, CascaderOption, Checkbox, CheckboxList, CheckboxOption, ChipGroup, ChipOption,
        Hidden, NumberInput, Radio, RadioOption, Select, SelectOption, Toggle, ToggleButtonOption,
        ToggleButtons,
    };
    use crate::sdui::schema::{Dehydrator, Schema, Validator};
    use crate::sdui::TextInput;

    let schema = Schema::new()
        .component(TextInput::make("note").value("hello").required())
        .component(TextInput::make("optional"))
        .component(TextInput::make("locked").value("secret").disabled())
        .component(NumberInput::make("count").value("3").required())
        .component(Hidden::make("source").value("modal"))
        .component(
            Radio::make("mode")
                .value("fast")
                .options([
                    RadioOption::new("fast", "Fast"),
                    RadioOption::new("slow", "Slow"),
                ])
                .required(),
        )
        .component(
            Select::make("tags")
                .multiple()
                .values(["a", "b"])
                .options([SelectOption::new("a", "A"), SelectOption::new("b", "B")])
                .required(),
        )
        .component(
            ToggleButtons::make("size")
                .value("md")
                .options([
                    ToggleButtonOption::new("sm", "SM"),
                    ToggleButtonOption::new("md", "MD"),
                ])
                .required(),
        )
        .component(
            ChipGroup::make("level")
                .value("p1")
                .options([ChipOption::new("p1", "P1"), ChipOption::new("p2", "P2")])
                .required(),
        )
        .component(
            CheckboxList::make("perms")
                .values(["read"])
                .options([
                    CheckboxOption::new("read", "Read"),
                    CheckboxOption::new("write", "Write"),
                ])
                .required(),
        )
        .component(Checkbox::make("agree").checked(true))
        .component(Toggle::make("enabled").checked(true))
        .component(
            Cascader::make("region")
                .value(["zj", "hz"])
                .options([CascaderOption::new("zj", "Zhejiang")
                    .children([CascaderOption::new("hz", "Hangzhou")])])
                .required(),
        );

    let validator = Validator::from_schema(schema.clone());
    let dehydrator = Dehydrator::from_schema(schema);

    assert!(validator.run(&json!({})).is_empty());
    assert_eq!(
        dehydrator.apply(&json!({})),
        json!({
            "note": "hello",
            "count": "3",
            "source": "modal",
            "mode": "fast",
            "tags": ["a", "b"],
            "size": "md",
            "level": "p1",
            "perms": ["read"],
            "agree": true,
            "enabled": true,
            "region": ["zj", "hz"],
        })
    );

    let cleared = json!({
        "note": "",
        "tags": [],
        "agree": false,
        "enabled": false,
        "mode": "slow",
    });
    let errors = validator.run(&cleared);
    assert!(errors.contains_key("note"), "{errors:?}");
    assert!(errors.contains_key("tags"), "{errors:?}");
    assert!(!errors.contains_key("mode"), "{errors:?}");
    let out = dehydrator.apply(&cleared);
    assert_eq!(out["note"], json!(""));
    assert_eq!(out["tags"], json!([]));
    assert_eq!(out["agree"], json!(false));
    assert_eq!(out["enabled"], json!(false));
    assert_eq!(out["mode"], json!("slow"));
    assert_eq!(out.get("locked"), None);
    assert_eq!(out.get("optional"), None);
}
