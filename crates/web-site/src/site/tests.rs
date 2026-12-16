use super::*;

#[test]
fn merges_host_and_path_site_policies_predictably() {
    let host = SitePolicy::new()
        .with_session_cookie(SiteSessionCookieOverride::partitioned_iframe())
        .with_frame_ancestors(["https://web.telegram.org"])
        .with_csrf(SiteCsrfPolicy::SynchronizerToken);
    let path = SitePolicy::new()
        .with_stateless_session()
        .with_frame_ancestors(["https://analytics.example.com"]);

    let merged = host.merge_overlay(&path);
    assert!(merged.session.is_stateless());
    assert_eq!(merged.security.csrf, SiteCsrfPolicy::SynchronizerToken);
    assert_eq!(
        merged.security.extra_frame_ancestors,
        vec![
            "https://web.telegram.org".to_owned(),
            "https://analytics.example.com".to_owned(),
        ]
    );
}

#[test]
fn merges_template_and_locale_catalog_across_host_and_path_overlays() {
    let host = SitePolicy::new()
        .with_template_namespace("brand-a")
        .with_error_pages_dir("/brand-a/errors/")
        .with_locale("zh-CN", ["zh-CN", "en"])
        .with_locale_catalog("brand-a");
    assert!(!host.is_default());
    assert!(!host.template.is_empty());

    let path = SitePolicy::new()
        .with_error_pages_dir("docs/errors")
        .with_locale("en", ["en"]);

    let merged = host.merge_overlay(&path);
    assert_eq!(merged.template.namespace.as_deref(), Some("brand-a"));
    assert_eq!(merged.template.error_pages.as_deref(), Some("docs/errors"));
    assert_eq!(merged.locale.catalog.as_deref(), Some("brand-a"));
    assert_eq!(merged.locale.default_locale.as_deref(), Some("en"));
    assert_eq!(merged.locale.supported_locales, vec!["en".to_owned()]);

    let override_all = SitePolicy::new()
        .with_template_namespace("brand-b")
        .with_locale_catalog("brand-b");
    let replaced = merged.merge_overlay(&override_all);
    assert_eq!(replaced.template.namespace.as_deref(), Some("brand-b"));
    assert_eq!(
        replaced.template.error_pages.as_deref(),
        Some("docs/errors")
    );
    assert_eq!(replaced.locale.catalog.as_deref(), Some("brand-b"));
    assert!(SitePolicy::new().is_default());
}

#[test]
fn merges_max_body_bytes_and_ignores_zero() {
    let zero = SitePolicy::new().with_max_body_bytes(0);
    assert!(zero.is_default());
    assert_eq!(zero.security.max_body_bytes, None);

    let host = SitePolicy::new().with_max_body_bytes(16 * 1024 * 1024);
    assert!(!host.is_default());
    assert_eq!(host.security.max_body_bytes, Some(16 * 1024 * 1024));

    let inherited = host.merge_overlay(&SitePolicy::new().with_stateless_session());
    assert_eq!(inherited.security.max_body_bytes, Some(16 * 1024 * 1024));

    let overridden = host.merge_overlay(&SitePolicy::new().with_max_body_bytes(64 * 1024 * 1024));
    assert_eq!(overridden.security.max_body_bytes, Some(64 * 1024 * 1024));
}

#[test]
fn merges_site_auth_policy_with_explicit_overlay_precedence() {
    let required = SitePolicy::new().with_auth(SiteAuthPolicy::Required);
    assert!(!required.is_default());
    assert_eq!(required.auth, SiteAuthPolicy::Required);

    let inherited = required.merge_overlay(&SitePolicy::new().with_stateless_session());
    assert_eq!(inherited.auth, SiteAuthPolicy::Required);

    let anon_sub = required.merge_overlay(&SitePolicy::new().with_auth(SiteAuthPolicy::Anonymous));
    assert_eq!(anon_sub.auth, SiteAuthPolicy::Anonymous);

    let passthrough = SitePolicy::new().with_auth(SiteAuthPolicy::Passthrough);
    let tightened =
        passthrough.merge_overlay(&SitePolicy::new().with_auth(SiteAuthPolicy::Required));
    assert_eq!(tightened.auth, SiteAuthPolicy::Required);
}
