//! release 防呆预检：严禁 devUrl / server.url / cleartext: true / dev_origin / csp: null / sw.js 泄漏到原生壳发布产物。

use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::fs;
use std::path::Path;

pub fn run_path(path: &Path) -> Result<()> {
    if path.is_dir() {
        validate_native_assets_dir(path)?;
        let tauri_conf = path.join("tauri.conf.json");
        if tauri_conf.is_file() {
            let text = fs::read_to_string(&tauri_conf)?;
            let val: Value = serde_json::from_str(&text)?;
            validate_release_json(&val)?;
        }
        return Ok(());
    }
    let text =
        fs::read_to_string(path).with_context(|| format!("could not read {}", path.display()))?;
    let val: Value = serde_json::from_str(&text)
        .with_context(|| format!("{} is not valid JSON", path.display()))?;
    validate_release_json(&val)
}

pub fn validate_release_json(conf: &Value) -> Result<()> {
    check_no_dev_leak(conf)?;
    if let Some(app) = conf.get("app") {
        let csp = &app["security"]["csp"];
        validate_csp(csp)?;
    } else if let Some(csp) = conf.get("csp") {
        validate_csp(csp)?;
    }
    if let Some(min_sys) = conf
        .get("bundle")
        .and_then(|b| b.get("macOS"))
        .and_then(|m| m.get("minimumSystemVersion"))
    {
        validate_minimum_system(min_sys)?;
    }
    Ok(())
}

fn check_no_dev_leak(value: &Value) -> Result<()> {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                if matches!(k.as_str(), "devUrl" | "dev_origin") && !v.is_null() {
                    bail!("release config must not contain `{k}`: {v}");
                }
                if k == "server" && v.get("url").is_some_and(|u| !u.is_null()) {
                    bail!("release config must not contain `server.url`: {}", v["url"]);
                }
                if k == "cleartext" && v.as_bool() == Some(true) {
                    bail!("release config must not set `cleartext: true`");
                }
                check_no_dev_leak(v)?;
            }
        }
        Value::Array(items) => {
            for item in items {
                check_no_dev_leak(item)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn validate_csp(csp: &Value) -> Result<()> {
    let Some(policy) = csp.as_str() else {
        bail!("release config must set CSP to a non-null policy string, not {csp}");
    };
    if !policy.contains("default-src 'self'") {
        bail!("CSP `{policy}` lacks `default-src 'self'`");
    }
    Ok(())
}

pub fn validate_minimum_system(version: &Value) -> Result<()> {
    let major = version
        .as_str()
        .and_then(|text| text.split('.').next())
        .and_then(|major| major.parse::<u32>().ok());
    match major {
        Some(major) if major >= 14 => Ok(()),
        _ => bail!("bundle.macOS.minimumSystemVersion must be 14.0 or later, not {version}"),
    }
}

pub fn validate_native_assets_dir(dir: &Path) -> Result<()> {
    if !dir.is_dir() {
        bail!("native assets directory does not exist: {}", dir.display());
    }
    scan_no_sw_js(dir)
}

fn scan_no_sw_js(dir: &Path) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_symlink() {
            continue;
        }
        if path.is_dir() {
            scan_no_sw_js(&path)?;
            continue;
        }
        if path.file_name().and_then(|n| n.to_str()) == Some("sw.js") {
            bail!(
                "forbidden Service Worker `sw.js` leaked into native bundle directory: {}",
                path.display()
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn release_preflight_rejects_dev_leaks_null_csp_and_sw_js() {
        assert!(
            validate_release_json(&json!({
                "build": { "devUrl": "http://127.0.0.1:5173" },
                "app": { "security": { "csp": "default-src 'self'" } }
            }))
            .is_err()
        );

        assert!(
            validate_release_json(&json!({
                "server": { "url": "http://192.168.1.10:5173", "cleartext": true }
            }))
            .is_err()
        );

        assert!(
            validate_release_json(&json!({
                "dev_origin": "http://localhost:5173"
            }))
            .is_err()
        );

        assert!(
            validate_release_json(&json!({
                "app": { "security": { "csp": null } }
            }))
            .is_err()
        );

        assert!(validate_release_json(&json!({
            "app": { "security": { "csp": "default-src 'self'; connect-src ipc: http://ipc.localhost" } },
            "bundle": { "macOS": { "minimumSystemVersion": "14.0" } }
        }))
        .is_ok());

        let tmp = tempfile::TempDir::new().unwrap();
        std::fs::write(tmp.path().join("index.html"), "<html/>").unwrap();
        assert!(validate_native_assets_dir(tmp.path()).is_ok());
        std::fs::write(tmp.path().join("sw.js"), "self.skipWaiting()").unwrap();
        assert!(validate_native_assets_dir(tmp.path()).is_err());
    }
}
