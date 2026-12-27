use crate::sdui::{NumberInput, Rule};

#[test]
fn number_input_keeps_the_constraints_its_rules_declared() {
    let ruled = NumberInput::make("seats")
        .rule(Rule::between(1.0, 50.0))
        .rule(Rule::integer())
        .render_to_string();
    assert!(ruled.contains("step=\"1\""), "{ruled}");
    assert!(ruled.contains("data-step=\"1\""), "{ruled}");
    assert!(ruled.contains("inputmode=\"numeric\""), "{ruled}");
    assert!(
        ruled.contains("data-min=\"1\"") && ruled.contains("data-max=\"50\""),
        "{ruled}"
    );
    assert!(!ruled.contains("step=\"any\""), "{ruled}");

    let authored = NumberInput::make("seats")
        .rule(Rule::integer())
        .step("5")
        .render_to_string();
    assert!(authored.contains("step=\"5\""), "{authored}");
    assert!(authored.contains("data-step=\"5\""), "{authored}");

    let plain = NumberInput::make("seats").render_to_string();
    assert!(plain.contains("step=\"any\""), "{plain}");
    assert!(plain.contains("inputmode=\"decimal\""), "{plain}");

    let integer = NumberInput::make("seats").integer().render_to_string();
    assert!(integer.contains("inputmode=\"numeric\""), "{integer}");
}

#[test]
fn number_input_shows_the_decimals_its_step_declares() {
    let render = |value: &str, step: &str| {
        NumberInput::make("fee")
            .step(step.to_owned())
            .value(value.to_owned())
            .render_to_string()
    };
    assert!(render("8.0", "0.01").contains("value=\"8.00\""));
    assert!(render("99", "0.01").contains("value=\"99.00\""));
    assert!(render("-1.5", "0.01").contains("value=\"-1.50\""));
    assert!(render("12.345", "0.01").contains("value=\"12.345\""));
    assert!(render("5", "1").contains("value=\"5\""));
    assert!(render("", "0.01").contains("value=\"\""));
}

#[test]
fn number_input_renders_custom_stepper_without_native_number_type() {
    let html = NumberInput::make("qty")
        .min("0")
        .max("10")
        .step("0.5")
        .render_to_string();
    assert!(!html.contains("type=\"number\""), "{html}");
    assert!(html.contains("type=\"text\""), "{html}");
    assert!(html.contains("inputmode=\"decimal\""), "{html}");
    assert!(html.contains("data-livecell-number-input"), "{html}");
    assert!(html.contains("data-min=\"0\""), "{html}");
    assert!(html.contains("data-max=\"10\""), "{html}");
    assert!(html.contains("data-step=\"0.5\""), "{html}");
    assert!(html.contains("data-kxed-number-step=\"up\""), "{html}");
    assert!(html.contains("data-kxed-number-step=\"down\""), "{html}");
    let locked = NumberInput::make("qty").disabled().render_to_string();
    for marker in [
        "data-kxed-number-step=\"up\"",
        "data-kxed-number-step=\"down\"",
    ] {
        let at = locked.find(marker).expect("stepper button");
        let start = locked[..at].rfind('<').unwrap();
        let end = at + locked[at..].find('>').unwrap();
        assert!(locked[start..end].contains(" disabled"), "{locked}");
    }
    let readonly = NumberInput::make("qty").readonly().render_to_string();
    assert!(!readonly.contains("data-kxed-number-step"), "{readonly}");
}
