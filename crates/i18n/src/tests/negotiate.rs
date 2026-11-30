use super::{locale, sample};
use crate::{negotiate, LocaleInputs, MAX_ACCEPT_LANGUAGE_BYTES, MAX_LOCALE_BYTES};

#[test]
fn path_wins_over_cookie_viewer_and_accept_language() {
    let supported = [locale("en"), locale("zh-CN"), locale("fr"), locale("ar")];
    let default = locale("en");
    let all = LocaleInputs {
        path: Some("ar"),
        cookie: Some("fr"),
        viewer: Some("zh-CN"),
        accept_language: Some("zh-CN,zh;q=0.9"),
    };
    assert_eq!(negotiate(all, &supported, &default), locale("ar"));
    let invalid_path = LocaleInputs {
        path: Some("de"),
        ..all
    };
    assert_eq!(negotiate(invalid_path, &supported, &default), locale("fr"));
}

#[test]
fn cookie_wins_over_viewer_and_viewer_over_accept_language() {
    let supported = [locale("en"), locale("zh-CN"), locale("fr")];
    let default = locale("en");
    let all = LocaleInputs {
        path: None,
        cookie: Some("fr"),
        viewer: Some("zh-CN"),
        accept_language: Some("zh-CN,zh;q=0.9"),
    };
    assert_eq!(negotiate(all, &supported, &default), locale("fr"));
    let no_cookie = LocaleInputs {
        cookie: None,
        ..all
    };
    assert_eq!(negotiate(no_cookie, &supported, &default), locale("zh-CN"));
    assert_eq!(
        negotiate(LocaleInputs::default(), &supported, &default),
        default
    );
}

#[test]
fn accept_language_follows_q_values_and_skips_unsupported_ranges() {
    let i18n = sample();
    let header = |accept_language| {
        i18n.negotiate(LocaleInputs {
            accept_language: Some(accept_language),
            ..LocaleInputs::default()
        })
        .to_string()
    };
    assert_eq!(header("en;q=0.3, zh-CN;q=0.9"), "zh-CN");
    assert_eq!(header("en;q=0.5,zh-CN;Q=0.6"), "zh-CN");
    assert_eq!(header("fr-FR,zh-CN;q=0.8,en;q=0.5"), "zh-CN");
    assert_eq!(
        header("zh-CN;q=0.7, en;q=0.7"),
        "zh-CN",
        "equal weights keep header order"
    );
    assert_eq!(
        header("zh-CN;q=0, en;q=0.1"),
        "en",
        "q=0 means not acceptable"
    );
    assert_eq!(
        header("zh-CN;q=abc, en;q=0.1"),
        "en",
        "a malformed weight drops the range"
    );
    assert_eq!(header("de;q=0.9, fr;q=0.8"), "en");
    assert_eq!(
        header("*, zh-cn"),
        "zh-CN",
        "tags compare case-insensitively"
    );
    assert_eq!(header(""), "en");
}

#[test]
fn malformed_or_unsupported_explicit_inputs_fall_through_to_the_next_source() {
    let supported = [locale("en"), locale("zh-CN")];
    let default = locale("en");
    let oversized = "a".repeat(MAX_LOCALE_BYTES + 1);
    for cookie in ["", "not a tag!", "de", oversized.as_str()] {
        let inputs = LocaleInputs {
            path: None,
            cookie: Some(cookie),
            viewer: None,
            accept_language: Some("zh-CN"),
        };
        assert_eq!(
            negotiate(inputs, &supported, &default),
            locale("zh-CN"),
            "{cookie}"
        );
    }
    let viewer_after_bad_cookie = LocaleInputs {
        path: None,
        cookie: Some("fr"),
        viewer: Some("zh-CN"),
        accept_language: Some("en"),
    };
    assert_eq!(
        negotiate(viewer_after_bad_cookie, &supported, &default),
        locale("zh-CN")
    );
}

/// 显式来源去掉首尾空白后按大小写不敏感比较；超长的账户偏好与 cookie 一样整条不用。
#[test]
fn explicit_inputs_are_trimmed_case_insensitive_and_bounded() {
    let supported = [locale("en"), locale("zh-CN")];
    let default = locale("en");
    let cookie = |tag: &'static str| LocaleInputs {
        cookie: Some(tag),
        ..LocaleInputs::default()
    };
    assert_eq!(
        negotiate(cookie(" zh-CN "), &supported, &default),
        locale("zh-CN")
    );
    assert_eq!(
        negotiate(cookie("ZH-cn"), &supported, &default),
        locale("zh-CN")
    );
    let oversized = format!("zh-CN{}", " ".repeat(MAX_LOCALE_BYTES));
    let viewer = LocaleInputs {
        viewer: Some(oversized.as_str()),
        ..LocaleInputs::default()
    };
    assert_eq!(negotiate(viewer, &supported, &default), default);
}

/// 权重超出 `0..=1` 的条目整条不用；分号两侧的空白不影响解析。
#[test]
fn out_of_range_weights_drop_the_range_and_whitespace_is_tolerated() {
    let i18n = sample();
    let header = |accept_language| {
        i18n.negotiate(LocaleInputs {
            accept_language: Some(accept_language),
            ..LocaleInputs::default()
        })
        .to_string()
    };
    assert_eq!(header("zh-CN;q=1.5, en;q=0.1"), "en");
    assert_eq!(header("zh-CN;q=-0.5"), "en");
    assert_eq!(header("en;q=0.2 , zh-CN ; q=0.9"), "zh-CN");
    assert_eq!(header(" , ;q=0.5, zh-CN"), "zh-CN");
}

/// 全部来源都用不上时回到配置的默认语言，而不是支持列表里的第一项。
#[test]
fn nothing_usable_yields_the_configured_default_rather_than_the_first_supported() {
    let supported = [locale("en"), locale("zh-CN")];
    let default = locale("zh-CN");
    let inputs = LocaleInputs {
        path: None,
        cookie: Some("de"),
        viewer: Some("not a tag!"),
        accept_language: Some("fr-FR, de;q=0.5"),
    };
    assert_eq!(negotiate(inputs, &supported, &default), default);
}

#[test]
fn negotiation_preserves_supported_scripts_and_canonical_variants() {
    let supported = [locale("en"), locale("zh-Hant-TW"), locale("sl-rozaj-biske")];
    let default = locale("en");
    for (requested, expected) in [
        ("ZH-hant-tw", locale("zh-Hant-TW")),
        ("sl-biske-rozaj", locale("sl-rozaj-biske")),
    ] {
        for inputs in [
            LocaleInputs {
                cookie: Option::from(requested),
                ..LocaleInputs::default()
            },
            LocaleInputs {
                viewer: Option::from(requested),
                ..LocaleInputs::default()
            },
            LocaleInputs {
                accept_language: Option::from(requested),
                ..LocaleInputs::default()
            },
        ] {
            assert_eq!(negotiate(inputs, &supported, &default), expected);
        }
    }
}

#[test]
fn a_language_without_region_prefers_its_likely_region_in_every_source() {
    let supported = [locale("en"), locale("hu-RO"), locale("hu-HU")];
    let default = locale("en");
    for inputs in [
        LocaleInputs {
            cookie: Some("hu"),
            ..LocaleInputs::default()
        },
        LocaleInputs {
            viewer: Some("hu"),
            ..LocaleInputs::default()
        },
        LocaleInputs {
            accept_language: Some("hu"),
            ..LocaleInputs::default()
        },
    ] {
        assert_eq!(negotiate(inputs, &supported, &default), locale("hu-HU"));
    }
}

#[test]
fn the_locale_cookie_parser_ignores_malformed_pairs() {
    assert_eq!(crate::cookie_locale("kxed_locale"), None);
    assert_eq!(crate::cookie_locale("kxed_locale="), Some(""));
    assert_eq!(crate::cookie_locale("a=1;kxed_locale=zh-CN"), Some("zh-CN"));
    assert_eq!(
        crate::cookie_locale("KXED_LOCALE=zh-CN"),
        None,
        "the name is case-sensitive"
    );
}

#[test]
fn an_oversized_accept_language_header_is_ignored_entirely() {
    let supported = [locale("en"), locale("zh-CN")];
    let default = locale("en");
    let flood = format!("{},zh-CN", "x-y;q=0.1,".repeat(200));
    let padded = format!("zh-CN,{}", "x".repeat(MAX_ACCEPT_LANGUAGE_BYTES));
    for header in [flood.as_str(), padded.as_str()] {
        let inputs = LocaleInputs {
            accept_language: Some(header),
            ..LocaleInputs::default()
        };
        assert_eq!(negotiate(inputs, &supported, &default), default);
    }
}
