use anyhow::{Context, Result};

/// toolchain 文件只需要 `channel` 一项，按行读取即可，不为此引入 toml 解析依赖。
pub fn parse_channel(toolchain: &str, label: &str) -> Result<String> {
    toolchain
        .lines()
        .filter_map(|line| line.trim().strip_prefix("channel"))
        .filter_map(|rest| rest.trim_start().strip_prefix('='))
        .map(|value| value.trim().trim_matches('"').to_string())
        .find(|channel| !channel.is_empty())
        .with_context(|| format!("{label} has no channel"))
}

#[cfg(test)]
mod tests {
    use super::parse_channel;

    #[test]
    fn the_channel_is_read_from_either_toolchain_file() {
        assert_eq!(
            parse_channel(
                "[toolchain]\nchannel = \"1.98.1\"\nprofile = \"minimal\"\n",
                "root"
            )
            .unwrap(),
            "1.98.1"
        );
        assert_eq!(
            parse_channel("[toolchain]\nchannel=\"nightly-2026-10-01\"\n", "fuzz").unwrap(),
            "nightly-2026-10-01"
        );
        let error =
            parse_channel("[toolchain]\nchannel = \"\"\n", "fuzz/rust-toolchain.toml").unwrap_err();
        assert!(
            error
                .to_string()
                .contains("fuzz/rust-toolchain.toml has no channel"),
            "{error}"
        );
    }
}
