use subtle::ConstantTimeEq;

/// connection 与 csrf 是不可猜测的秘密，比较耗时不能随公共前缀长度变化；长度本身不是秘密。
pub(super) fn secret_eq(expected: &str, actual: &str) -> bool {
    expected.len() == actual.len() && bool::from(expected.as_bytes().ct_eq(actual.as_bytes()))
}

/// 两项都比完再合并，不按第一项是否命中短路。
pub(super) fn credentials_match(
    connection_expected: &str,
    csrf_expected: &str,
    connection: &str,
    csrf: &str,
) -> bool {
    let connection = secret_eq(connection_expected, connection);
    let csrf = secret_eq(csrf_expected, csrf);
    connection & csrf
}

#[cfg(test)]
mod tests {
    use super::{credentials_match, secret_eq};

    #[test]
    fn equal_secrets_match_and_any_difference_rejects() {
        assert!(secret_eq("conn-123", "conn-123"));
        assert!(secret_eq("", ""));
        assert!(!secret_eq("conn-123", "conn-124"));
        assert!(!secret_eq("conn-123", "conn-1234"));
        assert!(!secret_eq("conn-123", "conn"));
        assert!(!secret_eq("conn-123", ""));
        assert!(!secret_eq("", "conn-123"));
    }

    #[test]
    fn both_credentials_must_match() {
        assert!(credentials_match("c", "s", "c", "s"));
        assert!(!credentials_match("c", "s", "x", "s"));
        assert!(!credentials_match("c", "s", "c", "x"));
        assert!(!credentials_match("c", "s", "x", "x"));
    }
}
