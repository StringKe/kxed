use super::super::PageHeader;
use super::*;
use crate::sdui::{
    Closure, Schema, SchemaComponentExt, TextInput, ToggleAction, modal_open_field, modal_scope,
};
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn folded_row_action_modal_renders_only_once() {
    let modal_renders = Arc::new(AtomicUsize::new(0));
    let mut allowed = BTreeSet::new();
    allowed.insert(Some("emp-1".to_owned()));
    let make_action = |name: &str, counter: Option<Arc<AtomicUsize>>| {
        let mut action = ResourceAction::new(name, ActionScope::Record).configure(|a| {
            if let Some(counter) = counter {
                a.label(name)
                    .modal_heading(Closure::new(move |_| {
                        counter.fetch_add(1, Ordering::SeqCst);
                        "Confirm".to_owned()
                    }))
                    .modal_description("desc")
            } else {
                a.label(name)
            }
        });
        action.kind = super::super::ActionKind::Custom;
        (action, allowed.clone())
    };

    let row = RowActions {
        links: Vec::new,
        actions: vec![
            make_action("a1", None),
            make_action("a2", None),
            make_action("a3", None),
            make_action("folded_modal", Some(modal_renders.clone())),
        ],
        record_links: Vec::new(),
        delete: None,
        key_field: "id",
        namespace: None,
        inline_limit: 2,
    };
    let html = render_row(&row);
    assert!(html.contains("folded_modal"), "{html}");
    assert_eq!(modal_renders.load(Ordering::SeqCst), 1);
}

fn render_row(row: &RowActions) -> String {
    let state = json!({"id": "emp-1"});
    let errors = std::collections::BTreeMap::new();
    let viewer = crate::sdui::Viewer::anonymous();
    let ctx = ClosureCtx::for_render(
        &errors,
        &state,
        &viewer,
        crate::sdui::RenderOperation::Direct,
        false,
    );
    row.render_schema_with_assets(&ctx).0
}

fn colored_row(colors: &[Color], inline_limit: usize) -> RowActions {
    let mut allowed = BTreeSet::new();
    allowed.insert(Some("emp-1".to_owned()));
    let actions = colors
        .iter()
        .enumerate()
        .map(|(index, color)| {
            let name = format!("act{index}");
            let mut action = ResourceAction::new(&name, ActionScope::Record)
                .configure(|a| a.label(&name).color(*color));
            action.kind = super::super::ActionKind::Custom;
            (action, allowed.clone())
        })
        .collect();
    RowActions {
        links: Vec::new,
        actions,
        record_links: Vec::new(),
        delete: Some(RowDelete::new("Row".to_owned(), false, |_: &str| true)),
        key_field: "id",
        namespace: None,
        inline_limit,
    }
}

fn labelled_row(count: usize, inline_limit: usize) -> RowActions {
    colored_row(&vec![Color::Gray; count], inline_limit)
}

/// 删除与其他操作一起按顺序占平铺名额：全部放得下才平铺，否则只平铺前几个，删除收进「More」。
#[test]
fn delete_stays_inline_only_when_every_row_action_fits() {
    let pair = render_row(&labelled_row(1, 2));
    assert!(pair.contains("kxed-row-wide-only"), "{pair}");
    let crowded = render_row(&labelled_row(3, 2));
    assert!(!crowded.contains("kxed-row-wide-only"), "{crowded}");
    assert!(
        crowded.contains("act0") && crowded.contains("act1"),
        "{crowded}"
    );
    let roomy = render_row(&labelled_row(2, 4));
    assert!(roomy.contains("kxed-row-wide-only"), "{roomy}");
}

/// 菜单里那份删除的确认弹窗，每份弹窗的 key 在页面里唯一。
const MENU_DELETE: &str = "emp-1:menu\" data-kxed-backdrop-close=";

/// 行里因 `in_more_menu` 已经有「更多」时，删除只在菜单底部出现一次，行尾不再另放一份。
#[test]
fn delete_joins_an_existing_more_menu_instead_of_staying_inline() {
    let mut row = labelled_row(3, 2);
    row.actions[2].0.in_more_menu = true;
    row.actions[1].0.in_more_menu = true;
    let html = render_row(&row);
    assert!(!html.contains("kxed-row-wide-only"), "{html}");
    assert!(!html.contains("kxed-row-narrow-only"), "{html}");
    assert_eq!(html.matches(MENU_DELETE).count(), 1, "{html}");
}

/// 「More」里普通项在前、橙色其次、红色在后，删除始终在最后。
#[test]
fn more_menu_orders_normal_then_warning_then_danger_then_delete() {
    let html = render_row(&colored_row(
        &[Color::Danger, Color::Warning, Color::Gray],
        0,
    ));
    let at = |needle: &str| {
        html.find(needle)
            .unwrap_or_else(|| panic!("{needle}: {html}"))
    };
    assert!(at(">act2<") < at(">act1<"), "{html}");
    assert!(at(">act1<") < at(">act0<"), "{html}");
    assert!(at(">act0<") < at("emp-1:menu"), "{html}");
}

#[test]
fn pinned_row_actions_keep_exactly_one_deletion_in_more() {
    for count in 1..=4 {
        for limit in 1..=4 {
            for mask in 0..(1 << count) {
                let mut row = labelled_row(count, limit);
                for (i, (action, _)) in row.actions.iter_mut().enumerate() {
                    action.in_more_menu = (mask & (1 << i)) != 0;
                }
                let html = render_row(&row);
                let inline = mask == 0 && count <= limit;
                assert_eq!(
                    html.contains("kxed-row-wide-only"),
                    inline,
                    "{count}/{limit}/{mask}: {html}"
                );
                assert_eq!(
                    html.contains("kxed-row-narrow-only"),
                    inline,
                    "{count}/{limit}/{mask}: {html}"
                );
                assert_eq!(html.matches(MENU_DELETE).count(), 1, "{html}");
            }
        }
    }
}

/// 同一个 Record 动作在列表行、页头平铺与「更多」菜单里显示同样的文字，`ctx.get` 都读所属记录。
fn by_status(paused: &'static str, active: &'static str) -> Closure<String> {
    Closure::new(move |ctx: &ClosureCtx<'_>| {
        let is_active = ctx.get("status").and_then(Value::as_str) == Some("active");
        String::from(if is_active { active } else { paused })
    })
}

fn actions(in_menu: bool) -> Vec<ResourceAction> {
    let color = || {
        Closure::new(|ctx: &ClosureCtx<'_>| match ctx.get("status") {
            Some(status) if status == "active" => Color::Warning,
            _ => Color::Green,
        })
    };
    [
        ResourceAction::new("plain", ActionScope::Record).configure(|a| {
            a.label(by_status("恢复项目", "暂停项目"))
                .color(color())
                .modal_heading(by_status("确认恢复", "确认暂停"))
                .modal_schema(Schema::new().component(TextInput::make("status")))
        }),
        ResourceAction::new("confirm", ActionScope::Record)
            .configure(|a| a.label(by_status("启用", "停用")).color(color()))
            .popconfirm(by_status("要启用吗", "要停用吗")),
        ResourceAction::new("flip", ActionScope::Record).from_toggle(
            ToggleAction::make("flip", "status")
                .when_value("active")
                .turn_on_label("上线")
                .turn_off_label("下线"),
        ),
    ]
    .into_iter()
    .map(|action| {
        if in_menu {
            action.in_more_menu()
        } else {
            action
        }
    })
    .collect()
}

fn permitted(in_menu: bool) -> ActionState {
    let mut state = ActionState::new(actions(in_menu));
    for name in ["plain", "confirm", "flip"] {
        let grants = state.allowed.entry(String::from(name)).or_default();
        grants.insert(Some(String::from("1")));
    }
    state
}

fn header(in_menu: bool, record: &Value, page: &Value) -> String {
    let controls = permitted(in_menu).controls(
        Some(("1", record)),
        PageHeader::default(),
        Some(false),
        "header",
    );
    render_in(&Schema::new().components(controls), page)
}

fn render_in(component: &impl SchemaComponent, page: &Value) -> String {
    let errors = std::collections::BTreeMap::new();
    let viewer = crate::sdui::Viewer::anonymous();
    let operation = crate::sdui::RenderOperation::Direct;
    let ctx = ClosureCtx::for_render(&errors, page, &viewer, operation, false);
    component.render_schema_with_assets(&ctx).0
}

fn row(record: &Value) -> String {
    let grants = BTreeSet::from([Some(String::from("1"))]);
    let row = RowActions {
        links: Vec::new,
        actions: actions(false)
            .into_iter()
            .map(|action| (action, grants.clone()))
            .collect(),
        record_links: Vec::new(),
        delete: None,
        key_field: "id",
        namespace: None,
        inline_limit: 3,
    };
    render_in(&row, record)
}

#[test]
fn row_header_and_more_menu_show_the_same_record_text() {
    // 页面 state 里的同名字段取相反的值：读错来源就会显示成另一组文字。
    for (status, page_status, shown, absent) in [
        (
            "active",
            "paused",
            ["暂停项目", "确认暂停", "停用", "要停用吗", "下线"],
            ["恢复项目", "确认恢复", "要启用吗", "上线"],
        ),
        (
            "paused",
            "active",
            ["恢复项目", "确认恢复", "启用", "要启用吗", "上线"],
            ["暂停项目", "确认暂停", "要停用吗", "下线"],
        ),
    ] {
        // 关着的弹窗不渲染标题，三处都先打开。
        let open = modal_open_field(&permitted(false).action_key("plain", Some("1")));
        let record = json!({"id": "1", "status": status, open.as_str(): true});
        let page = json!({"status": page_status, open.as_str(): true});
        for (place, html) in [
            ("row", row(&record)),
            ("header", header(false, &record, &page)),
            ("menu", header(true, &record, &page)),
        ] {
            for text in shown {
                assert!(html.contains(text), "{place} misses {text}: {html}");
            }
            for text in absent {
                assert!(!html.contains(text), "{place} shows {text}: {html}");
            }
        }
    }
}

#[test]
fn header_modal_fields_keep_their_own_input() {
    let record = json!({"id": "1", "status": "active"});
    let key = permitted(false).action_key("plain", Some("1"));
    let page = json!({
        modal_scope(&key): {"status": "用户填的"},
        modal_open_field(&key): true,
    });
    for in_menu in [false, true] {
        let html = header(in_menu, &record, &page);
        assert!(html.contains("用户填的"), "{html}");
        assert!(!html.contains("value=\"active\""), "{html}");
    }
}
