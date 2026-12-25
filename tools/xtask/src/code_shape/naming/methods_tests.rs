use super::methods::failures;

fn check(source: &[&str]) -> Vec<String> {
    failures("plugins/x/src/lib.rs", source)
}

#[test]
fn of_functions_that_derive_a_value_from_their_argument_pass() {
    let source = [
        "    pub fn digest_of(name: &str, id: &str) -> [u8; 16] {",
        "    fn db_of(&self, name: &str) -> Result<Arc<DatabaseConnection>, AppErr>;",
        "pub const fn key_of(identity: &str) -> u64 {",
        "fn tag_of(node: NodeId) -> TaskOwnerTag {",
        "    pub(super) async fn role_of(",
        "        &self,",
        "        subject: Option<&str>,",
        "    ) -> Option<Role> {",
        "    pub fn delete_user(&self, id: i64) {",
        "// fn cancel_of(id: i64)",
        "#[cfg(test)]",
        "mod tests {",
        "    fn keys_of(order: u64) -> Vec<String> {",
        "}",
    ];
    assert_eq!(check(&source), Vec::<String>::new());
}

#[test]
fn in_functions_that_take_a_context_tenant_or_range_pass() {
    let source = [
        "pub async fn insert_in<A, C>(",
        "    tenant: &impl TenantSource,",
        "    db: &C,",
        ") -> Result<A, AppErr> {",
        "    pub fn run_in(&self, ctx: &ClosureCtx<'_>) -> Errors {",
        "pub fn validate_in<T, R>(parsed: &T, range: R, text: &str) -> Result<(), String>",
        "    pub async fn admit_within<C: ConnectionTrait>(&self, connection: &C) {",
    ];
    assert_eq!(check(&source), Vec::<String>::new());
}

#[test]
fn in_functions_that_take_the_callers_transaction_first_fail() {
    let source = [
        "    pub async fn admit_in<C: ConnectionTrait>(",
        "        &self,",
        "        connection: &C,",
        "    ) -> Result<TaskId, TaskStoreError> {",
        "    async fn cancel_in(&self, open: SqlTransaction, id: TaskId) {",
        "pub fn save_in(txn: &DatabaseTransaction) {}",
        "pub async fn store_in<C: ConnectionTrait>(db: &C, model: A) {}",
        "fn delete_in(conn: &DatabaseConnection) {}",
    ];
    assert_eq!(
        check(&source),
        [
            "plugins/x/src/lib.rs:1: `admit_in` takes the caller's connection or transaction `connection` first; running inside the caller's transaction is `<verb>_within(&txn, ..)`",
            "plugins/x/src/lib.rs:5: `cancel_in` takes the caller's connection or transaction `open` first; running inside the caller's transaction is `<verb>_within(&txn, ..)`",
            "plugins/x/src/lib.rs:6: `save_in` takes the caller's connection or transaction `txn` first; running inside the caller's transaction is `<verb>_within(&txn, ..)`",
            "plugins/x/src/lib.rs:7: `store_in` takes the caller's connection or transaction `db` first; running inside the caller's transaction is `<verb>_within(&txn, ..)`",
            "plugins/x/src/lib.rs:8: `delete_in` takes the caller's connection or transaction `conn` first; running inside the caller's transaction is `<verb>_within(&txn, ..)`",
        ]
    );
}

#[test]
fn time_limited_variants_take_a_duration_with_for_and_an_instant_with_by() {
    let source = [
        "    pub async fn drain_for(&self, timeout: Duration) -> Result<(), Error> {",
        "    pub async fn shutdown_by(&self, deadline: Instant) -> bool {",
        "    pub fn redirect_for(&self, role: &str) -> Uri {",
        "    pub async fn drain_with_timeout(&self, timeout: Duration) -> Result<(), Error> {",
        "    pub(crate) async fn stop_for(&self, deadline: std::time::Instant) {",
        "fn close_for(deadline: &Instant) {}",
    ];
    assert_eq!(
        check(&source),
        [
            "plugins/x/src/lib.rs:4: `drain_with_timeout` is a time-limited variant; take a `Duration` as `<verb>_for(timeout)` or an `Instant` as `<verb>_by(deadline)`",
            "plugins/x/src/lib.rs:5: `stop_for` takes the deadline `deadline` first; `_for` takes a `Duration`, a deadline is `<verb>_by(deadline)`",
            "plugins/x/src/lib.rs:6: `close_for` takes the deadline `deadline` first; `_for` takes a `Duration`, a deadline is `<verb>_by(deadline)`",
        ]
    );
}

#[test]
fn methods_that_select_an_instance_by_name_end_with_of() {
    let source = [
        "    pub fn identity_of(&self, guard: &str) -> Option<Arc<Identity>> {",
        "    fn db_of(&self, name: &str) -> Result<Arc<DatabaseConnection>, AppErr>;",
        "pub(crate) fn identity_for(guard: GuardName, subject: &str) -> Identity {",
        "    pub fn limits_for(&self, field: &str) -> &FieldLimits {",
        "    pub async fn pause_queue_for(&self, name: &str, duration: Duration) {",
        "    pub fn identity_for(&self, guard: &str) -> Option<Arc<Identity>> {",
        "    pub async fn grants_for(",
        "        &self,",
        "        guard: &str,",
        "    ) -> Result<Grants, AppErr> {",
        "    fn connection_for(&mut self, name: &str) -> Connection {",
    ];
    assert_eq!(
        check(&source),
        [
            "plugins/x/src/lib.rs:6: `identity_for` selects an instance by its `guard`; a method that selects by name is `identity_of(guard)`",
            "plugins/x/src/lib.rs:7: `grants_for` selects an instance by its `guard`; a method that selects by name is `grants_of(guard)`",
            "plugins/x/src/lib.rs:11: `connection_for` selects an instance by its `name`; a method that selects by name is `connection_of(name)`",
        ]
    );
}

#[test]
fn of_functions_that_take_a_record_id_first_fail() {
    let source = [
        "    pub fn cancel_of(&self, id: i64) -> Result<(), AppErr> {",
        "    pub(in crate::storage::sql) fn retained_graph_child_of(",
        "        &self,",
        "        task_id: &str,",
        "        incarnation: &str,",
        "    ) -> SelectStatement {",
        "pub async fn order_of<T>(store: &T, order: u64) {",
        "fn status_of(mut order_id: u64) {}",
    ];
    assert_eq!(
        check(&source),
        [
            "plugins/x/src/lib.rs:1: `cancel_of` takes the record id `id` first; `_of` names a value derived from its argument, an operation on a record by id is `<verb>_<object>(id)` or `find_by_id`",
            "plugins/x/src/lib.rs:2: `retained_graph_child_of` takes the record id `task_id` first; `_of` names a value derived from its argument, an operation on a record by id is `<verb>_<object>(id)` or `find_by_id`",
            "plugins/x/src/lib.rs:8: `status_of` takes the record id `order_id` first; `_of` names a value derived from its argument, an operation on a record by id is `<verb>_<object>(id)` or `find_by_id`",
        ]
    );
}

#[test]
fn error_mappings_whose_name_reads_their_direction_pass() {
    let source = [
        "pub fn redis_error_of(error: Error) -> AppErr {",
        "pub fn call_failure_error_of(failure: &dyn CallFailure, otherwise: StatusCode) -> AppErr {",
        "pub fn runtime_error_of(error: RuntimeError) -> AppErr {",
        "pub fn into_live_error(error: impl Into<AppErr>) -> LiveError {",
        "pub(crate) fn account_error_of(",
        "    error: AccountError,",
        ") -> AppErr {",
        "fn into_status_error(self) -> HttpClientError {",
        "fn store_error(error: AccountError) -> AuthError {",
    ];
    assert_eq!(check(&source), Vec::<String>::new());
}

#[test]
fn error_mappings_with_from_or_against_their_direction_fail() {
    let source = [
        "pub fn live_error_from(error: impl Into<AppErr>) -> LiveError {",
        "pub fn app_err_of(failure: &dyn CallFailure, otherwise: StatusCode) -> AppErr {",
        "pub fn login_error_of(error: AccountError) -> LoginError {",
        "pub fn live_error_of(error: impl Into<AppErr>) -> LiveError {",
        "pub fn into_app_error(error: RuntimeError) -> AppErr {",
    ];
    let directions = "an error mapping into `AppErr` is `<source>_error_of(err)` and one out of `AppErr` is `into_<target>_error(err)`";
    let into = |line: usize, function: &str, side: &str| {
        format!(
            "plugins/x/src/lib.rs:{line}: `{function}` reads as mapping the `{side}` error into `AppErr`, so it returns `AppErr`; {directions}"
        )
    };
    assert_eq!(
        check(&source),
        [
            format!(
                "plugins/x/src/lib.rs:1: `live_error_from` maps an error with `_from`; {directions}"
            ),
            into(2, "app_err_of", "app"),
            into(3, "login_error_of", "login"),
            into(4, "live_error_of", "live"),
            format!(
                "plugins/x/src/lib.rs:5: `into_app_error` reads as mapping out of `AppErr`, so it takes an `AppErr` side and returns the target error; {directions}"
            ),
        ]
    );
}

#[test]
fn process_local_qualifiers_written_as_locally_are_rejected() {
    let source = [
        "    pub fn is_owned_locally(&self) -> Result<bool, ResidentError> {",
        "    pub(super) fn is_owned_local(&self) -> Result<bool, ResidentError> {",
        "    fn runs_locally_first(&self) -> bool {",
        "    pub fn is_online_local(&self, uid: &str) -> bool {",
        "    let locally = self.is_owned_local();",
    ];
    assert_eq!(
        check(&source),
        [
            "plugins/x/src/lib.rs:1: `is_owned_locally` ends with `_locally`; the process-local qualifier is the trailing `_local`, like `is_online_local` (docs/maintainers/NAMING.md section 4)"
        ]
    );
}

#[test]
fn bare_localized_function_names_are_rejected() {
    let source = [
        "fn localized(locale: &Requested<'_>, violation: &FieldViolation) -> Option<String> {",
        "    pub fn new_localized(renderer: F) -> Self {",
        "    pub fn run_localized(&self, page: &impl PageLanguage) -> bool {",
        "    pub fn localized_label(&self, page: &impl PageLanguage) -> String {",
        "    let localized = self.label();",
    ];
    assert_eq!(
        check(&source),
        [
            "plugins/x/src/lib.rs:1: a bare `localized` reads as neither an action nor a getter; write `<verb>_localized`, `localized_<noun>` or `new_localized` (docs/maintainers/NAMING.md section 3)"
        ]
    );
}
