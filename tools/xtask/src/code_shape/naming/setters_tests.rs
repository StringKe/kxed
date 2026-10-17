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
        "impl ElasticsearchOptions {",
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
