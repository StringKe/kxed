use super::parse;

#[test]
fn parses_the_supported_environment_subset() {
    let env = parse("KXED_ENV=production\nKXED__FABRIC__SEEDS=\n").unwrap();
    assert_eq!(env["KXED_ENV"], "production");
    assert_eq!(env["KXED__FABRIC__SEEDS"], "");
}

#[test]
fn rejects_shell_evaluation_syntax() {
    let error = parse("KXED_ENV=$(touch-pwned)\n").unwrap_err();
    assert!(error.to_string().contains("strict KEY=value subset"));
}

#[test]
fn rejects_duplicate_keys() {
    let error = parse("KXED_ENV=production\nKXED_ENV=test\n").unwrap_err();
    assert!(error.to_string().contains("duplicates KXED_ENV"));
}

#[test]
fn rejects_quoted_values() {
    let error = parse("KXED_ENV=\"production\"\n").unwrap_err();
    assert!(error.to_string().contains("strict KEY=value subset"));
}
