/// 用户名、显示名、租户 id、租户名与成员角色的字符数上限。
pub const MAX_ACCOUNT_NAME_CHARS: usize = 80;

/// 用户名、显示名、租户 id、租户名与成员角色的共同规则：非空、首尾没有空白、不超过 [`MAX_ACCOUNT_NAME_CHARS`] 个字符，不含控制字符、双向控制符与 `Default_Ignorable_Code_Point`。
pub fn is_valid_account_name(name: &str) -> bool {
    !name.is_empty()
        && name.trim() == name
        && name.chars().count() <= MAX_ACCOUNT_NAME_CHARS
        && !name.chars().any(|ch| ch.is_control() || invisible(ch))
}

/// 只解析 subject、不核对 guard：按 viewer 取账户 id 时 service 写 [`super::GuardBinding::account_id_of`]，handler 写 `FlyAccounts::actor_of`。
pub fn account_id(subject: &str) -> Option<i64> {
    let id: i64 = subject.parse().ok()?;
    (id.to_string() == subject).then_some(id)
}

/// 租户 id 另要能作一个路径段：它替换账户 home 里的 `{tenant}`，含 `/` 或等于点段的 id 入库后没有可达的地址。
pub fn is_valid_tenant_id(id: &str) -> bool {
    is_valid_account_name(id) && !id.contains('/') && !matches!(id, "." | "..")
}

/// 双向控制符加 Unicode `Default_Ignorable_Code_Point`，统一复用 `kxed_utils::text::is_invisible_or_bidi_char`。
pub(super) fn invisible(ch: char) -> bool {
    kxed_utils::text::is_invisible_or_bidi_char(ch)
}

/// 验证器 App 与外部系统导出的 TOTP 密钥是 RFC 4648 base32 文本；忽略大小写、空白与 `=` 填充。
pub fn decode_totp_secret(text: &str) -> Option<Vec<u8>> {
    let normalized: String = text
        .chars()
        .filter(|ch| !ch.is_whitespace() && *ch != '=')
        .map(|ch| ch.to_ascii_uppercase())
        .collect();
    let secret = data_encoding::BASE32_NOPAD
        .decode(normalized.as_bytes())
        .ok()?;
    (!secret.is_empty()).then_some(secret)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_names_reject_control_direction_and_invisible_characters() {
        for name in ["alice", "Alice Admin", "张伟", "a".repeat(80).as_str()] {
            assert!(is_valid_account_name(name), "{name:?}");
        }
        let too_long = "a".repeat(81);
        for name in [
            "",
            " alice",
            "alice ",
            "x\n1  root",
            "tab\tbed",
            "bell\u{7}",
            "rtl\u{202E}txt",
            "mark\u{200F}",
            "isolate\u{2067}",
            "admin\u{200B}",
            "ad\u{00AD}min",
            "join\u{2060}er",
            "\u{FEFF}bom",
            too_long.as_str(),
        ] {
            assert!(!is_valid_account_name(name), "{name:?}");
        }
    }

    #[test]
    fn invisible_characters_delegate_to_kxed_utils() {
        for ch in ['\u{200B}', '\u{202E}', '\u{FEFF}', '\u{00AD}', '\u{2067}'] {
            assert!(invisible(ch));
            assert_eq!(
                invisible(ch),
                kxed_utils::text::is_invisible_or_bidi_char(ch)
            );
        }
        for ch in ['a', '张', '0', ' ', '-'] {
            assert!(!invisible(ch));
            assert_eq!(
                invisible(ch),
                kxed_utils::text::is_invisible_or_bidi_char(ch)
            );
        }
    }

    #[test]
    fn account_ids_accept_only_the_canonical_decimal_form() {
        assert_eq!(account_id("7"), Some(7));
        assert_eq!(account_id("-3"), Some(-3));
        assert_eq!(account_id("0"), Some(0));
        for subject in [
            "007",
            "+7",
            "-0",
            " 7",
            "7 ",
            "",
            "seven",
            "9223372036854775808",
        ] {
            assert_eq!(account_id(subject), None, "{subject:?}");
        }
    }

    #[test]
    fn tenant_ids_must_also_fit_one_path_segment() {
        for id in ["acme", "Acme Inc", "租户-1", "a.b", "a?b#c", "100%"] {
            assert!(is_valid_tenant_id(id), "{id:?}");
        }
        for id in ["a/b", "/", ".", "..", "", " acme", "x\n1"] {
            assert!(!is_valid_tenant_id(id), "{id:?}");
        }
    }
}
