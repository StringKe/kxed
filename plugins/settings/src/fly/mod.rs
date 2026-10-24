//! Fly 设置页：一个设置组一页，按 `SettingsGroup::FIELDS` 渲染表单，以读到的版本保存。只对 `Operators` 登记的运维开放，
//! 判定与 Fly 运维页相同：当前租户是 `Operators::tenant`，且 `role_of` 给出的角色属于 `Operators::roles`。

mod form;

use crate::{AppCtxSettings, SettingsGroup};
use kxed_core::AppCtx;
use kxed_livecell_fly::account::{Operators, OperatorsError};
use kxed_livecell_fly::sdui::elements::{HtmlDiv, ToHtml};
use kxed_livecell_fly::sdui::i18n::Builtin;
use kxed_livecell_fly::sdui::{
    render_form, Alert, Button, Color, ComponentEvent, ComponentFuture, ComponentOperation,
    Dehydrator, EventCtx, FormState, Html, Language, Link, LiveComponent, LiveError, LiveResult,
    MountCtx, PageLanguage, RenderCtx, ResourcePage, Schema, SchemaRender, Style, Validator,
    Viewer,
};
use kxed_livecell_fly::ResourceError;
use serde_json::Value;
use std::future::Future;
use std::marker::PhantomData;
use std::sync::{Arc, OnceLock};

const SAVE: &str = "$settings.save";
const SOURCES: &[(&str, &str)] = &[
    ("en", include_str!("en.ftl")),
    ("zh-CN", include_str!("zh-CN.ftl")),
];
const VERSION_CONFLICT: &str = "settings_version_conflict";
const INDETERMINATE: &str = "settings_indeterminate";
/// field store 里的基准版本：随 store 快照跨进程重挂，重挂后的保存仍以浏览器开始编辑时读到的版本为条件。
const BASE_VERSION: &str = "_settings_version";

type RoleOf = Arc<
    dyn Fn(Viewer) -> ComponentFuture<'static, Result<Option<String>, ResourceError>> + Send + Sync,
>;

fn messages() -> &'static Builtin {
    static MESSAGES: OnceLock<Builtin> = OnceLock::new();
    MESSAGES.get_or_init(|| Builtin::new(SOURCES).expect("settings page catalogs parse"))
}

fn text(page: &impl PageLanguage, key: &str) -> String {
    messages().text(page, key)
}

/// 设置组标题：有 `LABEL_KEY` 时按页面语言取应用目录文案。
fn group_label<T: SettingsGroup>(page: &impl PageLanguage) -> String {
    form::text(T::LABEL_KEY, T::LABEL)
        .resolve(page)
        .into_owned()
}

struct Shared {
    app: AppCtx,
    operators: Operators,
    role_of: RoleOf,
}

impl Shared {
    async fn is_operator(&self, viewer: &Viewer) -> Result<bool, ResourceError> {
        let operators = &self.operators;
        if viewer.tenant() != Some(operators.tenant.as_str()) || viewer.subject().is_none() {
            return Ok(false);
        }
        let role = (self.role_of)(viewer.clone()).await?;
        Ok(role.is_some_and(|role| operators.roles.contains(&role)))
    }
}

/// 设置组 `T` 的编辑页，用 `Panel::authorized_page(path, T::LABEL, move || page.clone(), move |viewer| gate.allows(viewer))` 注册，
/// `gate` 是同一页的克隆；克隆得到的是一张没有状态的新页。
pub struct SettingsPage<T: SettingsGroup> {
    shared: Arc<Shared>,
    form: FormState,
    loaded: Value,
    version: i64,
    location: String,
    error: Option<String>,
    conflict: bool,
    /// `title` 与 `heading` 没有 ctx，按 mount 存下的页面语言取标题。
    language: Language,
    group: PhantomData<fn() -> T>,
}

impl<T: SettingsGroup> SettingsPage<T> {
    /// `app` 是应用的 `AppCtx`（plugin 的 start 里写 `AppCtx::new(ctx.app_state())`）；`operators` 的 `roles` 为空或名字不合账户名规则时
    /// 返回 [`OperatorsError`]，`role_of` 给出 viewer 在当前租户里的角色，与 `QueuesResource::new` 相同。
    pub fn new<F, Fut>(
        app: AppCtx,
        operators: Operators,
        role_of: F,
    ) -> Result<Self, OperatorsError>
    where
        F: Fn(Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Option<String>, ResourceError>> + Send + 'static,
    {
        operators.check(&[])?;
        let role_of: RoleOf = Arc::new(move |viewer| Box::pin(role_of(viewer)));
        Ok(Self::fresh(Arc::new(Shared {
            app,
            operators,
            role_of,
        })))
    }

    fn fresh(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            form: FormState::new(),
            loaded: Value::Null,
            version: 0,
            location: String::new(),
            error: None,
            conflict: false,
            language: Language::default(),
            group: PhantomData,
        }
    }

    /// 交给 `Panel::authorized_page` 的导航判定：只对运维显示条目，角色读不出时是 `Err`，与打开页面时的 503 同一结论。
    /// 隐藏条目不替代页面自己的拒绝，非运维直接打开地址仍是 403。
    pub fn allows(
        &self,
        viewer: Viewer,
    ) -> impl Future<Output = Result<bool, String>> + Send + 'static {
        let shared = self.shared.clone();
        async move {
            shared
                .is_operator(&viewer)
                .await
                .map_err(|_| "the operator role could not be read".to_owned())
        }
    }

    /// 写入前一律重读角色，不复用 mount 时的结论。
    async fn allowed(&self, viewer: &Viewer) -> Result<bool, LiveError> {
        self.shared
            .is_operator(viewer)
            .await
            .map_err(|_| LiveError::unavailable("the operator role could not be read"))
    }

    async fn load(&mut self) -> Result<(), LiveError> {
        let (value, version) = self
            .shared
            .app
            .settings::<T>()
            .await
            .map_err(LiveError::unavailable)?;
        self.loaded = serde_json::to_value(&value).map_err(LiveError::unavailable)?;
        self.version = version;
        self.form.fill(self.loaded.clone());
        Ok(())
    }

    /// 浏览器开始编辑时的版本：store 里有就取它，没有客户端写入时就是本次 mount 读到的版本。
    fn base_version(&self, ctx: &EventCtx<'_>) -> i64 {
        ctx.field_store()
            .get(BASE_VERSION)
            .and_then(Value::as_i64)
            .unwrap_or(self.version)
    }

    fn show_conflict(&mut self, ctx: &EventCtx<'_>) {
        self.conflict = true;
        self.error = Some(text(&ctx, "settings-version-conflict"));
    }

    async fn save(&mut self, ctx: &mut EventCtx<'_>) {
        self.error = None;
        self.conflict = false;
        let base = self.base_version(ctx);
        let schema = form::schema(T::FIELDS);
        let validator = Validator::from_schema(schema.clone());
        let Some(submitted) = self
            .form
            .submit(&validator, &Dehydrator::from_schema(schema), ctx)
        else {
            return;
        };
        let merged = match form::merge(T::FIELDS, &self.loaded, &submitted) {
            Ok(merged) => merged,
            Err(errors) => {
                for (field, key) in errors {
                    let message = text(&ctx, key);
                    ctx.add_error(field, message);
                }
                return;
            }
        };
        let Ok(value) = serde_json::from_value::<T>(merged.clone()) else {
            self.error = Some(text(&ctx, "settings-invalid-value"));
            return;
        };
        match self.shared.app.save_settings(&value, base).await {
            Ok(version) => {
                self.version = version;
                self.loaded = merged;
                self.form.fill(self.loaded.clone());
                ctx.write_field(BASE_VERSION, Value::from(version));
                let group = group_label::<T>(&ctx);
                let saved =
                    messages().text_with(&ctx, "settings-saved", &[("group", group.into())]);
                ctx.notify("success", saved);
            }
            Err(error) if error.code() == Some(VERSION_CONFLICT) => self.show_conflict(ctx),
            // 结果未知时保持旧版本：已写入的话再保存得到冲突，没写入的话再保存照常成功。
            Err(error) if error.code() == Some(INDETERMINATE) => {
                self.conflict = true;
                self.error = Some(text(&ctx, "settings-save-unknown"));
            }
            Err(_) => self.error = Some(text(&ctx, "settings-save-failed")),
        }
    }
}

impl<T: SettingsGroup> Clone for SettingsPage<T> {
    fn clone(&self) -> Self {
        Self::fresh(self.shared.clone())
    }
}

impl<T: SettingsGroup> LiveComponent for SettingsPage<T> {
    fn title(&self) -> Option<String> {
        Some(group_label::<T>(&self.language))
    }

    fn heading(&self) -> Option<String> {
        Some(group_label::<T>(&self.language))
    }

    /// 每次 mount 都重新判定并重读；换进程重挂时保存仍以 store 里回放的基准版本为条件。
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.language = ctx.language();
        self.location = match ctx.query() {
            Some(query) if !query.is_empty() => format!("{}?{query}", ctx.path()),
            _ => ctx.path().to_owned(),
        };
        if !self.allowed(ctx.viewer()).await? {
            return Err(LiveError::forbidden(
                "the settings page is open to operators only",
            ));
        }
        self.load().await
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match self.allowed(ctx.viewer()).await {
            Ok(true) => {}
            Ok(false) => {
                return Err(LiveError::forbidden(
                    "the settings page is open to operators only",
                ))
            }
            Err(_) => {
                self.error = Some(text(&ctx, "settings-save-failed"));
                return Ok(());
            }
        }
        // 第一次客户端写入时把基准版本记进 store；重挂回放的版本与本次 mount 读到的不同，说明别人在此期间保存过。
        let recorded = ctx.field_store().get(BASE_VERSION).and_then(Value::as_i64);
        match recorded {
            None => ctx.write_field(BASE_VERSION, Value::from(self.version)),
            Some(base) if base != self.version && !self.conflict => self.show_conflict(ctx),
            Some(_) => {}
        }
        if self.form.apply(&event) {
            return Ok(());
        }
        let ComponentOperation::Call { .. } = &event.operation else {
            return Ok(());
        };
        match event.target.as_str() {
            SAVE => {
                self.save(ctx).await;
                Ok(())
            }
            target => Err(LiveError::not_found(format!("unknown event {target}"))),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let mut body = HtmlDiv::new();
        if let Some(error) = &self.error {
            let mut alert = Alert::error(error.clone());
            if self.conflict {
                alert = alert.actions(Schema::new().component(
                    Link::make(text(&ctx, "settings-reload"), self.location.clone()).button(),
                ));
            }
            body = body.child(ctx.render(alert));
        }
        let save = kxed_livecell_fly::i18n::builtin().text(&ctx, "fly-save");
        let submit = Button::make(save).action(SAVE).color(Color::Primary);
        body = body.child(render_form(&ctx, form::schema(T::FIELDS), submit, None));
        let label = group_label::<T>(&ctx);
        ResourcePage::make(label.clone())
            .title(label)
            .render(&ctx, body.to_html())
    }

    fn schema_state(&self) -> Value {
        self.form.state()
    }

    fn styles(&self) -> Vec<Style> {
        ResourcePage::styles()
    }
}
