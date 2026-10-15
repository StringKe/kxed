use crate::support::jwt::Signer;
use anyhow::{bail, Context, Result};
use std::path::PathBuf;

/// `cargo xtask full-backend-token [--jwt-key-file <path>] [--user <subject>]`：
/// 缺省用 local overlay 的演示密钥签发 operator token，`--user` 签发只能绑定该 uid 的普通 token。
pub fn run(args: Vec<String>) -> Result<()> {
    let mut key_file = None;
    let mut user = None;
    let mut arguments = args.into_iter();
    while let Some(argument) = arguments.next() {
        let mut value = || {
            arguments
                .next()
                .with_context(|| format!("{argument} requires a value"))
        };
        match argument.as_str() {
            "--jwt-key-file" => key_file = Some(PathBuf::from(value()?)),
            "--user" => user = Some(value()?),
            _ => bail!("unknown full-backend-token option: {argument}"),
        }
    }
    let signer = match key_file {
        Some(path) => Signer::from_file(&path)?,
        None => Signer::local_example()?,
    };
    let token = match user {
        Some(subject) => signer.user(&subject)?,
        None => signer.operator()?,
    };
    println!("{token}");
    Ok(())
}
