use kxed::prelude::*;

#[derive(Deserialize, ConfigSection)]
#[serde(deny_unknown_fields)]
#[config(check = check_stack)]
pub struct StackConfig {
    #[config(default = "kxed plugin stack")]
    pub name: String,
    #[config(default = false)]
    pub demo_token_issuer: bool,
}

fn check_stack(config: &StackConfig) -> Result<(), String> {
    if config.name.trim().is_empty() || config.name.len() > 100 {
        return Err("name must contain between 1 and 100 bytes".into());
    }
    Ok(())
}
