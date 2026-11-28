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

/// 每个动作首词各一个改状态后报告是否生效的方法。
#[test]
fn every_action_verb_names_a_state_change() {
    let source = [
        "    pub fn adopt_orphan(&self, id: TaskId) -> bool {",
        "    pub fn apply_snapshot(&mut self, snapshot: Snapshot) -> bool {",
        "    pub fn begin_drain(&self) -> bool {",
        "    pub fn cancel(&self, id: TaskId) -> bool {",
        "    pub fn evict_idle(&self) -> bool {",
        "    pub fn expire_lease(&mut self, now: Instant) -> bool {",
        "    pub fn finish(&mut self) -> bool {",
        "    pub fn hand_off(&self, owner: NodeId) -> bool {",
        "    pub fn insert(&mut self, key: Key) -> bool {",
        "    pub fn install_push(&self, push: Push) -> bool {",
        "    pub fn join(&self, topic: &str) -> bool {",
        "    pub fn mark_dead(&self, id: TaskId) -> bool {",
        "    pub fn put(&self, key: Key, value: Value) -> bool {",
        "    pub fn queue_retry(&self, id: TaskId) -> bool {",
        "    pub fn register(&self, handler: Handler) -> bool {",
        "    pub fn report_ready(&self) -> bool {",
        "    pub fn resolve_waiter(&self, id: u64) -> bool {",
        "    pub fn set_open(&self, open: bool) -> bool {",
        "    pub fn shrink_to(&mut self, len: usize) -> bool {",
        "    pub fn shutdown(&self) -> bool {",
        "    pub fn sweep_expired(&self) -> bool {",
        "    pub fn wait_ready(&self) -> bool {",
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
        "    pub fn verify(&self, token: &str, viewer: &Viewer) -> bool {",
        "pub fn verify_recovery_code(code: &str, stored: &str) -> bool {",
        "    pub fn authorize(&self, viewer: &Viewer, topic: &str) -> bool {",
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
            "are_filters_open",
            "verify",
            "verify_recovery_code",
            "authorize"
        ]
    );
    assert!(found[0].starts_with("plugins/x/src/lib.rs:2: `flag` returns bool;"));
}

#[test]
fn registered_third_person_verbs_pass_and_plural_nouns_fail() {
    let source = [
        "    pub fn allows_anonymous(&self) -> bool {",
        "    pub fn contains(&self, key: &str) -> bool {",
        "    pub fn exists(&self) -> bool {",
        "    pub fn options(&self) -> bool {",
        "    pub fn fields_ready(&self) -> bool {",
        "    pub fn status(&self) -> bool {",
    ];
    let found = check("plugins/x/src/lib.rs", &source);
    let functions: Vec<&str> = found
        .iter()
        .map(|failure| failure.split('`').nth(1).unwrap_or_default())
        .collect();
    assert_eq!(functions, ["options", "fields_ready", "status"]);
}

#[test]
fn methods_of_public_traits_are_checked_and_other_blocks_are_not() {
    let source = [
        "pub trait Adapter: Send + Sync {",
        "    fn is_ready(&self) -> bool;",
        "    fn allows_execution(&self) -> bool {",
        "        true",
        "    }",
        "    fn execution_allowed(&self) -> bool {",
        "        let nested = |value: u8| -> bool { value > 0 };",
        "        true",
        "    }",
        "    async fn drained(",
        "        &self,",
        "    ) -> bool;",
        "}",
        "trait Private {",
        "    fn flag(&self) -> bool;",
        "}",
        "impl Adapter for Local {",
        "    fn execution_allowed(&self) -> bool {",
        "        false",
        "    }",
        "}",
        "pub trait Empty {}",
        "pub unsafe trait Sealed",
        "where",
        "    Self: Sized,",
        "{",
        "    unsafe fn shared(&self) -> bool;",
        "}",
        "    fn after(&self) -> bool {",
    ];
    let found = check("plugins/x/src/lib.rs", &source);
    let functions: Vec<&str> = found
        .iter()
        .map(|failure| failure.split('`').nth(1).unwrap_or_default())
        .collect();
    assert_eq!(functions, ["execution_allowed", "drained", "shared"]);
    assert!(found[0].starts_with("plugins/x/src/lib.rs:6: `execution_allowed` returns bool;"));
}

#[test]
fn fuzz_entry_files_are_not_checked() {
    let source = ["pub fn payload(wire: &[u8]) -> bool {"];
    assert!(check("capabilities/task/src/fuzz_entry/mod.rs", &source).is_empty());
}
