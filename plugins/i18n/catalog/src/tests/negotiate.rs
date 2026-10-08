use super::{locale, sample};
use crate::{negotiate, LocaleInputs, MAX_ACCEPT_LANGUAGE_BYTES, MAX_LOCALE_BYTES};

#[test]
fn cookie_wins_over_viewer_and_viewer_over_accept_language() {
    let supported = [locale("en"), locale("zh-CN"), locale("fr")];
    let default = locale("en");
    let all = LocaleInputs {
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
        cookie: Some("fr"),
        viewer: Some("zh-CN"),
        accept_language: Some("en"),
    };
    assert_eq!(
        negotiate(viewer_after_bad_cookie, &supported, &default),
        locale("zh-CN")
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
