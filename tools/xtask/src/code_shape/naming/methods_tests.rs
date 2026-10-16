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
