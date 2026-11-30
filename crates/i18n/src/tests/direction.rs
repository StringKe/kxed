use super::locale;
use crate::{Catalog, Language, MessageArg, PageLanguage, TextDirection};

const FSI: char = '\u{2068}';
const PDI: char = '\u{2069}';

#[test]
fn bcp47_script_and_language_subtags_determine_text_direction() {
    for tag in [
        "ar",
        "ar-SA",
        "he",
        "he-IL",
        "iw",
        "fa",
        "fa-IR",
        "ur",
        "ps",
        "sd",
        "yi",
        "ji",
        "dv",
        "ug",
        "ku",
        "ckb",
        "syr",
        "nqo",
        "uz-Arab",
        "pa-Arab-PK",
        "ff-Adlm",
        "men-Mend",
        "rhg-Rohg",
        "ar-Hebr",
    ] {
        let parsed = locale(tag);
        assert_eq!(parsed.direction(), TextDirection::Rtl, "{tag}");
        assert!(parsed.direction().is_rtl(), "{tag}");
        assert!(!parsed.direction().is_ltr(), "{tag}");
        assert_eq!(parsed.direction().as_str(), "rtl", "{tag}");
        assert_eq!(parsed.direction().to_string(), "rtl", "{tag}");
    }

    for tag in [
        "en",
        "en-US",
        "zh-CN",
        "zh-Hant-TW",
        "fr",
        "ja",
        "hi",
        "uz",
        "uz-Cyrl",
        "ar-Latn",
        "ku-Latn",
        "he-Latn",
        "fa-Cyrl",
    ] {
        let parsed = locale(tag);
        assert_eq!(parsed.direction(), TextDirection::Ltr, "{tag}");
        assert!(parsed.direction().is_ltr(), "{tag}");
        assert!(!parsed.direction().is_rtl(), "{tag}");
        assert_eq!(parsed.direction().as_str(), "ltr", "{tag}");
        assert_eq!(parsed.direction().to_string(), "ltr", "{tag}");
    }
}

#[test]
fn language_and_page_language_expose_locale_direction() {
    let arabic = Language::parse("ar-SA").expect("ar-SA");
    assert_eq!(arabic.direction(), TextDirection::Rtl);
    assert_eq!(PageLanguage::direction(&arabic), TextDirection::Rtl);

    let chinese = Language::parse("zh-CN").expect("zh-CN");
    assert_eq!(chinese.direction(), TextDirection::Ltr);
    assert_eq!(PageLanguage::direction(&chinese), TextDirection::Ltr);
}

/// RTL 文案插值必须包裹 FSI/PDI 隔离符以防英文品牌名与 URL 反转，LTR 保持无隔离符。
#[test]
fn rtl_catalog_isolates_interpolated_arguments_while_ltr_stays_plain() {
    let catalog = Catalog::builder()
        .add_ftl("en", "welcome = Welcome to { $brand } at { $url }")
        .and_then(|builder| builder.add_ftl("ar", "welcome = مرحباً بك في { $brand } على { $url }"))
        .and_then(|builder| builder.add_ftl("he", "welcome = שלום { $brand }"))
        .expect("catalog")
        .build();

    let args = [
        ("brand", MessageArg::from("kxed")),
        ("url", MessageArg::from("https://kxed.dev")),
    ];
    let en = catalog.message_with(&locale("en"), "welcome", &args);
    assert_eq!(en, "Welcome to kxed at https://kxed.dev");
    assert!(!en.contains(FSI));
    assert!(!en.contains(PDI));

    let ar = catalog.message_with(&locale("ar"), "welcome", &args);
    assert_eq!(
        ar,
        format!("مرحباً بك في {FSI}kxed{PDI} على {FSI}https://kxed.dev{PDI}")
    );

    let he = catalog.message_with(&locale("he"), "welcome", &[args[0].clone()]);
    assert_eq!(he, format!("שלום {FSI}kxed{PDI}"));
}
