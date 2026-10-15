//! 用户名规整，与 `plugins/auth/src/accounts/login.rs` 的 `normalized` 是同一条规则（Fly 不依赖 auth，两份按 docs/LAYOUT.md 同步）。

use unicode_normalization::UnicodeNormalization;

/// NFKC 后转小写再去掉首尾空白：`Alice` 与全角 `Ａlice` 都是 `alice`，重音字母保留（`josé` 与 `jose` 是两个账户）。
/// 写入、查找与限流桶都只看这个结果，MySQL 上 `fly_users` 按 `utf8mb4_bin` 建，各后端结论相同。
pub(crate) fn normalized(username: &str) -> String {
    let folded: String = username.nfkc().collect::<String>().to_lowercase();
    folded.trim().to_owned()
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
