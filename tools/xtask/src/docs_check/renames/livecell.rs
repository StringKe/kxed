//! Livecell、SDUI 与 Fly 公开 API 的改名。

#[rustfmt::skip]
pub(super) const RENAMES: &[(&str, &str, &str)] = &[
    ("ListPage::new", "ListPage::make", "fly-page-make"),
    ("CreatePage::new", "CreatePage::make", "fly-page-make"),
    ("EditPage::new", "EditPage::make", "fly-page-make"),
    ("ViewPage::new", "ViewPage::make", "fly-page-make"),
    ("LivecellPlugin::catalog", "LivecellPlugin::with_catalog", "livecell-plugin-setters"),
    ("LivecellPlugin::object_store_uploads", "LivecellPlugin::with_object_store_uploads", "livecell-plugin-setters"),
    ("LivecellPlugin::endpoint", "LivecellPlugin::with_endpoint", "livecell-plugin-setters"),
    ("LivecellPlugin::layout", "LivecellPlugin::with_layout", "livecell-plugin-setters"),
    ("LivecellPlugin::notification_renderer", "LivecellPlugin::with_notification_renderer", "livecell-plugin-setters"),
    ("LivecellPlugin::topic_authorizer", "LivecellPlugin::with_topic_authorizer", "livecell-plugin-setters"),
    ("LivecellPlugin::upload_handler", "LivecellPlugin::with_upload_handler", "livecell-plugin-setters"),
    ("RecordError::denied", "RecordError::forbidden", "sdui-forbidden-names"),
    ("is_denied", "RecordError::is_forbidden", "sdui-forbidden-names"),
    ("denied_heading", "Table::forbidden_heading", "sdui-forbidden-names"),
    ("ListState::deny", "ListState::forbid", "sdui-forbidden-names"),
    ("ListState::denied", "ListState::forbidden", "sdui-forbidden-names"),
    ("TABLE_DENIED", "ElementKind::TABLE_FORBIDDEN", "sdui-forbidden-names"),
    ("kxed-table-denied", "kxed-table-forbidden", "sdui-forbidden-names"),
    ("kxed-list-denied", "kxed-list-forbidden", "sdui-forbidden-names"),
    ("sdui-table-denied", "sdui-table-forbidden", "sdui-forbidden-names"),
    ("sdui-list-denied", "sdui-list-forbidden", "sdui-forbidden-names"),
    ("LivecellPlugin::limits", "LivecellPlugin::with_limits", "livecell-plugin-with-limits"),
    ("data-level=\"error\"", "data-level=\"danger\"", "notification-level-danger"),
    ("level(\"error\")", "Notification::danger", "notification-level-danger"),
];
