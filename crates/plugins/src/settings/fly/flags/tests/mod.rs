use super::render::{messages, SOURCES};

#[test]
fn all_locales_parse_and_share_english_keys() {
    let _ = messages();
    let en = SOURCES.iter().find(|(lang, _)| *lang == "en").unwrap().1;
    let keys: Vec<&str> = en
        .lines()
        .filter_map(|line| line.split_once(" = ").map(|(k, _)| k.trim()))
        .filter(|key| !key.is_empty())
        .collect();
    for (lang, content) in SOURCES {
        for key in &keys {
            assert!(
                content.contains(&format!("{key} =")),
                "locale {lang} missing key {key}"
            );
        }
    }
}

#[test]
fn features_css_includes_mobile_card_stacking_under_40rem() {
    let css = include_str!("../features.css");
    let block = css
        .split("@media (max-width: 40rem)")
        .nth(1)
        .expect("features.css should define @media (max-width: 40rem)");
    assert!(
        block.contains(".kxed-features-table > .kxed-table-head"),
        "{block}"
    );
    assert!(block.contains("display: none"), "{block}");
    assert!(
        block.contains(".kxed-features-table .kxed-table-row"),
        "{block}"
    );
    assert!(
        block.contains("grid-template-columns: minmax(0, 1fr)"),
        "{block}"
    );
    assert!(block.contains("overflow-wrap: anywhere"), "{block}");
}

#[cfg(feature = "seaorm-sqlite")]
mod integration;
