//! 集群一致键的指纹：`config check` 逐键列出，运行期把全部指纹合成一个摘要经 gossip 与对端比对。

use kxed_core::ConfigRepository;

/// 每个登记键的完整路径与取值指纹（取值文本的 blake3 前 16 位十六进制）。
/// 读过的 section 会被算作应用自用，调用方要在未认领与未注册 owner 的判定之后调用。
pub fn cluster_consistent_fingerprints(repository: &ConfigRepository) -> Vec<(String, String)> {
    kxed_core::section_checks()
        .into_iter()
        .flat_map(|check| check.cluster_values(repository))
        .map(|(path, value)| (path, fingerprint(&value)))
        .collect()
}

/// 按路径排序后合成：登记的提交顺序取决于链接，同一份源码与配置的两次构建摘要仍相同。
pub fn cluster_consistent_digest(fingerprints: &[(String, String)]) -> u64 {
    let mut sorted: Vec<&(String, String)> = fingerprints.iter().collect();
    sorted.sort();
    let mut hasher = blake3::Hasher::new();
    for (path, fingerprint) in sorted {
        hasher.update(path.as_bytes());
        hasher.update(b"=");
        hasher.update(fingerprint.as_bytes());
        hasher.update(b"\n");
    }
    let mut digest = [0u8; 8];
    digest.copy_from_slice(&hasher.finalize().as_bytes()[..8]);
    u64::from_be_bytes(digest)
}

/// 环境变量里的标量总是文本，文件里可能是数字或布尔；按文本取指纹，同一取值在不同来源下指纹相同。
fn fingerprint(value: &serde_json::Value) -> String {
    let text = match value {
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    blake3::hash(text.as_bytes()).to_hex()[..16].to_owned()
}

#[cfg(test)]
mod tests {
    use super::cluster_consistent_digest;

    #[test]
    fn the_digest_ignores_registration_order_and_follows_every_fingerprint() {
        let pair = |path: &str, fingerprint: &str| (path.to_owned(), fingerprint.to_owned());
        let forward = [pair("a.x", "01"), pair("b.y", "02")];
        let reversed = [pair("b.y", "02"), pair("a.x", "01")];
        let changed = [pair("a.x", "01"), pair("b.y", "03")];
        assert_eq!(
            cluster_consistent_digest(&forward),
            cluster_consistent_digest(&reversed)
        );
        assert_ne!(
            cluster_consistent_digest(&forward),
            cluster_consistent_digest(&changed)
        );
    }
}
