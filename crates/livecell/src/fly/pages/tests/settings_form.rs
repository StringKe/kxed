//! 无 Tab 单配置表单页（类 `/portal-settings` 与顶部摘要+表单 `/campaign-settings`），
//! 覆盖读写权限区分、乐观锁冲突、上传上下文、异步下拉选项、字段错回显与脏态离开确认。

use super::admin_panel;
use crate::fly::pages::{PageBody, PageContract, PageState};
use crate::fly::parts::{FlyForm, FlyFormOutcome, FlyFormRender};
use crate::fly::{ResourceError, ResourceErrorKind};
use crate::sdui::{
    Infolist, LivecellRuntime, MountCtx, PageLanguage, PreEscaped, RouteSkeleton, Schema, Section,
    Select, SelectOption, TextEntry, TextInput, Toggle, Viewer, icons,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct PortalRecord {
    brand: String,
    locale: String,
    maintenance: bool,
    lock_version: i64,
}

#[derive(Clone)]
struct PortalStore {
    record: Arc<Mutex<PortalRecord>>,
    uploads_seen: Arc<Mutex<Vec<String>>>,
}

impl PortalStore {
    fn new() -> Self {
        Self {
            record: Arc::new(Mutex::new(PortalRecord {
                brand: "7play.game".to_owned(),
                locale: "en-IN".to_owned(),
                maintenance: false,
                lock_version: 1,
            })),
            uploads_seen: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn snapshot(&self) -> Value {
        let row = self.record.lock().unwrap();
        json!({
            "brand": row.brand,
            "locale": row.locale,
            "maintenance": row.maintenance,
            "lock_version": row.lock_version,
        })
    }

    fn bump_version_externally(&self) {
        let mut row = self.record.lock().unwrap();
        row.lock_version += 1;
        row.brand = "external-edit".to_owned();
    }

    fn save(&self, data: &Value) -> Result<Value, ResourceError> {
        let brand = data
            .get("brand")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if brand == "forbidden-brand" {
            return Err(ResourceError::validation("brand", "品牌名不可用"));
        }
        if brand == "taken-brand" {
            return Err(ResourceError::invalid("品牌没有保存")
                .with_field_errors([("brand", "品牌名已占用"), ("locale", "该语言缺少文案")]));
        }
        let version = data
            .get("lock_version")
            .and_then(Value::as_i64)
            .unwrap_or(-1);
        let mut row = self.record.lock().unwrap();
        if row.lock_version != version {
            return Err(ResourceError::version_conflict());
        }
        row.brand = brand;
        if let Some(locale) = data.get("locale").and_then(Value::as_str) {
            row.locale = locale.to_owned();
        }
        if let Some(m) = data.get("maintenance").and_then(Value::as_bool) {
            row.maintenance = m;
        }
        row.lock_version += 1;
        Ok(json!({
            "brand": row.brand,
            "locale": row.locale,
            "maintenance": row.maintenance,
            "lock_version": row.lock_version,
        }))
    }
}

struct PortalSettingsPage {
    store: PortalStore,
    form: FlyForm,
    can_write: bool,
}

impl PortalSettingsPage {
    fn new(store: PortalStore) -> Self {
        Self {
            store,
            form: FlyForm::new()
                .version_field("lock_version")
                .upload_page("portal-settings", Some("global".to_owned())),
            can_write: false,
        }
    }

    fn schema() -> Schema {
        let fields = Schema::new()
            .component(TextInput::make("brand").label("品牌名").required())
            .component(
                Select::make("locale")
                    .label("默认语言")
                    .options_async(|_| async {
                        Ok(vec![
                            SelectOption::new("en-IN", "英语（印度）"),
                            SelectOption::new("hi-IN", "印地语"),
                        ])
                    })
                    .required(),
            )
            .component(Toggle::make("maintenance").label("维护模式"));
        Schema::new().component(Section::make("品牌与外观").schema(fields))
    }
}

impl PageContract for PortalSettingsPage {
    fn route() -> &'static str {
        "portal-settings"
    }

    fn localized_label(_page: &impl PageLanguage) -> String {
        "品牌与外观".to_owned()
    }

    fn icon() -> Option<PreEscaped<String>> {
        Some(icons::globe())
    }

    fn description(_page: &impl PageLanguage) -> Option<String> {
        Some("全站共用品牌外观与语言配置".to_owned())
    }

    fn skeleton() -> Option<RouteSkeleton> {
        Some(RouteSkeleton::Form)
    }

    async fn allows(&self, viewer: &Viewer) -> Result<bool, ResourceError> {
        Ok(matches!(viewer.subject(), Some("admin" | "reader")))
    }

    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> Result<(), ResourceError> {
        self.can_write = ctx.viewer().subject() == Some("admin");
        let schema = Self::schema();
        let initial = self.store.snapshot();
        self.form.load(ctx, &schema, initial).await
    }

    async fn event(
        &mut self,
        event: crate::sdui::ComponentEvent,
        ctx: &mut crate::sdui::EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        if self.form.handle_event(&event, ctx).is_some() {
            return Ok(());
        }
        if self.form.is_submit_event(&event) {
            if !self.can_write {
                return Err(ResourceError::operation(ResourceErrorKind::Denied));
            }
            let schema = Self::schema();
            let store = self.store.clone();
            let outcome = self
                .form
                .submit_with(&schema, ctx, |data| async move { store.save(&data) })
                .await;
            if outcome == FlyFormOutcome::Saved {
                self.store
                    .uploads_seen
                    .lock()
                    .unwrap()
                    .push("saved".to_owned());
            }
        }
        Ok(())
    }

    fn schema_state(&self, state: &mut PageState) {
        state.form(&self.form);
    }

    fn render(&self, body: &mut PageBody<'_>) {
        let summary = Infolist::make(self.form.record().clone())
            .horizontal()
            .entry(TextEntry::make("brand").label("当前品牌"));
        body.infolist(summary).form(
            &self.form,
            Self::schema(),
            FlyFormRender::new().with_read_only(!self.can_write),
        );
    }

    fn clear_state(&mut self) {
        self.form.clear();
        self.can_write = false;
    }
}

#[tokio::test]
async fn settings_form_supports_rw_split_validation_dirty_optimistic_lock_and_async_options() {
    let runtime = LivecellRuntime::default();
    let store = PortalStore::new();
    let store_for_panel = store.clone();

    admin_panel()
        .defaults(crate::fly::panel::PanelDefaults::new().trim_text_inputs())
        .group("系统设置", move |panel| {
            let store = store_for_panel.clone();
            panel.fly_page(move || PortalSettingsPage::new(store.clone()))
        })
        .register(&runtime)
        .expect("register portal settings page");

    // 只读用户可进入但看不到保存按钮，直接调用保存返回拒权。
    let mut reader = runtime
        .test("/admin/portal-settings", Viewer::authenticated("reader"))
        .await
        .expect("mount reader");
    let reader_html = reader.html().to_owned();
    assert!(reader_html.contains("品牌与外观"), "{reader_html}");
    assert!(reader_html.contains("当前品牌"), "{reader_html}");
    assert!(reader_html.contains("英语（印度）"), "{reader_html}");
    assert!(!reader_html.contains("$resource.save"), "{reader_html}");
    assert!(!reader_html.contains("fly-cancel"), "{reader_html}");
    let denied = reader.call("$resource.save", []).await.unwrap();
    assert_eq!(denied.error.as_ref().unwrap().code, "component_forbidden");

    // 管理员可编辑：脏态、后端字段错误回显、保存成功与乐观锁冲突。
    let mut admin = runtime
        .test("/admin/portal-settings", Viewer::authenticated("admin"))
        .await
        .expect("mount admin");
    let initial_html = admin.html().to_owned();
    assert!(initial_html.contains("$resource.save"), "{initial_html}");
    assert!(
        initial_html.contains("data-livecell-confirm-leave=\"\""),
        "{initial_html}"
    );
    assert!(
        !initial_html.contains("data-kxed-unsaved"),
        "{initial_html}"
    );

    admin
        .set("field:brand", "forbidden-brand")
        .sync()
        .await
        .unwrap();
    assert!(
        admin.html().contains("data-kxed-unsaved"),
        "editing field must mark form unsaved: {}",
        admin.html()
    );

    admin.submit("$resource.save").await.unwrap();
    assert!(
        admin.html().contains("品牌名不可用"),
        "field error should render inline: {}",
        admin.html()
    );

    // 整页提示与多个字段错误同时出现。
    admin
        .set("field:brand", "taken-brand")
        .submit("$resource.save")
        .await
        .unwrap();
    for text in ["品牌没有保存", "品牌名已占用", "该语言缺少文案"] {
        assert!(admin.html().contains(text), "{text}: {}", admin.html());
    }

    // 改回合法值（带首尾空格，应自动 trim）并保存成功。
    admin
        .set("field:brand", "  NextBrand  ")
        .set("field:locale", "hi-IN")
        .submit("$resource.save")
        .await
        .unwrap();
    assert_eq!(store.record.lock().unwrap().brand, "NextBrand");
    assert_eq!(store.record.lock().unwrap().lock_version, 2);
    assert!(
        !admin.html().contains("data-kxed-unsaved"),
        "saved form must clear unsaved marker"
    );

    // 外部修改递增版本号后，再次保存命中乐观锁冲突。
    store.bump_version_externally();
    admin
        .set("field:brand", "StaleWrite")
        .submit("$resource.save")
        .await
        .unwrap();
    assert_eq!(store.record.lock().unwrap().brand, "external-edit");
    assert!(
        admin.html().contains("kxed-alert"),
        "version conflict should surface alert: {}",
        admin.html()
    );
}
