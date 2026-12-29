use super::Tracked;
use super::guide_names::{DOCUMENTS, SKILLS, check, definitions, run};
use std::collections::BTreeSet;

const LIBRARY: &str = r#"
pub struct TextColumn;
impl TextColumn {
    pub const fn description_below(self) -> Self { self }
    pub(crate) fn hidden_helper(self) -> Self { self }
}
pub trait AppCtxDatabase {
    async fn transaction(&self);
}
pub enum ActionScope {
    #[default]
    Page,
    Bulk { limit: usize },
}
pub mod sdui {
    pub use other::Original as Renamed;
}
#[macro_export]
macro_rules! column_text_builders {
    () => {
        pub fn limit(mut self) -> Self { self }
    };
}
macro_rules! value_builders {
    ($($name:ident: $ty:ty,)+) => {
        $(pub fn $name(mut self, value: $ty) -> Self { self })+
    };
}
value_builders! {
    with_retention: Duration,
}
// pub fn commented_out() {}
const TEXT: &str = "pub struct Quoted;";
"#;

fn defined() -> BTreeSet<String> {
    definitions([super::rust_text::code_only(LIBRARY).as_str()])
}

fn failures(markdown: &str) -> Vec<String> {
    let tracked = Tracked::new(["docs/reference/HTTP.md".to_owned()]);
    check("docs/guide.md", markdown, &tracked, &defined())
}

#[test]
fn existing_names_and_manual_paths_pass() {
    let markdown = "`TextColumn::description_below`、`sdui::Renamed`、`AppCtxDatabase::transaction`、`ActionScope::Bulk`、`ActionScope::Page`、`TextColumn`、`column_text_builders!`、`kxed_core::TextColumn`、`std::env::var`、`ctx.config::<T>()`、`for attempt`、`docs/reference/HTTP.md`\n\n```rust,ignore\nMissing::inside_a_fence();\n```\n";
    assert_eq!(failures(markdown), Vec::<String>::new());
}

#[test]
fn methods_generated_by_macros_are_recognised() {
    let markdown = "`TextColumn::limit`、`TextColumn::with_retention(7)`";
    assert_eq!(failures(markdown), Vec::<String>::new());
}

#[test]
fn a_missing_name_is_reported_with_file_and_line() {
    let found =
        failures("# 能力\n\n| 需求 | 用 |\n| --- | --- |\n| 两行 | `TextColumn::subtitle` |\n");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].starts_with("docs/guide.md:5: `TextColumn::subtitle` names `subtitle`"),
        "{found:?}"
    );
}

#[test]
fn private_commented_quoted_and_renamed_away_names_do_not_count() {
    for name in [
        "TextColumn::hidden_helper",
        "TextColumn::commented_out",
        "Quoted",
        "sdui::Original",
        "missing_builders!",
    ] {
        assert_eq!(failures(&format!("`{name}`")).len(), 1, "{name}");
    }
}

#[test]
fn a_missing_manual_path_is_reported() {
    let found = failures("见 `crates/livecell/docs/GONE.md`。");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].starts_with("docs/guide.md:1: `crates/livecell/docs/GONE.md` points at a manual"),
        "{found:?}"
    );
}

#[test]
fn missing_guide_documents_are_reported() {
    let root = tempfile::tempdir().unwrap();
    let found = run(root.path(), &Tracked::new([])).unwrap();
    assert_eq!(found.len(), DOCUMENTS.len() + SKILLS.len(), "{found:?}");
    for (failure, path) in found.iter().zip(DOCUMENTS.iter().chain(SKILLS)) {
        assert!(failure.starts_with(path), "{failure}");
    }
}
