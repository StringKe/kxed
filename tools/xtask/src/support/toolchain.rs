use anyhow::{Context, Result};

pub fn parse_channel(toolchain: &str, label: &str) -> Result<String> {
    let table = toml::from_str::<toml::Table>(toolchain)
        .with_context(|| format!("{label} is not valid TOML"))?;
    table
        .get("toolchain")
        .and_then(|toolchain| toolchain.get("channel"))
        .and_then(toml::Value::as_str)
        .filter(|channel| !channel.is_empty())
        .map(str::to_owned)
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
        assert_eq!(
            parse_channel(
                "[toolchain]\nchannel = \"1.98.1\" # pinned\ncomponents = [\"rustfmt\"]\n",
                "root"
            )
            .unwrap(),
            "1.98.1"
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
