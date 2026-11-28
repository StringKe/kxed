use super::*;

fn zh() -> Locale {
    locale("zh-CN")
}

#[test]
fn format_number_groups_and_rounds_by_language() {
    assert_eq!(
        I18n::format_number(&Locale::en(), 1234567.891, None),
        "1,234,567.891"
    );
    assert_eq!(
        I18n::format_number(&Locale::en(), -1234567.891, Some(2)),
        "-1,234,567.89"
    );
    assert_eq!(I18n::format_number(&zh(), 3.5, Some(2)), "3.50");
    assert_eq!(
        I18n::format_number(&locale("de"), 1234.5, Some(2)),
        "1.234,50"
    );
    assert_eq!(I18n::format_number(&Locale::en(), f64::NAN, None), "NaN");
    assert_eq!(
        I18n::format_number(&Locale::en(), f64::NEG_INFINITY, None),
        "-∞"
    );
}

#[test]
fn format_currency_uses_the_language_symbol_and_the_currency_minor_units() {
    assert_eq!(
        I18n::format_currency(&Locale::en(), -1234.5, "USD").unwrap(),
        "-$1,234.50"
    );
    assert_eq!(
        I18n::format_currency(&Locale::en(), 1234.5, "cny").unwrap(),
        "CN¥1,234.50"
    );
    assert_eq!(
        I18n::format_currency(&zh(), -1234.5, "CNY").unwrap(),
        "-¥1,234.50"
    );
    assert_eq!(
        I18n::format_currency(&zh(), 1234.5, "USD").unwrap(),
        "US$1,234.50"
    );
    assert_eq!(
        I18n::format_currency(&zh(), 1234.5, "JPY").unwrap(),
        "JP¥1,235"
    );
    assert_eq!(
        I18n::format_currency(&Locale::en(), 1.0, "¥").unwrap_err(),
        I18nError::InvalidCurrency("¥".into())
    );
}

#[test]
fn format_currency_uses_currency_specific_separators_without_an_empty_symbol() {
    assert_eq!(
        I18n::format_currency(&locale("pt-PT"), 12345.67, "PTE").unwrap(),
        "12,345$67"
    );
}

const SYMBOLLESS_CHILD: &str = "KXED_TEST_I18N_CHILD_SYMBOLLESS_CURRENCY";

/// ICU4X 只在 debug 构建把数据错误直接写进 stderr，libtest 捕获不到，所以在子进程里格式化再看它的 stderr。
#[test]
fn a_currency_without_a_cldr_symbol_prints_its_code_and_writes_nothing_to_stderr() {
    let expected = [
        ("en", "CHF", "CHF\u{a0}1,234.50"),
        ("zh-CN", "CHF", "CHF\u{a0}1,234.50"),
        ("de", "XTS", "1.234,50\u{a0}XTS"),
    ];
    if std::env::var_os(SYMBOLLESS_CHILD).is_some() {
        for (tag, code, _) in expected {
            let text = I18n::format_currency(&locale(tag), 1234.5, code).unwrap();
            println!("{tag} {code} = {text}");
        }
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "tests::format::a_currency_without_a_cldr_symbol_prints_its_code_and_writes_nothing_to_stderr",
            "--nocapture",
        ])
        .env(SYMBOLLESS_CHILD, "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stdout}{stderr}");
    for (tag, code, text) in expected {
        assert!(
            stdout.contains(&format!("{tag} {code} = {text}\n")),
            "{stdout}"
        );
    }
    assert!(!stderr.contains("ICU4X data error"), "{stderr}");
}

#[test]
fn format_date_writes_the_date_and_the_given_time_without_zone_conversion() {
    let at = "2026-10-22T09:05:07+08:00";
    assert_eq!(
        I18n::format_date(&zh(), "2026-10-22", DateLength::Medium).unwrap(),
        "2026年10月22日"
    );
    assert_eq!(
        I18n::format_date(&zh(), at, DateLength::Short).unwrap(),
        "2026/10/22 09:05:07"
    );
    assert_eq!(
        I18n::format_date(&Locale::en(), "2026-10-22", DateLength::Medium).unwrap(),
        "Oct 22, 2026"
    );
    assert_eq!(
        I18n::format_date(&Locale::en(), "2026-10-22", DateLength::Long).unwrap(),
        "October 22, 2026"
    );
    assert_eq!(
        I18n::format_date(&Locale::en(), "2026-10-22", DateLength::Short).unwrap(),
        "10/22/26"
    );
    assert_eq!(
        I18n::format_date(&Locale::en(), "yesterday", DateLength::Short).unwrap_err(),
        I18nError::InvalidDateTime("yesterday".into())
    );
}

#[test]
fn format_functions_fall_back_to_english_for_a_language_without_data() {
    let unknown = locale("tlh");
    for length in [DateLength::Short, DateLength::Medium, DateLength::Long] {
        assert_eq!(
            I18n::format_date(&unknown, "2026-10-22", length),
            I18n::format_date(&Locale::en(), "2026-10-22", length)
        );
    }
    assert_eq!(
        I18n::format_currency(&unknown, 1234.5, "USD").unwrap(),
        "$1,234.50"
    );
    assert_eq!(I18n::format_number(&unknown, 1234.5, None), "1,234.5");
}

#[test]
fn fluent_number_formats_grouping_fraction_digits_and_currency_in_the_bundle_language() {
    let source = "count = { $n } rows\nprice = { NUMBER($amount, maximumFractionDigits: 1) }\nplain = { NUMBER($n, useGrouping: \"false\") }\ntotal = { NUMBER($amount, style: \"currency\", currency: \"USD\") }\n";
    let catalog = Catalog::builder()
        .add_ftl("en", source)
        .and_then(|builder| builder.add_ftl("zh-CN", source))
        .and_then(|builder| builder.add_ftl("de", source))
        .expect("catalog")
        .build();
    let n = [("n", MessageArg::from(12345_i64))];
    let amount = [("amount", MessageArg::from(1234.56))];
    assert_eq!(
        catalog.message_with(&Locale::en(), "count", &n),
        "12,345 rows"
    );
    assert_eq!(
        catalog.message_with(&locale("de"), "count", &n),
        "12.345 rows"
    );
    assert_eq!(catalog.message_with(&Locale::en(), "plain", &n), "12345");
    assert_eq!(
        catalog.message_with(&Locale::en(), "price", &amount),
        "1,234.6"
    );
    assert_eq!(
        catalog.message_with(&Locale::en(), "total", &amount),
        "$1,234.56"
    );
    assert_eq!(catalog.message_with(&zh(), "total", &amount), "US$1,234.56");
    assert!(catalog.format_error_total().is_empty());
}

#[test]
fn fluent_datetime_formats_text_arguments_and_counts_other_arguments() {
    let source = "sent = Sent { DATETIME($at) }\nday = { DATETIME($at, dateStyle: \"long\") }\n";
    let catalog = Catalog::builder()
        .add_ftl("en", source)
        .and_then(|builder| builder.add_ftl("zh-CN", source))
        .expect("catalog")
        .build();
    let at = [("at", MessageArg::from("2026-10-22"))];
    assert_eq!(
        catalog.message_with(&Locale::en(), "sent", &at),
        "Sent Oct 22, 2026"
    );
    assert_eq!(
        catalog.message_with(&Locale::en(), "day", &at),
        "October 22, 2026"
    );
    assert_eq!(catalog.message_with(&zh(), "day", &at), "2026年10月22日");
    assert!(catalog.format_error_total().is_empty());
    let number = [("at", MessageArg::from(3.5))];
    let text = catalog.message_with(&Locale::en(), "sent", &number);
    assert!(text.starts_with("Sent "), "{text}");
    assert_eq!(catalog.format_error_total(), vec![(Locale::en(), 1)]);
}
