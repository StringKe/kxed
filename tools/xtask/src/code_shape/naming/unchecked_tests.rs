use super::unchecked::failures;

fn check(source: &[&str]) -> Vec<String> {
    failures("plugins/x/src/lib.rs", source)
}

#[test]
fn a_trusted_constructor_that_returns_self_must_say_unchecked() {
    let source = [
        "impl FlyActor {",
        "    pub fn trusted(id: i64) -> Self {",
        "        Self(id)",
        "    }",
        "    pub fn from_trusted_row(",
        "        row: Row,",
        "    ) -> Self {",
    ];
    assert_eq!(
        check(&source),
        [
            "plugins/x/src/lib.rs:2: `trusted` returns `Self` from a caller-supplied value without validating it; a constructor that skips validation ends with `_unchecked`, like `FlyActor::trusted_unchecked` (docs/maintainers/NAMING.md section 3)",
            "plugins/x/src/lib.rs:5: `from_trusted_row` returns `Self` from a caller-supplied value without validating it; a constructor that skips validation ends with `_unchecked`, like `FlyActor::trusted_unchecked` (docs/maintainers/NAMING.md section 3)",
        ]
    );
}

#[test]
fn unchecked_validating_builder_and_private_trusted_functions_pass() {
    let source = [
        "    pub fn trusted_unchecked(id: i64) -> Self {",
        "    pub fn trusted(tenant: impl Into<Arc<str>>) -> Result<Self, IdentityError> {",
        "    pub(crate) fn trusted(mut self) -> Self {",
        "    pub fn trusted(mut self) -> Self {",
        "    pub fn trusted_hops(&self) -> usize {",
        "    fn trusted(id: i64) -> Self {",
        "// pub fn trusted(id: i64) -> Self {",
        "#[cfg(test)]",
        "mod tests {",
        "    pub fn trusted(id: i64) -> Self {",
        "}",
    ];
    assert_eq!(check(&source), Vec::<String>::new());
}
