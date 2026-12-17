use crate::livecell::fly::http::status::RenderedFragment;
use crate::livecell::fly::http::words::Words;
use kxed_livecell::fly::account::AccountIdentifier;

pub(super) fn render_identifiers(
    words: &Words,
    heading: &str,
    identifiers: &[AccountIdentifier],
) -> RenderedFragment {
    RenderedFragment::render(kxed_view::view! {
        <section class="kxed-account-group">
            <h2 class="kxed-account-group-title">{heading}</h2>
            <dl class="kxed-infolist kxed-account-identifiers">
                @for (idx, item) in identifiers.iter().enumerate() key=idx {
                    <dt class="kxed-infolist-label">{identifier_label(words, &item.kind)}</dt>
                    <dd class="kxed-infolist-value">{item.value.as_str()}</dd>
                }
            </dl>
        </section>
    })
}

fn identifier_label(words: &Words, kind: &str) -> String {
    match kind.trim().to_ascii_lowercase().as_str() {
        "username" => words.t("fly-account-username"),
        "employee_no" | "employee-no" | "employee_id" | "employee-id" => {
            words.t_or("fly-account-identifier-employee-id", "工号", "Employee ID")
        }
        "email" => words.t_or("fly-account-identifier-email", "邮箱", "Email"),
        "phone" | "mobile" | "phone_number" | "phone-number" => {
            words.t_or("fly-account-identifier-phone", "手机号", "Phone")
        }
        _ => kind.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::render_identifiers;
    use crate::livecell::fly::http::words::Words;
    use kxed_livecell::fly::account::AccountIdentifier;

    #[test]
    fn profile_identifiers_localize_common_internal_kinds() {
        let identifiers = vec![
            AccountIdentifier::new("username", "zhangsan"),
            AccountIdentifier::new("employee_no", "E0042"),
            AccountIdentifier::new("email", "zhangsan@corp.io"),
            AccountIdentifier::new("phone", "13800138000"),
        ];

        let en_rendered =
            render_identifiers(&Words::english(), "Sign-in identifiers", &identifiers);
        let en_html = en_rendered.as_str();
        assert!(en_html.contains("Username"), "{en_html}");
        assert!(en_html.contains("Employee ID"), "{en_html}");
        assert!(en_html.contains("Email"), "{en_html}");
        assert!(en_html.contains("Phone"), "{en_html}");
        assert!(!en_html.contains(">employee_no<"), "{en_html}");
        assert!(!en_html.contains(">username<"), "{en_html}");

        let zh_rendered = render_identifiers(&Words::chinese(), "登录标识", &identifiers);
        let zh_html = zh_rendered.as_str();
        assert!(zh_html.contains("用户名"), "{zh_html}");
        assert!(zh_html.contains("工号"), "{zh_html}");
        assert!(zh_html.contains("邮箱"), "{zh_html}");
        assert!(zh_html.contains("手机号"), "{zh_html}");
        assert!(!zh_html.contains(">employee_no<"), "{zh_html}");
        assert!(!zh_html.contains(">username<"), "{zh_html}");
    }
}
