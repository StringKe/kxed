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
        ["plugins/x/src/lib.rs:3: `with_prefix` and `prefix` (line 2) set the same option; keep one setter, bare in fluent DSL and components, `with_` in plugins, services, options and query values"]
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
            "plugins/x/src/lib.rs:2: `FlyDatabaseAccountPlugin::panels` configures a plugin, service, store or options value; name it `with_panels`, or register a component-declaring verb in exceptions::PLUGIN_REGISTRATIONS",
            "plugins/x/src/lib.rs:7: `ElasticsearchOptions::prefix` configures a plugin, service, store or options value; name it `with_prefix`, or register a component-declaring verb in exceptions::PLUGIN_REGISTRATIONS",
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
            "plugins/x/src/lib.rs:3: `TcpService::bind` configures a plugin, service, store or options value; name it `with_bind`, or register a component-declaring verb in exceptions::PLUGIN_REGISTRATIONS",
            "plugins/x/src/lib.rs:7: `SeaOrmStore::audited` configures a plugin, service, store or options value; name it `with_audited`, or register a component-declaring verb in exceptions::PLUGIN_REGISTRATIONS",
        ]
    );
}
