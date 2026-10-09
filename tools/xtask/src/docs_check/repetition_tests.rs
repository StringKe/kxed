use super::repetition::{check, paragraphs, scanned, THRESHOLD};

/// 互不重复的汉字，避免周期串让窗口在别的位置也对上。
fn shared(length: usize) -> String {
    (0..length as u32)
        .map(|index| char::from_u32(0x4e00 + index * 7).unwrap())
        .collect()
}

fn documents(files: &[(&str, String)]) -> Vec<String> {
    let documents: Vec<(String, String)> = files
        .iter()
        .map(|(path, source)| ((*path).to_owned(), source.clone()))
        .collect();
    check(&documents)
}

fn tail(document: &str, line: usize, length: usize, owner: &str, owner_line: usize) -> String {
    format!("{document}:{line}: repeats {length} characters of {owner}:{owner_line}; keep the detail in its owner listed in docs/README.md#细节归属 and link to it")
}

#[test]
fn fifty_shared_characters_across_files_fail_and_forty_nine_pass() {
    let text = shared(THRESHOLD);
    let found = documents(&[
        ("docs/A.md", format!("甲{text}乙\n")),
        ("docs/B.md", format!("# 标题\n\n丙{text}丁\n")),
    ]);
    assert_eq!(found, [tail("docs/B.md", 3, 50, "docs/A.md", 1)]);
    let short = shared(THRESHOLD - 1);
    assert!(documents(&[
        ("docs/A.md", format!("甲{short}乙\n")),
        ("docs/B.md", format!("丙{short}丁\n"))
    ])
    .is_empty());
}

#[test]
fn the_reported_length_is_the_longest_common_run() {
    let text = shared(63);
    let found = documents(&[
        ("docs/SPEC.md", format!("甲{text}乙\n")),
        ("docs/DESIGN.md", format!("丙{text}丁\n")),
    ]);
    assert_eq!(found, [tail("docs/DESIGN.md", 1, 63, "docs/SPEC.md", 1)]);
}

#[test]
fn two_paragraphs_of_one_file_fail_but_a_paragraph_never_repeats_itself() {
    let text = shared(THRESHOLD);
    let found = documents(&[("docs/A.md", format!("甲{text}乙\n\n丙{text}丁\n"))]);
    assert_eq!(found, [tail("docs/A.md", 3, 50, "docs/A.md", 1)]);
    assert!(documents(&[("docs/A.md", format!("甲{text}乙{text}丙\n"))]).is_empty());
}

#[test]
fn link_targets_whitespace_and_punctuation_are_ignored() {
    let text = shared(THRESHOLD);
    let (head, rest) = text.split_at(text.char_indices().nth(20).unwrap().0);
    let linked = format!("甲[{head}](SPEC.md#x)，{rest}。\n");
    let found = documents(&[
        ("docs/A.md", linked),
        ("docs/B.md", format!("- 丙 {text} 丁\n")),
    ]);
    assert_eq!(found, [tail("docs/B.md", 1, 50, "docs/A.md", 1)]);
}

#[test]
fn inline_code_names_are_references_not_prose() {
    let names = shared(THRESHOLD);
    let found = documents(&[
        ("docs/A.md", format!("甲`{names}`乙\n")),
        ("docs/B.md", format!("丙`{names}`丁\n")),
    ]);
    assert!(found.is_empty());
}

#[test]
fn code_blocks_tables_headings_and_html_are_not_prose() {
    let text = shared(THRESHOLD);
    let fence = format!(
        "```toml\n{text}\n```\n\n| a |\n|---|\n| {text} |\n\n## {text}\n\n<!-- {text} -->\n"
    );
    assert!(paragraphs(&fence).is_empty());
    assert!(documents(&[("docs/A.md", fence), ("docs/B.md", format!("{text}\n"))]).is_empty());
}

#[test]
fn history_translations_and_generated_copies_are_not_scanned() {
    for document in [
        "CHANGELOG.md",
        "docs/UPGRADING.md",
        "docs/verification/2026.md",
        "docs/en/guide/01-start.md",
        "CLAUDE.md",
        "AGENTS.md",
    ] {
        assert!(!scanned(document), "{document}");
    }
    for document in [
        "README.md",
        "docs/SPEC.md",
        "docs/guide/01-start.md",
        ".stdai/standards/root.md",
    ] {
        assert!(scanned(document), "{document}");
    }
}
