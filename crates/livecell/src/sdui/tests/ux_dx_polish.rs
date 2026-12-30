use crate::sdui::account::auth::LoginForm;
use crate::sdui::account::{
    AccountForm, AccountPage, GlobalSearch, GlobalSearchError, GlobalSearchSource,
    GlobalSearchState, SearchQuery, SearchResult,
};
use crate::sdui::actions::modal_testing;
use crate::sdui::table::MemoryRecords;
use crate::sdui::*;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;

struct EmptySearch;

impl GlobalSearchSource for EmptySearch {
    async fn search(&self, _query: &SearchQuery) -> Result<Vec<SearchResult>, GlobalSearchError> {
        Ok(Vec::new())
    }
}

#[test]
fn select_searchable_renders_no_match_hint_and_clear_button() {
    let single = Select::make("role")
        .label("Role")
        .searchable()
        .clearable()
        .options([
            SelectOption::new("admin", "Admin"),
            SelectOption::new("user", "User"),
        ])
        .value("admin")
        .render_to_string();
    assert!(single.contains("kxed-select-empty"), "{single}");
    assert!(single.contains("No matching options"), "{single}");
    assert!(single.contains("kxed-select-clear"), "{single}");
    assert!(single.contains(icons::x().as_str()), "{single}");
    crate::sdui::csp_subset::assert_csp_subset(&single);

    let required = Select::make("role")
        .searchable()
        .options([SelectOption::new("admin", "Admin")])
        .value("admin")
        .render_to_string();
    assert!(!required.contains("kxed-select-clear"), "{required}");

    let required = Select::make("role")
        .searchable()
        .required()
        .options([SelectOption::new("admin", "Admin")])
        .value("admin")
        .render_to_string();
    assert!(!required.contains("kxed-select-clear"), "{required}");

    let multiple = Select::make("tags")
        .multiple()
        .searchable()
        .clearable()
        .options([SelectOption::new("a", "A"), SelectOption::new("b", "B")])
        .values(["a"])
        .render_to_string();
    assert!(multiple.contains("kxed-select-clear"), "{multiple}");
    assert!(multiple.contains("[&quot;tags&quot;,[]]"), "{multiple}");
    crate::sdui::csp_subset::assert_csp_subset(&multiple);
}

#[tokio::test]
async fn table_empty_state_shows_reset_button_when_filtered_and_default_icon_when_bare() {
    let mut bare = TableState::new("items", Arc::new(MemoryRecords::new(Vec::new())));
    bare.load().await;
    let bare_html = Table::make(&bare)
        .column(TextColumn::make("name"))
        .render_to_string();
    assert!(bare_html.contains("kxed-empty-icon"), "{bare_html}");
    assert!(bare_html.contains("<p class=\"kxed-label\""), "{bare_html}");
    assert!(
        bare_html.contains("><!--kx:t-->No records<!--/kx:t--></p>"),
        "{bare_html}"
    );

    let mut filtered = TableState::new("items", Arc::new(MemoryRecords::new(Vec::new())))
        .declare(crate::sdui::TableCapabilities::new().global_search());
    filtered.read_location("/items", Some("items_search=ghost"));
    filtered.load().await;
    let filtered_html = Table::make(&filtered)
        .column(TextColumn::make("name"))
        .render_to_string();
    assert!(
        filtered_html.contains("No matching results"),
        "{filtered_html}"
    );
    assert!(filtered_html.contains("Reset filters"), "{filtered_html}");
    assert!(
        filtered_html.contains("data-livecell-navigate"),
        "{filtered_html}"
    );
}

#[test]
fn global_search_guards_modals_selects_on_focus_and_supports_platform_shortcut() {
    let state = GlobalSearchState::new("global", Arc::new(EmptySearch));
    let html = GlobalSearch::make(&state).render_to_string();
    for key in ["meta", "ctrl"] {
        let binding = format!(r#"x-on:keydown.{key}.k.window="focusShortcut($event)""#);
        assert!(html.contains(&binding), "{html}");
    }
    assert!(html.contains("Ctrl K"), "{html}");
    assert!(html.contains("⌘K"), "{html}");
    crate::sdui::csp_subset::assert_csp_subset(&html);
}

#[test]
fn account_form_has_submit_guard_and_login_form_is_revealable_by_default() {
    let page = AccountPage::new("Sign in")
        .form(AccountForm::new("/login", "Sign in").primary())
        .document("csrf-token");
    assert!(page.contains("data-kxed-submit-guard=\"true\""), "{page}");

    let login = LoginForm::make().render_to_string();
    assert!(login.contains("type=\"button\""), "{login}");

    let hidden = LoginForm::make().without_revealable().render_to_string();
    assert!(!hidden.contains("type=\"button\""), "{hidden}");
}

#[test]
fn section_and_fieldset_support_grid_columns_directly() {
    let section = Section::make("Profile")
        .columns(2)
        .columns_md(3)
        .schema(schema![
            TextInput::make("name"),
            TextInput::make("bio").column_span(2),
        ])
        .render_to_string();
    assert!(section.contains("kxed-section-body kxed-grid"), "{section}");
    assert!(section.contains("--kxed-cols:2"), "{section}");
    assert!(section.contains("--kxed-cols-md:3"), "{section}");

    let fieldset = Fieldset::make("Address")
        .columns(2)
        .schema(schema![TextInput::make("city"), TextInput::make("zip")])
        .render_to_string();
    assert!(
        fieldset.contains("kxed-fieldset-body kxed-grid"),
        "{fieldset}"
    );
    assert!(fieldset.contains("--kxed-cols:2"), "{fieldset}");
}

#[test]
fn action_order_independence_semantic_colors_and_modal_color_inheritance() {
    let before = Action::make("ban")
        .label("Ban")
        .danger()
        .input(json!({"force": true}))
        .success_message("Banned")
        .run("users.ban")
        .requires_confirmation();

    let html = modal_testing::render_open(&before, &["ban"]);
    let footer = &html[html.find("kxed-modal-footer").expect("modal footer")..];
    assert!(footer.contains("kxed-color-danger"), "{footer}");

    let warn = modal_testing::render_open(
        &Action::make("archive").warning().requires_confirmation(),
        &["archive"],
    );
    let warn_footer = &warn[warn.find("kxed-modal-footer").expect("modal footer")..];
    assert!(warn_footer.contains("kxed-color-warning"), "{warn_footer}");

    let overridden = modal_testing::render_open(
        &Action::make("ban").danger().modal_color(Color::Primary),
        &["ban"],
    );
    let overridden_footer =
        &overridden[overridden.find("kxed-modal-footer").expect("modal footer")..];
    assert!(
        overridden_footer.contains("kxed-color-primary"),
        "{overridden_footer}"
    );
}

#[tokio::test]
async fn heterogeneous_macros_compile_and_render() {
    let form = schema![
        TextInput::make("name"),
        Checkbox::make("active"),
        DatePicker::make("birthday"),
    ];
    let form_html = form.render_to_string(&ClosureCtx::empty());
    assert!(form_html.contains("name=\"name\""));
    assert!(form_html.contains("name=\"active\""));
    assert!(form_html.contains("name=\"birthday\""));

    let mut state = TableState::new(
        "users",
        Arc::new(MemoryRecords::new(vec![json!({
            "id": 1,
            "name": "Ada",
            "status": "paid",
            "created_at": "2026-09-05T11:22:33Z"
        })])),
    );
    state.load().await;
    let table_html = Table::make(&state)
        .columns(columns![
            TextColumn::make("name"),
            BadgeColumn::make("status").states([("paid", "Paid", Color::Success)]),
            DateColumn::make("created_at"),
        ])
        .render_to_string();
    assert!(table_html.contains("Ada"));
    assert!(table_html.contains("Paid"));
    assert!(table_html.contains("kxed-color-success"));
    assert!(table_html.contains("data-livecell-local-time=\"datetime\""));

    let info_html = Infolist::make(json!({
        "name": "Ada",
        "status": "paid",
        "created_at": "2026-09-05T11:22:33Z"
    }))
    .entries(entries![
        TextEntry::make("name"),
        TextEntry::make("status").states([("paid", "Paid", Color::Success)]),
        DateEntry::make("created_at"),
    ])
    .render_to_string();
    assert!(info_html.contains("Ada"));
    assert!(info_html.contains("kxed-badge kxed-color-success"));
    assert!(info_html.contains("data-livecell-local-time=\"datetime\""));
}

#[test]
fn infolist_from_schema_reads_real_viewer_defaults_two_cols_and_maps_types() {
    let form = schema![
        TextInput::make("name").label("Name"),
        Checkbox::make("active").label("Active"),
        DatePicker::make("joined_on").label("Joined"),
        TextInput::make("secret_note")
            .label("Admin Note")
            .visible(|ctx: &ClosureCtx| {
                ctx.viewer().and_then(Viewer::subject) == Some("admin")
            }),
    ];
    let record = json!({
        "name": "Ada",
        "active": true,
        "joined_on": "2026-09-05",
        "secret_note": "top-secret"
    });
    let infolist = Infolist::from_schema(record.clone(), form);

    let errors = BTreeMap::new();
    let admin = Viewer::authenticated("admin");
    let admin_ctx =
        ClosureCtx::for_render(&errors, &record, &admin, RenderOperation::Direct, false);
    let admin_html = infolist.render_schema_to_string(&admin_ctx);
    assert!(admin_html.contains("--kxed-cols-md:2"), "{admin_html}");
    assert!(admin_html.contains("top-secret"), "{admin_html}");
    assert!(admin_html.contains("<time"), "{admin_html}");
    assert!(admin_html.contains("kxed-infolist-boolean"), "{admin_html}");

    let guest = Viewer::authenticated("guest");
    let guest_ctx =
        ClosureCtx::for_render(&errors, &record, &guest, RenderOperation::Direct, false);
    let guest_html = infolist.render_schema_to_string(&guest_ctx);
    assert!(!guest_html.contains("top-secret"), "{guest_html}");
}

#[tokio::test]
async fn badge_column_dedups_overrides_and_icon_enum_and_notification_class_work() {
    let mut state = TableState::new(
        "orders",
        Arc::new(MemoryRecords::new(vec![json!({"id": 1, "status": "paid"})])),
    );
    state.load().await;
    let html = Table::make(&state)
        .column(
            BadgeColumn::make("status")
                .color_for("paid", Color::Danger)
                .color_for("paid", Color::Success)
                .icon_for("paid", Icon::Trash)
                .icon_for("paid", Icon::CheckCircle),
        )
        .render_to_string();
    assert!(html.contains("kxed-color-success"), "{html}");
    assert!(!html.contains("kxed-color-danger"), "{html}");
    assert!(
        html.contains(Icon::CheckCircle.to_html().as_str()),
        "{html}"
    );

    let action_html = Action::make("delete")
        .icon(Icon::Trash)
        .modal_icon(Icon::AlertTriangle)
        .render_to_string();
    assert!(action_html.contains(Icon::Trash.to_html().as_str()));

    let stat_html = render_to_string(|sink| {
        Stat::make("Users", "42")
            .icon(Icon::Users)
            .render(&ClosureCtx::empty(), sink);
    });
    assert!(stat_html.contains(Icon::Users.to_html().as_str()));

    let notif = Notification::success("Saved")
        .icon(Icon::Check)
        .class("custom-toast");
    let record = NotificationRecord {
        id: "n1".to_string(),
        level: notif.level_name().to_string(),
        message: notif.message(),
        read: false,
    };
    let rendered_notice = render_to_string(|sink| NotificationTheme::new().render(&[record], sink));
    assert!(
        rendered_notice.contains("custom-toast"),
        "{rendered_notice}"
    );
    assert!(
        rendered_notice.contains(Icon::Check.to_html().as_str()),
        "{rendered_notice}"
    );
}

#[test]
fn repeatable_text_entry_badge_keeps_semantic_color_and_boolean_entry_renders_pill_label() {
    for [first, second] in [["active", "failed"], ["failed", "active"]] {
        let html = Infolist::make(json!({
            "enabled": true,
            "disabled": false,
            "items": [
                {"name": "Alpha", "status": first},
                {"name": "Beta", "status": second}
            ]
        }))
        .entry(BooleanEntry::make("enabled"))
        .entry(BooleanEntry::make("disabled").false_label("Off"))
        .entry(
            RepeatableEntry::make("items")
                .table()
                .entry(TextEntry::make("name"))
                .entry(TextEntry::make("status").badge().color(|ctx: &ClosureCtx| {
                    match ctx.get("status").and_then(|v| v.as_str()) {
                        Some("active") => Color::Success,
                        _ => Color::Danger,
                    }
                })),
        )
        .render_to_string();

        assert!(
            html.split("<span ").any(|chunk| {
                chunk.starts_with("class=\"kxed-badge kxed-color-success\" data-variant=\"light\"")
                    && chunk.contains("><!--kx:t-->active<!--/kx:t--></span>")
            }),
            "{html}"
        );
        assert!(
            html.split("<span ").any(|chunk| {
                chunk.starts_with("class=\"kxed-badge kxed-color-danger\" data-variant=\"light\"")
                    && chunk.contains("><!--kx:t-->failed<!--/kx:t--></span>")
            }),
            "{html}"
        );
        assert!(
        html.contains("<span class=\"kxed-badge kxed-infolist-boolean kxed-color-success\" data-variant=\"light\""),
        "{html}"
    );
        assert!(
            html.contains("<span><!--kx:t-->true<!--/kx:t--></span></span>"),
            "{html}"
        );
        assert!(
            html.contains("<span><!--kx:t-->Off<!--/kx:t--></span></span>"),
            "{html}"
        );
    }
}

#[tokio::test]
async fn table_head_never_renders_empty_search_row_without_visible_searchable_columns() {
    let mut state = TableState::new(
        "users",
        Arc::new(MemoryRecords::new(vec![json!({"id":1,"name":"Ada"})])),
    );
    state.load().await;
    for global in [false, true] {
        for visible in 0..4 {
            let mut table = Table::make(&state).column(TextColumn::make("name"));
            if global {
                table = table.searchable();
            }
            for (bit, key) in [(1, "secret"), (2, "label")] {
                table = table.column(
                    TextColumn::make(key)
                        .searchable()
                        .visible(visible & bit != 0),
                );
            }
            let html = table.render_to_string();
            let thead = &html[html.find("<thead").unwrap()..html.find("</thead>").unwrap()];
            assert_eq!(
                thead.matches("<tr ").count(),
                1 + usize::from(visible != 0),
                "{thead}"
            );
            if visible == 0 {
                assert!(!thead.contains("kxed-table-search"), "{thead}");
            }
        }
    }
}

#[test]
fn select_multiple_renders_option_checkboxes_and_removable_tag_pills() {
    let choices = ["rust", "ts", "go"];
    for mask in 1usize..8 {
        let selected: Vec<_> = choices
            .iter()
            .enumerate()
            .filter_map(|(i, key)| (mask & (1 << i) != 0).then_some(*key))
            .collect();
        let html = Select::make("tags")
            .label("Tags")
            .multiple()
            .searchable()
            .options(choices.map(|key| SelectOption::new(key, key)))
            .values(selected.iter().copied())
            .render_to_string();
        assert!(html.contains("kxed-select-option-check"), "{html}");
        assert!(html.contains("data-checked=\"true\""), "{html}");
        assert_eq!(html.contains("data-checked=\"false\""), mask != 7, "{html}");
        assert!(html.contains("kxed-select-tags"), "{html}");
        assert!(html.contains("kxed-select-tag"), "{html}");
        assert!(
            html.contains("data-livecell-click=\"$field.toggle\""),
            "{html}"
        );
        for key in choices {
            let tag = format!("data-kxed-select-remove-tag=\"{key}\"");
            assert_eq!(html.contains(&tag), selected.contains(&key), "{html}");
        }
        crate::sdui::csp_subset::assert_csp_subset(&html);
    }
}

#[test]
fn clear_and_remove_buttons_allow_document_click_dispatch() {
    let choices = ["alpha", "beta", "gamma"];
    let mut blocked = Vec::new();
    for multiple in [false, true] {
        for mask in 0usize..8 {
            if !multiple && mask.count_ones() > 1 {
                continue;
            }
            let values: Vec<_> = choices
                .iter()
                .enumerate()
                .filter_map(|(i, key)| (mask & (1 << i) != 0).then_some(*key))
                .collect();
            let field = Select::make("tags")
                .clearable()
                .options(choices.map(|key| SelectOption::new(key, key)));
            let field = if multiple {
                field.multiple().values(values.iter().copied())
            } else if let Some(key) = values.first() {
                field.value(*key)
            } else {
                field
            };
            let html = field.render_to_string();
            let mut clear = 0;
            let mut remove = 0;
            for (tag, _) in html.split('<').filter_map(|s| s.split_once('>')) {
                let action = if tag.contains("kxed-select-clear") {
                    // 清除键一直在 DOM 里，没有选中项时用 `hidden` 收起。
                    clear += usize::from(!tag.contains(" hidden"));
                    FIELD_SELECT
                } else if tag.contains("data-kxed-select-remove-tag=") {
                    remove += 1;
                    FIELD_TOGGLE
                } else {
                    continue;
                };
                assert!(
                    tag.contains(&format!("data-livecell-click=\"{action}\"")),
                    "{tag}"
                );
                if tag.contains("x-on:click.stop") {
                    blocked.push((multiple, mask, action));
                }
            }
            assert_eq!(clear, usize::from(mask != 0), "{html}");
            assert_eq!(remove, if multiple { values.len() } else { 0 }, "{html}");
        }
    }
    assert!(blocked.is_empty(), "{blocked:?}");
}
