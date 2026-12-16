//! Infolist 合同测试：断言渲染出的 `<dl>` 与公开 builder 的行为，不断言实现细节。

mod collection;
mod date;
mod decoration;
mod descriptions;
mod entries;
mod hooks;
mod media;
mod split;
mod text;

use super::{Infolist, InfolistEntry, ListEntry, TextEntry};
use crate::sdui::{ClosureCtx, RenderOperation, RenderSink, SchemaComponentExt, Viewer};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(crate) fn strip_kx_anchors(html: &str) -> String {
    let mut no_comments = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(pos) = rest.find("<!--") {
        no_comments.push_str(&rest[..pos]);
        let after = &rest[pos + 4..];
        if after.starts_with("kx:") || after.starts_with("/kx:") {
            if let Some(end) = after.find("-->") {
                rest = &after[end + 3..];
                continue;
            }
        }
        no_comments.push_str("<!--");
        rest = after;
    }
    no_comments.push_str(rest);
    let mut out = String::with_capacity(no_comments.len());
    let mut rest = no_comments.as_str();
    while let Some(pos) = rest.find(" data-kx-s=\"") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + " data-kx-s=\"".len()..];
        if let Some(end) = after.find('"') {
            let val = &after[..end];
            if !val.is_empty() && val.bytes().all(|b| b.is_ascii_digit() || b == b',') {
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push_str(" data-kx-s=\"");
        rest = after;
    }
    out.push_str(rest);
    out
}

fn render(record: Value, build: impl FnOnce(Infolist) -> Infolist) -> String {
    strip_kx_anchors(&build(Infolist::make(record)).render_to_string())
}

/// 渲染上下文的持有者：field store 快照是求值根，记录来源闭包从这里读回整条记录。
struct Render {
    errors: BTreeMap<String, Vec<String>>,
    state: Value,
    viewer: Viewer,
}

impl Render {
    fn new(state: Value) -> Self {
        Self {
            errors: BTreeMap::new(),
            state,
            viewer: Viewer::anonymous(),
        }
    }

    fn ctx(&self) -> ClosureCtx<'_> {
        ClosureCtx::for_render(
            &self.errors,
            &self.state,
            &self.viewer,
            RenderOperation::Direct,
            false,
        )
    }
}

#[test]
fn labels_stack_above_values_in_a_definition_list() {
    let html = render(
        json!({"created_at": "2026-01-02", "team": {"name": "core"}}),
        |infolist| {
            infolist
                .entry(TextEntry::make("created_at"))
                .entry(TextEntry::make("team.name").label("Team"))
        },
    );

    assert!(html.starts_with("<dl class=\"kxed-infolist\" data-kxed-surface=\"auto\">"));
    assert!(html.contains(concat!(
        "<div class=\"kxed-infolist-entry\">",
        "<dt class=\"kxed-infolist-entry-label\">Created at</dt>",
        "<dd class=\"kxed-infolist-entry-value\">2026-01-02</dd>",
        "</div>"
    )));
    assert!(html.contains(
        "<dt class=\"kxed-infolist-entry-label\">Team</dt><dd class=\"kxed-infolist-entry-value\">core</dd>"
    ));
}

#[test]
fn inline_entries_put_the_label_beside_the_value() {
    let html = render(json!({"id": 7}), |infolist| {
        infolist.entry(TextEntry::make("id").inline())
    });

    assert!(html.contains("<div class=\"kxed-infolist-entry\" style=\"display:flex;"));
    assert!(html.contains("<dd class=\"kxed-infolist-entry-value\">7</dd>"));
}

#[test]
fn hidden_entries_disappear_and_helper_text_rides_with_the_value() {
    let html = render(json!({"secret": "s3cr3t", "email": "a@b.c"}), |infolist| {
        infolist
            .entry(TextEntry::make("secret").visible(false))
            .entry(TextEntry::make("email").helper_text("Verified"))
    });

    assert!(!html.contains("s3cr3t"));
    assert!(!html.contains("Secret"));
    assert!(html.contains(concat!(
        "<dd class=\"kxed-infolist-entry-value\">a@b.c",
        "<p class=\"kxed-infolist-entry-helper\">Verified</p></dd>"
    )));
}

#[test]
fn copyable_entries_carry_their_own_copy_source() {
    let html = render(json!({"token": "a\"b", "blank": null}), |infolist| {
        infolist
            .entry(TextEntry::make("token").copyable().copy_label("Copy token"))
            .entry(TextEntry::make("blank").copyable())
    });

    assert_eq!(html.matches("data-kxed-copy-button").count(), 1);
    assert!(html.contains("data-livecell-copy=\"a&quot;b\""), "{html}");
    assert!(html.contains("aria-label=\"Copy token\""), "{html}");
}

#[test]
fn default_copy_keys_name_the_entry_they_copy() {
    let html = render(json!({"path": "/a", "owner": "ann"}), |infolist| {
        infolist
            .entry(TextEntry::make("path").label("Storage path").copyable())
            .entry(TextEntry::make("owner").copyable())
    });
    assert!(html.contains("aria-label=\"Copy: Storage path\""), "{html}");
    assert!(html.contains("aria-label=\"Copy: Owner\""), "{html}");
}

#[test]
fn extra_classes_and_attributes_land_on_the_entry_wrapper() {
    let html = render(json!({"id": 1}), |infolist| {
        infolist.entry(
            TextEntry::make("id")
                .class("kxed-span-2")
                .extra_attribute("data-test", "id-entry"),
        )
    });

    assert!(html.contains(
        "<div class=\"kxed-infolist-entry kxed-span-2\" data-test=\"id-entry\"><dt class="
    ));
}

#[test]
fn the_record_source_is_evaluated_against_the_surrounding_context() {
    let context = Render::new(json!({"user": {"email": "a@b.c", "roles": ["admin"]}}));
    let html = strip_kx_anchors(
        &Infolist::make(|ctx: &ClosureCtx| ctx.get("user").cloned().unwrap_or_default())
            .entry(TextEntry::make("email"))
            .entry(ListEntry::make("roles"))
            .render_schema_to_string(&context.ctx()),
    );

    assert!(html.contains("<dd class=\"kxed-infolist-entry-value\">a@b.c</dd>"));
    assert!(html.contains("<li class=\"kxed-badge\" data-variant=\"light\">admin</li>"));
}

#[test]
fn third_party_entries_mix_with_built_in_ones() {
    struct Reversed {
        entry: super::Entry,
    }

    impl InfolistEntry for Reversed {
        fn entry(&self) -> &super::Entry {
            &self.entry
        }

        fn value(&self, prepared: &super::PreparedEntry<'_>, sink: &mut RenderSink<'_>) {
            let reversed: String = prepared.state().chars().rev().collect();
            sink.buf.push_escaped(&reversed);
        }
    }

    let html = render(json!({"code": "abc", "name": "kxed"}), |infolist| {
        infolist
            .entry(Reversed {
                entry: super::Entry::new("code", crate::sdui::ElementKind::INFOLIST_ENTRY_VALUE),
            })
            .entry(TextEntry::make("name"))
    });

    assert!(html.contains("<dd class=\"kxed-infolist-entry-value\">cba</dd>"));
    assert!(html.contains("<dd class=\"kxed-infolist-entry-value\">kxed</dd>"));
}
