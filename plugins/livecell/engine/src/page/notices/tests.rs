use super::*;
use crate::i18n::BUILTIN_SOURCES;
use std::collections::BTreeSet;

fn locale(tag: &str) -> Locale {
    Locale::parse(tag).unwrap()
}

/// FTL 源里的 message id。内置目录每条都是单行 `key = 文本`。
fn keys(source: &str) -> BTreeSet<&str> {
    source
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once(" = "))
        .map(|(key, _)| key.trim())
        .collect()
}

/// 只用 runtime 的英文页面不能弹出别的语言的提示：内置目录按 page locale 给出全部文案，没有的语言回到英文。
#[test]
fn the_builtin_copy_follows_the_page_locale() {
    for (tag, title, failed, stay) in [
        (
            "en",
            "This page has expired",
            "The action did not complete",
            "Stay on page",
        ),
        (
            "ja",
            "This page has expired",
            "The action did not complete",
            "Stay on page",
        ),
        ("zh-CN", "页面已失效", "操作没有完成", "留在此页"),
    ] {
        let copy = NoticeCopy::resolve(None, &locale(tag));
        assert_eq!(copy.get("expired-title"), Some(title), "{tag}");
        assert_eq!(copy.get("command-failed-title"), Some(failed), "{tag}");
        assert_eq!(copy.get("leave-stay"), Some(stay), "{tag}");
        for (name, text) in copy.attributes() {
            assert!(
                !text.starts_with("livecell-"),
                "{tag} {name} fell back to the key"
            );
        }
    }
}

/// 支持第三种语言的应用在自己的目录里写 `livecell-*` 条目即可，只写的那几项生效，其余回到内置英文。
#[test]
fn an_application_catalog_supplies_a_third_language() {
    let catalog = Catalog::builder()
        .add_ftl("en", "greeting = Hello")
        .unwrap()
        .add_ftl(
            "ja",
            "livecell-expired-title = ページの有効期限が切れました",
        )
        .unwrap()
        .build();
    let copy = NoticeCopy::resolve(Some(&catalog), &locale("ja"));
    assert_eq!(
        copy.get("expired-title"),
        Some("ページの有効期限が切れました")
    );
    assert_eq!(copy.get("expired-action"), Some("Reload"));
}

/// 应用目录只按 page 的语言查：应用写了英文条目时，中文页面仍取内置中文，英文页面取应用的条目。
#[test]
fn an_application_entry_in_one_language_does_not_shadow_another() {
    let catalog = Catalog::builder()
        .add_ftl("en", "livecell-limit-title = Too many changes")
        .unwrap()
        .add_ftl("zh-CN", "greeting = 你好")
        .unwrap()
        .build();
    let chinese = NoticeCopy::resolve(Some(&catalog), &locale("zh-CN"));
    assert_eq!(chinese.get("limit-title"), Some("提交内容过多"));
    let english = NoticeCopy::resolve(Some(&catalog), &locale("en"));
    assert_eq!(english.get("limit-title"), Some("Too many changes"));
}

/// 提示名只有 `NOTICES` 一个来源：每一项在两份内置目录里都有条目，两份目录的 key 集合相同。
#[test]
fn every_notice_item_has_a_builtin_entry_in_each_language() {
    let names: BTreeSet<String> = NOTICES
        .iter()
        .flat_map(|(notice, items)| {
            items
                .iter()
                .map(move |item| format!("livecell-{notice}-{item}"))
        })
        .collect();
    let mut sets = Vec::new();
    for (tag, source) in BUILTIN_SOURCES {
        let defined = keys(source);
        for name in &names {
            assert!(defined.contains(name.as_str()), "{tag} is missing {name}");
        }
        sets.push(defined);
    }
    assert_eq!(sets[0], sets[1]);
    assert_eq!(
        NoticeCopy::resolve(None, &Locale::en())
            .attributes()
            .count(),
        names.len()
    );
}
