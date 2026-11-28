use super::{combined, parse, Action, Evidence};

fn args(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

#[test]
fn build_takes_one_revision_and_run_requires_a_base() {
    assert_eq!(
        parse(&args("build 62c0b003")).unwrap(),
        Action::Build("62c0b003".into())
    );
    assert_eq!(
        parse(&args("run --base 62c0b003 --backend sqlite")).unwrap(),
        Action::Run("62c0b003".into())
    );
    assert_eq!(
        parse(&args("run --backend sqlite --base v1")).unwrap(),
        Action::Run("v1".into())
    );
    for invalid in [
        "",
        "build",
        "build a b",
        "run",
        "run --base",
        "run --base a --backend pg",
        "run --base a --only x",
    ] {
        assert!(parse(&args(invalid)).is_err(), "{invalid:?}");
    }
}

#[test]
fn bare_subject_migration_is_only_run_after_guard_delivery_passes_and_decides_the_result() {
    let missing = Evidence::Unknown("no mixed stable state with both relay versions".to_owned());
    let never = || -> anyhow::Result<Evidence> { panic!("history must not run") };
    assert_eq!(combined(missing.clone(), never).unwrap(), missing);
    let images = Evidence::Unknown("historical notify images are missing".to_owned());
    assert_eq!(
        combined(Evidence::Pass, || Ok(images.clone())).unwrap(),
        images
    );
    assert_eq!(
        combined(Evidence::Pass, || Ok(Evidence::Pass)).unwrap(),
        Evidence::Pass
    );
}
