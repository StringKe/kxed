use super::{locale, sample, EN};
use crate::{Catalog, I18n, I18nError, Locale, MessageArg};

#[test]
fn missing_keys_fall_back_to_the_default_locale_then_to_the_key() {
    let i18n = sample();
    let zh = locale("zh-CN");
    assert_eq!(i18n.t(&zh, "hello"), "你好");
    let count = [("count", MessageArg::from(3_i64))];
    assert_eq!(i18n.t_with(&zh, "items", &count), "3 items");
    let one = [("count", MessageArg::from(1_i64))];
    assert_eq!(i18n.t_with(&Locale::en(), "items", &one), "One item");
    assert!(
        i18n.catalog().miss_total().is_empty(),
        "a fallback that finds the key is not a missing key"
    );
    assert_eq!(i18n.t(&zh, "absent"), "absent");
    assert_eq!(i18n.t(&zh, "absent.too"), "absent.too");
    assert_eq!(i18n.t(&Locale::en(), "absent"), "absent");
    assert_eq!(
        i18n.catalog().miss_total(),
        vec![(Locale::en(), 1), (zh, 2)]
    );
}

/// 默认语言不是 `en` 时先回退到默认语言，默认语言也没有的 key 再查 `en`。
#[test]
fn the_fallback_chain_is_the_default_locale_and_then_english() {
    let catalog = Catalog::builder()
        .add_ftl("en", "hello = Hello\nonly-en = English only")
        .and_then(|builder| builder.add_ftl("zh-CN", "hello = 你好\nonly-zh = 只有中文"))
        .and_then(|builder| builder.add_ftl("fr", "bonjour = Bonjour"))
        .expect("catalog")
        .build();
    assert_eq!(catalog.fallback(), &Locale::en());
    let (zh, fr) = (locale("zh-CN"), locale("fr"));
    let supported = vec![zh.clone(), Locale::en(), fr.clone()];
    let i18n = I18n::new(catalog, zh.clone(), supported).expect("i18n");
    assert_eq!(i18n.catalog().fallback(), &zh);
    assert_eq!(i18n.t(&fr, "hello"), "你好");
    assert_eq!(i18n.t(&fr, "only-zh"), "只有中文");
    assert_eq!(i18n.t(&fr, "only-en"), "English only");
    assert_eq!(i18n.t(&fr, "bonjour"), "Bonjour");
    assert!(i18n.catalog().miss_total().is_empty());
}

/// 没有装进 `I18n` 的目录回退到 `en`：组件库内置目录与测试直接用 `Catalog` 时是这条规则。
#[test]
fn a_standalone_catalog_falls_back_to_english() {
    let catalog = Catalog::builder()
        .add_ftl("en", EN)
        .and_then(|builder| builder.add_ftl("zh-CN", "hello = 你好"))
        .expect("catalog")
        .build();
    let zh = locale("zh-CN");
    assert_eq!(catalog.message(&zh, "hello"), "你好");
    assert_eq!(catalog.message(&zh, "farewell"), "Bye");
    assert_eq!(catalog.message(&locale("fr"), "farewell"), "Bye");
    assert_eq!(catalog.message(&zh, "nowhere"), "nowhere");
    assert_eq!(catalog.miss_total(), vec![(zh, 1)]);
    assert!(Catalog::empty().is_empty());
    assert_eq!(Catalog::empty().message(&Locale::en(), "key"), "key");
}

#[test]
fn a_catalog_with_a_syntax_error_a_duplicate_or_a_bad_tag_fails_closed() {
    assert!(matches!(
        Catalog::builder().add_ftl("en", "hello = {"),
        Err(I18nError::Syntax { .. })
    ));
    let duplicate = Catalog::builder()
        .add_ftl("en", "hello = A")
        .and_then(|builder| builder.add_ftl("en", "hello = B"));
    assert!(matches!(duplicate, Err(I18nError::Duplicate { .. })));
    assert!(matches!(
        Catalog::builder().add_ftl("not a tag!", "hello = Hi"),
        Err(I18nError::InvalidLocale(_))
    ));
}

#[test]
fn override_sources_replace_seeded_keys_and_keep_the_rest() {
    let catalog = Catalog::builder()
        .add_ftl("en", "hello = A\nbye = Bye")
        .and_then(|builder| {
            builder.override_sources(&[("en", "hello = B"), ("fr", "hello = Salut")])
        })
        .unwrap()
        .build();
    let en = Locale::en();
    assert_eq!(catalog.message(&en, "hello"), "B");
    assert_eq!(catalog.message(&en, "bye"), "Bye");
    assert_eq!(catalog.message(&locale("fr"), "hello"), "Salut");
    assert!(matches!(
        Catalog::builder().override_sources(&[("en", "hello = {")]),
        Err(I18nError::Syntax { .. })
    ));
}

#[test]
fn several_sources_for_one_locale_merge_and_number_arguments_select_plurals() {
    let catalog = Catalog::builder()
        .add_ftl("en", "hello = Hello")
        .and_then(|builder| builder.add_ftl("en", EN.replace("hello = Hello\n", "")))
        .expect("catalog")
        .build();
    assert_eq!(catalog.locales(), [Locale::en()]);
    assert_eq!(catalog.message(&Locale::en(), "hello"), "Hello");
    let items = |count: f64| {
        catalog.message_with(
            &Locale::en(),
            "items",
            &[("count", MessageArg::from(count))],
        )
    };
    assert_eq!(items(1.0), "One item");
    assert_eq!(items(2.5), "2.5 items");
    let text = [("count", MessageArg::from("many"))];
    assert_eq!(
        catalog.message_with(&Locale::en(), "items", &text),
        "many items"
    );
}

/// 可选 key 查不到时交回调用方自己的文案，不能算进缺 key 指标。
#[test]
fn get_follows_the_fallback_chain_without_counting_missing_keys() {
    let i18n = sample();
    let zh = locale("zh-CN");
    assert_eq!(i18n.get(&zh, "hello", &[]).as_deref(), Some("你好"));
    let count = [("count", MessageArg::from(2_i64))];
    assert_eq!(i18n.get(&zh, "items", &count).as_deref(), Some("2 items"));
    assert_eq!(i18n.get(&zh, "absent", &[]), None);
    assert_eq!(i18n.catalog().get(&Locale::en(), "absent", &[]), None);
    assert!(i18n.catalog().miss_total().is_empty());
}

/// 多层目录按语言交错查找时，上一层的回退语言不能抢在下一层的请求语言之前。
#[test]
fn get_exact_checks_only_the_requested_locale() {
    let i18n = sample();
    let zh = locale("zh-CN");
    let count = [("count", MessageArg::from(2_i64))];
    assert_eq!(
        i18n.catalog().get_exact(&zh, "hello", &[]).as_deref(),
        Some("你好")
    );
    assert_eq!(i18n.catalog().get_exact(&zh, "items", &count), None);
    assert_eq!(
        i18n.catalog()
            .get_exact(&Locale::en(), "items", &count)
            .as_deref(),
        Some("2 items")
    );
    assert!(i18n.catalog().miss_total().is_empty());
}

/// 少传的参数渲染成 Fluent 占位符，而不是空串或 panic，漏传在页面上一眼可见，并按定义文案的 locale 计入格式化出错次数。
#[test]
fn a_missing_argument_renders_its_placeholder_and_is_counted() {
    let catalog = Catalog::builder()
        .add_ftl("en", "welcome = Welcome to { $room }, { $name }")
        .expect("catalog")
        .build();
    let partial = [("room", MessageArg::from("lobby"))];
    assert_eq!(
        catalog.message_with(&Locale::en(), "welcome", &partial),
        "Welcome to lobby, {$name}"
    );
    assert!(catalog.miss_total().is_empty());
    assert_eq!(catalog.format_error_total(), vec![(Locale::en(), 1)]);
    let full = [
        ("room", MessageArg::from("lobby")),
        ("name", MessageArg::from("Ada")),
    ];
    assert_eq!(
        catalog.message_with(&locale("zh-CN"), "welcome", &full),
        "Welcome to lobby, Ada"
    );
    catalog.message_with(&locale("zh-CN"), "welcome", &partial);
    assert_eq!(catalog.format_error_total(), vec![(Locale::en(), 2)]);
}

/// Fluent 内建的 `NUMBER` 可用：`type: "ordinal"` 按序数复数选变体，`minimumFractionDigits` 补齐小数位。
#[test]
fn the_builtin_number_function_selects_ordinals_and_pads_fraction_digits() {
    let catalog = Catalog::builder()
        .add_ftl(
            "en",
            "rank = { NUMBER($n, type: \"ordinal\") ->\n    [one] { $n }st\n    [two] { $n }nd\n    [few] { $n }rd\n   *[other] { $n }th\n}\nprice = Total { NUMBER($amount, minimumFractionDigits: 2) }",
        )
        .expect("catalog")
        .build();
    for (n, text) in [
        (1_i64, "1st"),
        (2, "2nd"),
        (3, "3rd"),
        (4, "4th"),
        (11, "11th"),
        (22, "22nd"),
    ] {
        let args = [("n", MessageArg::from(n))];
        assert_eq!(catalog.message_with(&Locale::en(), "rank", &args), text);
    }
    let amount = [("amount", MessageArg::from(3.5))];
    assert_eq!(
        catalog.message_with(&Locale::en(), "price", &amount),
        "Total 3.50"
    );
    assert!(catalog.format_error_total().is_empty());
    assert!(catalog.miss_total().is_empty());
}

/// `NUMBER` 只接受数字参数：文本参数即使写成数字也得到占位或默认变体，并计入格式化出错次数，同一次格式化只计一次。
#[test]
fn number_with_a_text_argument_renders_a_placeholder_and_is_counted() {
    let catalog = Catalog::builder()
        .add_ftl(
            "en",
            "plain = { NUMBER($count) } items\nplural = { NUMBER($count) ->\n    [one] one item\n   *[other] many items\n}",
        )
        .expect("catalog")
        .build();
    let text = [("count", MessageArg::from("1"))];
    assert_eq!(
        catalog.message_with(&Locale::en(), "plain", &text),
        "NUMBER() items"
    );
    assert_eq!(catalog.format_error_total(), vec![(Locale::en(), 1)]);
    assert_eq!(
        catalog.message_with(&Locale::en(), "plural", &text),
        "many items"
    );
    assert_eq!(catalog.format_error_total(), vec![(Locale::en(), 2)]);
    let number = [("count", MessageArg::from(1.0))];
    assert_eq!(
        catalog.message_with(&Locale::en(), "plural", &number),
        "one item"
    );
    assert_eq!(catalog.format_error_total(), vec![(Locale::en(), 2)]);
}

/// 目录没有注册的函数，FTL 里写了只得到占位文本与一次计数，不 panic。
#[test]
fn an_unregistered_function_is_counted_without_panicking() {
    let catalog = Catalog::builder()
        .add_ftl("en", "when = Sent { RELATIVETIME($at) }")
        .expect("catalog")
        .build();
    let at = [("at", MessageArg::from(3.5))];
    let text = catalog.message_with(&Locale::en(), "when", &at);
    assert!(text.starts_with("Sent "), "{text}");
    assert_eq!(catalog.format_error_total(), vec![(Locale::en(), 1)]);
    assert!(catalog.miss_total().is_empty());
}

/// 同一 key 在一个 locale 的两份文件里各定义一次也是重复，构建失败；不同 locale 各有一份不冲突。
#[test]
fn a_key_defined_in_two_files_of_one_locale_fails_but_two_locales_do_not_conflict() {
    let across_files = Catalog::builder()
        .add_ftl("zh-CN", "hello = 你好")
        .and_then(|builder| builder.add_ftl("zh-CN", "farewell = 再见\nhello = 您好"));
    match across_files {
        Err(I18nError::Duplicate { locale, errors }) => {
            assert_eq!(locale, "zh-CN");
            assert!(errors.contains("hello"), "{errors}");
        }
        other => panic!("expected a duplicate error, got {:?}", other.err()),
    }
    let per_locale = Catalog::builder()
        .add_ftl("en", "hello = Hello")
        .and_then(|builder| builder.add_ftl("zh-CN", "hello = 你好"))
        .expect("one definition per locale")
        .build();
    assert_eq!(per_locale.message(&locale("zh-CN"), "hello"), "你好");
}

#[test]
fn t_for_and_t_for_with_resolve_locale_tags_and_fall_back_safely() {
    let i18n = sample();
    assert_eq!(i18n.t_for("zh-CN", "hello"), "你好");
    assert_eq!(i18n.t_for("zh-cn", "hello"), "你好");
    assert_eq!(i18n.t_for("zh", "hello"), "你好");
    assert_eq!(i18n.t_for("fr", "hello"), "Hello");
    assert_eq!(i18n.t_for("not a valid tag!", "hello"), "Hello");
    assert_eq!(i18n.t_for("", "hello"), "Hello");

    let args = [("count", MessageArg::from(3_i64))];
    assert_eq!(i18n.t_for_with("zh-CN", "items", &args), "3 items");
    let one = [("count", MessageArg::from(1_i64))];
    assert_eq!(i18n.t_for_with("en", "items", &one), "One item");
    assert_eq!(i18n.t_for_with("invalid!!!", "items", &one), "One item");
    assert!(i18n.catalog().miss_total().is_empty());
}
