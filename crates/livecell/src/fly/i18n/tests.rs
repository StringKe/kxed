use super::*;
use crate::sdui::i18n::{Builtin, message_keys};
use crate::sdui::{Catalog, Language, Locale, RenderCtx};

/// 不带应用目录的页面语言：只取内置目录。
fn bare(tag: &str) -> Language {
    Language::parse(tag).unwrap()
}

/// 只装一种语言的目录：查不到的 key 没有英文可回退，必然计入 `miss_total`。
fn assert_covers(locale: &str, source: &str, keys: &[String]) {
    let catalog = Catalog::builder().add_ftl(locale, source).unwrap().build();
    let tag = Locale::parse(locale).unwrap();
    let missing: Vec<&String> = keys
        .iter()
        .filter(|key| catalog.message(&tag, key) == **key)
        .collect();
    assert!(missing.is_empty(), "{locale} lacks {missing:?}");
    assert!(catalog.miss_total().is_empty());
}

#[test]
fn every_english_message_has_a_simplified_chinese_and_hindi_translation() {
    let english = message_keys(EN_FTL);
    assert!(english.len() > 20, "{}", english.len());
    assert_covers("zh-CN", ZH_CN_FTL, &english);
    assert_covers("en", EN_FTL, &message_keys(ZH_CN_FTL));
    assert_covers("hi", HI_FTL, &english);
    assert_covers("en", EN_FTL, &message_keys(HI_FTL));
}

/// FLY-DESIGN 的确认标题句式「动词 + 这个 + 对象？」，不加「确定」「吗」；占位不写「请选择」这类无信息提示。
#[test]
fn confirmation_headings_and_placeholders_follow_the_design_wording() {
    let (en, zh) = (bare("en"), bare("zh-CN"));
    let keys = message_keys(EN_FTL);
    let confirmations: Vec<&String> = keys
        .iter()
        .filter(|key| text(&zh, key, &[]).ends_with('？'))
        .collect();
    assert!(confirmations.len() >= 5, "{confirmations:?}");
    for key in confirmations {
        let chinese = text(&zh, key, &[]);
        assert!(chinese.contains('这'), "{key}: {chinese}");
        for filler in ["确定", "吗", "让"] {
            assert!(!chinese.contains(filler), "{key}: {chinese}");
        }
        let english = text(&en, key, &[]);
        assert!(english.ends_with('?'), "{key}: {english}");
        assert!(!english.starts_with("Are you sure"), "{key}: {english}");
    }
    for key in keys.iter().filter(|key| key.ends_with("-placeholder")) {
        let chinese = text(&zh, key, &[]);
        assert!(!chinese.starts_with('请'), "{key}: {chinese}");
        let english = text(&en, key, &[]);
        assert!(!english.starts_with("Choose"), "{key}: {english}");
    }
    assert_eq!(text(&zh, "fly-users-enable-heading", &[]), "启用这个用户？");
    assert_eq!(
        text(&en, "fly-users-enable-heading", &[]),
        "Enable this user?"
    );
}

#[test]
fn notifications_follow_the_mounted_locale() {
    let zh = Locale::parse("zh-CN").unwrap();
    let args = [("resource", MessageArg::from("订单"))];
    assert_eq!(text(&bare("zh-CN"), "fly-deleted", &args), "已删除订单");
    let args = [("resource", MessageArg::from("Order"))];
    assert_eq!(text(&bare("en"), "fly-deleted", &args), "Order deleted");
    let fr = Locale::parse("fr").unwrap();
    assert_eq!(text(&bare("fr"), "fly-deleted", &args), "Order deleted");

    let app = catalog_builder()
        .unwrap()
        .override_sources(&[("fr", "fly-deleted = { $resource } supprimé")])
        .unwrap()
        .build();
    let french = RenderCtx::new("p", 0).with_locale(&fr, Some(&app));
    assert_eq!(text(&french, "fly-deleted", &args), "Order supprimé");
    let chinese = RenderCtx::new("p", 0).with_locale(&zh, Some(&app));
    assert_eq!(text(&chinese, "fly-saved", &args), "已保存 Order");
}

#[test]
fn chinese_record_trail_puts_a_space_between_the_actor_and_the_verb() {
    let zh = bare("zh-CN");
    for (key, verb) in [
        ("fly-record-trail-created", "创建于"),
        ("fly-record-trail-updated", "更新于"),
        ("fly-record-trail-deleted", "删除于"),
    ] {
        for (kind, actor) in [("system", "系统"), ("person", "小王")] {
            let args = [
                ("actor", MessageArg::from(kind)),
                ("name", MessageArg::from("小王")),
                ("at", MessageArg::from("12-23")),
            ];
            assert_eq!(text(&zh, key, &args), format!("{actor} {verb} 12-23"));
        }
    }
}

#[test]
fn account_errors_have_a_translated_message_matching_their_english_display() {
    use crate::fly::account::AccountError;
    let (en, zh) = (bare("en"), bare("zh-CN"));
    for error in [
        AccountError::InvalidCredentials,
        AccountError::SignedOut,
        AccountError::ChallengeInvalid,
        AccountError::Denied,
        AccountError::NotFound,
        AccountError::NotMember,
        AccountError::LastManager,
        AccountError::CsrfRejected,
        AccountError::Conflict,
        AccountError::UsernameTaken,
        AccountError::PasswordRejected,
        AccountError::InvalidName,
        AccountError::RateLimited,
        AccountError::Unavailable,
        AccountError::Referenced,
        AccountError::WrongDatabase,
    ] {
        assert_eq!(text(&en, error.message_key(), &[]), error.to_string());
        let translated = text(&zh, error.message_key(), &[]);
        assert_ne!(translated, error.to_string());
        assert_ne!(translated, error.message_key());
    }
    let limit = crate::fly::account::MAX_ACCOUNT_NAME_CHARS.to_string();
    let invalid_name = AccountError::InvalidName;
    assert!(invalid_name.to_string().contains(&limit));
    assert!(text(&zh, invalid_name.message_key(), &[]).contains(&limit));

    use crate::fly::account::ApiTokenError;
    for error in [
        ApiTokenError::ImpersonationForbidden,
        ApiTokenError::InvalidName,
        ApiTokenError::InvalidAbilities,
        ApiTokenError::InvalidExpiry,
        ApiTokenError::NotFound,
        ApiTokenError::SignedOut,
        ApiTokenError::Denied,
        ApiTokenError::LimitReached,
        ApiTokenError::Unavailable,
    ] {
        assert_eq!(text(&en, error.message_key(), &[]), error.to_string());
        let translated = text(&zh, error.message_key(), &[]);
        assert_ne!(translated, error.to_string());
        assert_ne!(translated, error.message_key());
    }
}

#[test]
fn built_in_resource_errors_keep_english_text_and_resolve_per_locale() {
    use crate::fly::{ResourceAccess, ResourceError, ResourceErrorKind, ResourceOperation};
    use crate::sdui::table::RecordError;
    let zh = bare("zh-CN");
    let denied = ResourceAccess::none()
        .require(ResourceOperation::View)
        .unwrap_err();
    assert_eq!(denied.kind(), ResourceErrorKind::Denied);
    assert_eq!(
        denied.message(),
        "You do not have permission to view or change these records; ask your administrator for access"
    );
    assert_eq!(
        denied.builtin_message().map(|message| message.key()),
        Some("fly-operation-denied")
    );
    assert_eq!(
        denied.localized_message(&zh),
        "你没有查看或修改这类记录的权限，如需访问请联系管理员"
    );
    assert_eq!(denied.localized_message(&bare("en")), denied.message());

    let record = RecordError::from(denied.clone());
    assert!(record.is_forbidden());
    assert_eq!(record.message(), denied.message());
    let back = ResourceError::from(record);
    assert_eq!(
        back.builtin_message().map(|message| message.key()),
        Some("fly-operation-denied")
    );

    let custom = ResourceError::denied("Only owners may edit");
    assert_eq!(custom.builtin_message().map(|message| message.key()), None);
    assert_eq!(custom.localized_message(&zh), "Only owners may edit");
    assert_eq!(RecordError::from(custom).builtin_message(), None);
}

/// 应用目录里的失败文案：service 不知道页面语言，错误带着目录条目到页面再按 locale 解析，经表格错误往返也不丢。
#[test]
fn application_errors_with_a_catalog_message_resolve_per_locale() {
    use crate::fly::{ResourceError, ResourceErrorKind};
    use crate::sdui::i18n::BuiltinMessage;
    use crate::sdui::table::RecordError;
    static ORDERS: OnceLock<Builtin> = OnceLock::new();
    let orders = ORDERS.get_or_init(|| {
        Builtin::new(&[
            ("en", "order-missing = Order not found"),
            ("zh-CN", "order-missing = 订单不存在"),
        ])
        .unwrap()
    });
    let zh = bare("zh-CN");
    let missing = BuiltinMessage::new(orders, "order-missing");
    let error = ResourceError::translated(ResourceErrorKind::NotFound, missing);
    assert_eq!(error.message(), "Order not found");
    assert_eq!(
        error.builtin_message().map(|message| message.key()),
        Some("order-missing")
    );
    assert_eq!(error.localized_message(&zh), "订单不存在");
    assert_eq!(error.localized_message(&bare("fr")), "Order not found");
    let built = ResourceError::not_found("Order not found").with_builtin_message(missing);
    assert_eq!(built, error);
    let record = RecordError::from(error);
    assert_eq!(record.localized_message(&zh), "订单不存在");
    let back = ResourceError::from(record);
    assert_eq!(back.localized_message(&zh), "订单不存在");
    let page = crate::sdui::ClosureCtx::empty()
        .with_page_language(RenderCtx::new("p", 0).with_locale(zh.locale(), None));
    assert_eq!(back.localized_message(&page), "订单不存在");
}

#[test]
fn generic_operation_errors_keep_their_kind_and_translate() {
    use crate::fly::{ResourceError, ResourceErrorKind};
    let zh = bare("zh-CN");
    for kind in [
        ResourceErrorKind::NotFound,
        ResourceErrorKind::Denied,
        ResourceErrorKind::Invalid,
        ResourceErrorKind::Conflict,
        ResourceErrorKind::Unconfirmed,
        ResourceErrorKind::Failed,
    ] {
        let error = ResourceError::operation(kind);
        let key = error
            .builtin_message()
            .map(|message| message.key())
            .unwrap();
        assert_eq!(error.kind(), kind);
        assert_eq!(error.message(), text(&bare("en"), key, &[]));
        let translated = error.localized_message(&zh);
        assert_ne!(translated, key, "{kind:?}");
        assert_ne!(translated, error.message(), "{kind:?}");
    }
    let unconfirmed = ResourceError::operation(ResourceErrorKind::Unconfirmed);
    assert_eq!(
        unconfirmed.localized_message(&zh),
        "操作可能已经生效，请先核对结果再决定是否重试"
    );
}

/// 关联失败会显示给运营人员，文案用「上级记录」「租户」这类业务说法，不出现服务内部的 scope 与 owner。
#[test]
fn relation_errors_use_business_wording() {
    let (en, zh) = (bare("en"), bare("zh-CN"));
    for key in [
        "fly-error-owner-not-found",
        "fly-error-owned-elsewhere",
        "fly-error-relation-scope",
        "fly-error-relation-not-nullable",
        "fly-error-relation-owner-fixed",
    ] {
        let chinese = text(&zh, key, &[]);
        assert_ne!(chinese, key);
        for internal in ["数据范围", "所属记录", "所属关系"] {
            assert!(!chinese.contains(internal), "{key}: {chinese}");
        }
        let english = text(&en, key, &[]).to_lowercase();
        for internal in ["scope", "owner"] {
            assert!(!english.contains(internal), "{key}: {english}");
        }
    }
    assert_eq!(
        text(&zh, "fly-error-owned-elsewhere", &[]),
        "这条记录已挂在另一条上级记录下，请先在原上级记录里移除它"
    );
}

#[test]
fn the_seeded_builder_carries_sdui_and_fly_messages() {
    let catalog = catalog_builder().unwrap().build();
    let zh = Locale::parse("zh-CN").unwrap();
    assert_eq!(catalog.message(&zh, "fly-save"), "保存");
    assert_eq!(catalog.message(&zh, "sdui-search"), "搜索");
}

/// 应用为 zh-CN 写的 `fly-*` 条目替换内置中文，英文页面与没写的项仍取内置文案。
#[test]
fn an_application_entry_overrides_a_built_in_fly_message() {
    let app = catalog_builder()
        .unwrap()
        .override_sources(&[("zh-CN", "fly-save = 提交")])
        .unwrap()
        .build();
    let zh = Locale::parse("zh-CN").unwrap();
    let page = RenderCtx::new("p", 0).with_locale(&zh, Some(&app));
    assert_eq!(text(&page, "fly-save", &[]), "提交");
    assert_eq!(text(&page, "fly-cancel", &[]), "取消");
    let en = Locale::en();
    let english = RenderCtx::new("p", 0).with_locale(&en, Some(&app));
    assert_eq!(text(&english, "fly-save", &[]), "Save");
}

/// 页面上这些文案都经 `i18n::text` 或 `builtin().text` 查目录，应用用同名 key 即可改叫法。
#[test]
fn application_entries_override_the_wording_apps_most_often_rename() {
    let app = catalog_builder()
        .unwrap()
        .override_sources(&[(
            "zh-CN",
            "fly-create-heading = 添加{ $resource }\n\
             fly-api-tokens-abilities-optional-hint = 不勾选则无任何权限\n\
             fly-account-back-to-panel = 回到工作台\n\
             fly-users-reset-password = 修改密码\n\
             fly-operation-denied = 你没有这项权限",
        )])
        .unwrap()
        .build();
    let zh = Locale::parse("zh-CN").unwrap();
    let page = RenderCtx::new("p", 0).with_locale(&zh, Some(&app));
    let resource = [("resource", MessageArg::from("订单"))];
    assert_eq!(text(&page, "fly-create-heading", &resource), "添加订单");
    for (key, expected) in [
        (
            "fly-api-tokens-abilities-optional-hint",
            "不勾选则无任何权限",
        ),
        ("fly-account-back-to-panel", "回到工作台"),
        ("fly-users-reset-password", "修改密码"),
        ("fly-operation-denied", "你没有这项权限"),
    ] {
        assert_eq!(text(&page, key, &[]), expected, "{key}");
        assert_eq!(builtin().text(&page, key), expected, "{key}");
    }
    assert_eq!(
        text(&bare("zh-CN"), "fly-create-heading", &resource),
        "新建订单"
    );
}
