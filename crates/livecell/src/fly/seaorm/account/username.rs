//! 用户名规整，与 `plugins/auth/src/accounts/login.rs` 的 `normalized` 是同一条规则（Fly 不依赖 auth，两份按 docs/maintainers/LAYOUT.md 同步）。

use unicode_normalization::UnicodeNormalization;

/// NFKC 后转小写再去掉首尾空白：`Alice` 与全角 `Ａlice` 都是 `alice`，重音字母保留（`josé` 与 `jose` 是两个账户）。
/// 写入、查找与限流桶都只看这个结果，MySQL 上 `fly_users` 按 `utf8mb4_bin` 建，各后端结论相同。
pub(crate) fn normalized(username: &str) -> String {
    let folded: String = username.nfkc().collect::<String>().to_lowercase();
    folded.trim().to_owned()
}

/// `!` 不是 SQL 字符串的转义字符，三种库上作 LIKE 转义都不受 `NO_BACKSLASH_ESCAPES` 之类设置影响。
pub(super) const LIKE_ESCAPE: char = '!';

/// 搜索词里的 `%`、`_` 与转义字符本身按字面匹配。
pub(super) fn escape_like(term: &str) -> String {
    let mut escaped = String::with_capacity(term.len());
    for character in term.chars() {
        if matches!(character, '%' | '_' | LIKE_ESCAPE) {
            escaped.push(LIKE_ESCAPE);
        }
        escaped.push(character);
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::normalized;

    #[test]
    fn width_case_and_surrounding_space_fold_but_accents_stay() {
        for variant in ["alice", "ALICE", "Ａｌｉｃｅ", " alice\u{3000}"] {
            assert_eq!(normalized(variant), "alice", "{variant:?}");
        }
        assert_eq!(normalized("alicé"), "alicé");
        assert_ne!(normalized("josé"), normalized("jose"));
    }
}
