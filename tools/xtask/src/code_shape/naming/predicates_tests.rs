use super::predicates::failures;

fn check(path: &str, source: &[&str]) -> Vec<String> {
    failures(path, source)
}

#[test]
fn predicates_and_actions_that_report_success_pass() {
    let source = [
        "    pub fn is_clustered(&self) -> bool {",
        "    pub const fn has_all_succeeded(self) -> bool {",
        "    pub async fn is_session_valid(&self, viewer: &Viewer) -> Result<bool, AppErr> {",
        "    pub fn accepts_public_connections(&self) -> bool {",
        "    pub fn set_work_intake<F>(&self, open: F) -> bool",
        "    where",
        "        F: Fn() -> bool + Send + Sync + 'static,",
        "    {",
        "    pub fn wait_until(&self, what: &str, mut done: impl FnMut(&Self) -> bool) {",
        "    pub fn new(label: String, allowed: impl Fn(&str) -> bool + Send) -> Self {",
        "    pub(crate) fn peer_failed(stream: &TcpStream) -> bool {",
        "pub fn fuzz_topic_members_wire(data: &[u8]) -> bool {",
        "    // pub fn flag(&self) -> bool {",
        "#[cfg(feature = \"fuzz\")]",
        "pub mod fuzz_entry {",
        "    pub fn range_header(data: &[u8]) -> bool {",
    ];
    assert_eq!(check("crates/x/src/lib.rs", &source), Vec::<String>::new());
}

#[test]
fn bool_functions_without_a_predicate_or_action_verb_fail() {
    let source = [
        "pub mod fuzz_entry;",
        "    pub fn flag(&self, name: &str) -> bool {",
        "    pub const fn restore(&self) -> bool {",
        "pub fn permission_matches(grant: &str, permission: &str) -> bool {",
        "    pub async fn activated(&self) -> bool {",
        "    pub fn column_visible(",
        "        &self,",
        "        column: &str,",
        "    ) -> bool {",
        "    pub const fn are_filters_open(&self) -> bool {",
    ];
    let found = check("plugins/x/src/lib.rs", &source);
    let functions: Vec<&str> = found
        .iter()
        .map(|failure| failure.split('`').nth(1).unwrap_or_default())
        .collect();
    assert_eq!(
        functions,
        [
            "flag",
            "restore",
            "permission_matches",
            "activated",
            "column_visible",
            "are_filters_open"
        ]
    );
    assert!(found[0].starts_with("plugins/x/src/lib.rs:2: `flag` returns bool;"));
}

#[test]
fn fuzz_entry_files_are_not_checked() {
    let source = ["pub fn payload(wire: &[u8]) -> bool {"];
    assert!(check("capabilities/task/src/fuzz_entry/mod.rs", &source).is_empty());
}
