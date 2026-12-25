use super::setters::failures;

fn check(source: &[&str]) -> Vec<String> {
    failures("plugins/x/src/lib.rs", source)
}

#[test]
fn one_setter_per_option_and_same_named_getters_pass() {
    let source = [
        "impl RetryPolicy {",
        "    pub const fn with_attempt_timeout(mut self, timeout: Duration) -> Self {",
        "    pub const fn attempt_timeout(self) -> Option<Duration> {",
        "}",
        "impl ActionBar {",
        "    pub fn actions(mut self, actions: impl IntoSchema) -> Self {",
        "    pub(crate) fn with_actions(mut self, actions: Option<SchemaSource>) -> Self {",
        "    pub fn label(&self) -> Self {",
        "    pub fn with_label(mut self, label: String) -> Self {",
        "}",
        "impl TableQuery {",
        "    pub fn actions(mut self) -> Self {",
        "    // pub fn with_page(mut self, page: u32) -> Self {",
        "    pub fn page(mut self, page: u32) -> Self {",
        "}",
        "impl PaginationState {",
        "    pub fn with_page(mut self, page: u32) -> Self {",
        "}",
    ];
    assert_eq!(check(&source), Vec::<String>::new());
}

#[test]
fn a_bare_and_a_with_setter_for_the_same_option_fail() {
    let source = [
        "impl RetryPolicy {",
        "    pub fn prefix(mut self, prefix: impl Into<String>) -> Self {",
        "    pub fn with_prefix(",
        "        mut self,",
        "        prefix: impl Into<String>,",
        "    ) -> Self {",
        "}",
    ];
    assert_eq!(
        check(&source),
        [
            "plugins/x/src/lib.rs:3: `with_prefix` and `prefix` (line 2) set the same option; keep one setter, bare in fluent DSL and components, `with_` in plugins, services, options and query values"
        ]
    );
}

#[test]
fn a_closure_variant_beside_its_bare_operation_is_written_with_not_using() {
    let source = [
        "        impl $type {",
        "            pub fn summarize(mut self) -> Self {",
        "            pub fn summarize_using(mut self, text: impl $crate::IntoClosure<String>) -> Self {",
        "            pub fn format_state_using(mut self, format: impl $crate::IntoClosure<String>) -> Self {",
        "            pub fn options(mut self, options: Vec<SelectOption>) -> Self {",
        "            pub fn options_with(mut self, options: impl IntoClosure<Vec<SelectOption>>) -> Self {",
        "        }",
        "impl TenantSwitcher {",
        "    pub fn url_using(",
        "        mut self,",
        "        url: impl Fn(&TenantChoice) -> String + Send + Sync + 'static,",
        "    ) -> Self {",
        "    pub fn url(mut self, url: &str) -> Self {",
        "}",
    ];
    assert_eq!(
        check(&source),
        [
            "plugins/x/src/lib.rs:3: `summarize_using` and `summarize` (line 2) are one operation with and without a closure; name the closure variant `summarize_with`",
            "plugins/x/src/lib.rs:13: `url` and `url_using` (line 9) are one operation with and without a closure; name the closure variant `url_with`",
        ]
    );
}

#[test]
fn plugin_and_options_setters_use_with_and_registration_verbs_stay_bare() {
    let source = [
        "impl FlyDatabaseAccountPlugin {",
        "    pub fn with_panels(",
        "        mut self,",
        "    ) -> Self {",
        "    pub fn guard(mut self, guard: AuthGuard) -> Self {",
        "    pub fn without_account_menu(mut self) -> Self {",
        "    pub fn page<C, F>(self, path: &str, factory: F) -> Result<Self, MountError>",
        "}",
        "impl<S: Send> SeaOrmPlugin<S> {",
        "    pub fn seed<S: Seeder>(mut self) -> Self {",
        "}",
        "impl Default for SearchOptions {",
        "    pub fn index(self) -> Self {",
        "}",
    ];
    assert_eq!(check(&source), Vec::<String>::new());
}

#[test]
fn bare_setters_on_plugins_and_options_fail() {
    let source = [
        "impl FlyDatabaseAccountPlugin {",
        "    pub fn panels(",
        "        mut self,",
        "    ) -> Self {",
        "}",
        "impl<T> ElasticsearchOptions<T> {",
        "    pub fn prefix(mut self, prefix: impl Into<String>) -> Self {",
        "}",
    ];
    assert_eq!(
        check(&source),
        [
            "plugins/x/src/lib.rs:2: `FlyDatabaseAccountPlugin::panels` configures a plugin, service, store, options value or guard; name it `with_panels`, or register a component-declaring verb in exceptions::PLUGIN_REGISTRATIONS",
            "plugins/x/src/lib.rs:7: `ElasticsearchOptions::prefix` configures a plugin, service, store, options value or guard; name it `with_prefix`, or register a component-declaring verb in exceptions::PLUGIN_REGISTRATIONS",
        ]
    );
}

#[test]
fn service_and_store_setters_use_with_including_fallible_ones() {
    let source = [
        "impl TcpService {",
        "    pub fn with_codec<C, F>(mut self, factory: F) -> Self",
        "    pub fn bind(mut self, addr: SocketAddr) -> Self {",
        "}",
        "impl<E: EntityTrait> SeaOrmStore<E> {",
        "    pub fn with_audit(mut self, audit: Arc<dyn RecordAudit>) -> Result<Self, ResourceError> {",
        "    pub fn audited(mut self, audit: Arc<dyn RecordAudit>) -> Result<Self, ResourceError> {",
        "}",
        "impl ConfigLoader {",
        "    pub fn environment(mut self, name: impl Into<String>) -> Result<Self, ConfigError> {",
        "}",
    ];
    assert_eq!(
        check(&source),
        [
            "plugins/x/src/lib.rs:3: `TcpService::bind` configures a plugin, service, store, options value or guard; name it `with_bind`, or register a component-declaring verb in exceptions::PLUGIN_REGISTRATIONS",
            "plugins/x/src/lib.rs:7: `SeaOrmStore::audited` configures a plugin, service, store, options value or guard; name it `with_audited`, or register a component-declaring verb in exceptions::PLUGIN_REGISTRATIONS",
        ]
    );
}

/// 权限守卫的 builder 与 plugin 同一种写法，代谁执行写 `with_actor`，不另起 `by_` 前缀。
#[test]
fn guard_setters_use_with() {
    let source = [
        "impl<'a> ManagerGuard<'a> {",
        "    pub fn keep(managers: &'a [&'a str]) -> Option<Self> {",
        "    pub fn with_actor(self, actor: i64, roles: &'a [TenantRole]) -> Self {",
        "    pub fn by_actor(self, actor: i64, roles: &'a [TenantRole]) -> Self {",
        "}",
    ];
    assert_eq!(
        check(&source),
        [
            "plugins/x/src/lib.rs:4: `ManagerGuard::by_actor` configures a plugin, service, store, options value or guard; name it `with_by_actor`, or register a component-declaring verb in exceptions::PLUGIN_REGISTRATIONS"
        ]
    );
}

#[test]
fn an_impl_header_with_a_where_clause_across_lines_starts_a_new_owner() {
    let source = [
        "impl Select {",
        "    pub fn with_label(mut self, label: String) -> Self {",
        "}",
        "impl<E: EntityTrait> SeaOrmStore<E>",
        "where",
        "    E::Model: Sync,",
        "{",
        "    pub fn label(mut self, label: String) -> Self {",
        "}",
        "impl<T> Searchable",
        "    for Record<T>",
        "where",
        "    T: Send,",
        "{",
        "    pub fn label(mut self, label: String) -> Self {",
        "    pub fn with_label(mut self, label: String) -> Self {",
        "}",
        "impl Tag {",
        "    pub fn on(",
        "        self,",
        "        impl Fn(&ClosureCtx) -> String + Send,",
        "    ) -> Self {",
        "    pub fn with_on(mut self) -> Self {",
        "}",
    ];
    assert_eq!(
        check(&source),
        [
            "plugins/x/src/lib.rs:8: `SeaOrmStore::label` configures a plugin, service, store, options value or guard; name it `with_label`, or register a component-declaring verb in exceptions::PLUGIN_REGISTRATIONS",
            "plugins/x/src/lib.rs:16: `with_label` and `label` (line 15) set the same option; keep one setter, bare in fluent DSL and components, `with_` in plugins, services, options and query values",
            "plugins/x/src/lib.rs:23: `with_on` and `on` (line 19) set the same option; keep one setter, bare in fluent DSL and components, `with_` in plugins, services, options and query values",
        ]
    );
}

#[test]
fn borrowing_with_that_returns_self_or_scopes_a_closure_passes() {
    let source = [
        "impl TestClient {",
        "    pub fn with_token(&self, token: impl Into<String>) -> TestClient {",
        "    pub fn with_header(&mut self, name: &str) -> &mut Self {",
        "    pub(crate) fn with_dropdown_tooltip(&self, dropdown: Html) -> Html {",
        "}",
        "impl FabricHandle {",
        "    pub fn with_placement_schedulers<R>(",
        "        &self,",
        "        select: impl FnOnce(&[NodeId]) -> R,",
        "    ) -> R {",
        "}",
        "impl ActionChrome {",
        "    pub fn wrap_tooltip(&self, ctx: &ClosureCtx<'_>, control: Html) -> Html {",
        "    // pub fn with_tooltip(&self, ctx: &ClosureCtx<'_>, control: Html) -> Html {",
        "}",
    ];
    assert_eq!(check(&source), Vec::<String>::new());
}

#[test]
fn borrowing_with_that_wraps_or_converts_fails() {
    let source = [
        "impl ActionChrome {",
        "    pub fn with_tooltip(&self, ctx: &ClosureCtx<'_>, control: Html) -> Html {",
        "}",
        "impl ResourceRoutes {",
        "    pub fn with_return_to(",
        "        &self,",
        "        url: String,",
        "    ) -> String {",
        "    pub fn with_audit(&mut self, audit: Audit) {",
        "}",
    ];
    let message = "borrows self and does not return Self, so it is not a setter; `with_` is only for setters, name the wrapper or conversion with a verb such as `wrap_x` or `append_x`";
    assert_eq!(
        check(&source),
        [
            format!("plugins/x/src/lib.rs:2: `ActionChrome::with_tooltip` {message}"),
            format!("plugins/x/src/lib.rs:5: `ResourceRoutes::with_return_to` {message}"),
            format!("plugins/x/src/lib.rs:9: `ResourceRoutes::with_audit` {message}"),
        ]
    );
}

#[test]
fn condition_switches_end_with_if_and_computed_states_stay_bare() {
    let source = [
        "        impl $type {",
        "            pub fn hidden(self) -> Self {",
        "            pub fn hidden_if(mut self, hidden: impl $crate::IntoClosure<bool>) -> Self {",
        "            pub fn visible(mut self, visible: impl $crate::IntoClosure<bool>) -> Self {",
        "        }",
        "impl Drawer {",
        "    pub fn without_close_on_escape_if(mut self, off: impl IntoClosure<bool>) -> Self {",
        "    pub fn open(mut self, open: impl IntoClosure<bool>) -> Self {",
        "    pub fn close_on_date_selection_if(",
        "        mut self,",
        "        close: impl IntoClosure<bool>,",
        "    ) -> Self {",
        "    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {",
        "    pub fn arguments(mut self, check: impl Fn(&ClosureCtx) -> bool, flag: impl IntoClosure<bool>) -> Self {",
        "}",
        "impl Attributes {",
        "    pub fn hidden(mut self, value: bool) -> Self {",
        "}",
    ];
    assert_eq!(check(&source), Vec::<String>::new());
}

#[test]
fn condition_switches_without_if_and_wrapper_prefixed_setters_fail() {
    let source = [
        "        impl $type {",
        "            pub fn hidden(mut self, hidden: impl $crate::IntoClosure<bool>) -> Self {",
        "        }",
        "impl Repeater {",
        "    pub fn reorderable(",
        "        mut self,",
        "        reorderable: impl IntoClosure<bool>,",
        "    ) -> Self {",
        "    pub fn wrap_labels(self) -> Self {",
        "    pub fn append_rows_if(mut self, append: impl IntoClosure<bool>) -> Self {",
        "}",
    ];
    let condition = |line: usize, setter: &str| {
        format!(
            "plugins/x/src/lib.rs:{line}: `{setter}` takes an `IntoClosure<bool>` condition; write the switch as `{setter}()` plus `{setter}_if(..)`, or `without_x()` plus `without_x_if(..)` when it turns off a default, or register a computed state word in setters::STATES"
        )
    };
    let wrapper = |line: usize, setter: &str| {
        format!(
            "plugins/x/src/lib.rs:{line}: `{setter}` consumes self and returns Self, so it is a setter; `wrap_` and `append_` name wrappers and conversions on `&self`, name the setter after the state it sets"
        )
    };
    assert_eq!(
        check(&source),
        [
            condition(2, "hidden"),
            condition(5, "reorderable"),
            wrapper(9, "wrap_labels"),
            wrapper(10, "append_rows_if"),
        ]
    );
}
