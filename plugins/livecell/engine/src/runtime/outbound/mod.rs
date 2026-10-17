use super::{navigation_target, LivecellLimits, RuntimeError};
use crate::{
    AssetDescriptor, AssetDescriptorSource, Dispatch, Effect, ServerMessage, MAX_BROWSER_ASSETS,
    MAX_BROWSER_ASSET_KEY_BYTES, MAX_BROWSER_DISPATCHES, MAX_BROWSER_DISPATCH_PARAMS,
    MAX_BROWSER_EFFECTS, MAX_BROWSER_EFFECT_KIND_BYTES, MAX_BROWSER_HTML_BYTES,
    MAX_BROWSER_JSON_STRING_BYTES, MAX_BROWSER_RESPONSE_BYTES, MAX_BROWSER_RETURNS,
    MAX_BROWSER_SAFE_INTEGER, MAX_BROWSER_URL_BYTES, MAX_BROWSER_WIRE_FIELD_BYTES,
    PROTOCOL_VERSION,
};

mod json;
use crate::url::{is_content_addressed_asset, is_safe_href};
use json::{check_len, check_text, invalid, serialized_len, JsonBudget};

pub(super) const RESPONSE_RESERVE_BYTES: usize = 4096;

pub(super) fn validate_effect(
    effect: &Effect,
    config: &LivecellLimits,
) -> Result<(), RuntimeError> {
    let mut budget = JsonBudget { nodes: 6 };
    effect_fields(effect, &mut budget, config)?;
    let limit = response_limit(config).saturating_sub(RESPONSE_RESERVE_BYTES);
    serialized_len(effect, limit, "effect bytes").map(|_| ())
}

pub(super) fn validate_assets(
    assets: &[AssetDescriptor],
    config: &LivecellLimits,
) -> Result<(), RuntimeError> {
    check_len(
        assets.len(),
        config.max_assets_per_response.min(MAX_BROWSER_ASSETS),
        "assets per response",
    )?;
    let mut budget = JsonBudget { nodes: 6 };
    for asset in assets {
        asset_fields(asset, &mut budget)?;
    }
    Ok(())
}

pub(super) fn validate_delivery(
    effect: &Effect,
    assets: &[AssetDescriptor],
    config: &LivecellLimits,
) -> Result<usize, RuntimeError> {
    check_len(
        assets.len(),
        config.max_assets_per_response.min(MAX_BROWSER_ASSETS),
        "assets per response",
    )?;
    let mut budget = JsonBudget { nodes: 6 };
    for asset in assets {
        asset_fields(asset, &mut budget)?;
    }
    effect_fields(effect, &mut budget, config)?;
    let limit = response_limit(config).saturating_sub(RESPONSE_RESERVE_BYTES);
    serialized_len(&(assets, effect), limit, "effect delivery bytes")
}

pub(super) fn validate_response(
    response: &ServerMessage,
    config: &LivecellLimits,
) -> Result<usize, RuntimeError> {
    response_fields(response, config)?;
    serialized_len(response, response_limit(config), "response bytes")
}

/// 判定与 `validate_response` 相同，但只序列化一次：整体字节上限在编码结果上比较。
pub(super) fn encode_response(
    response: &ServerMessage,
    config: &LivecellLimits,
) -> Result<Vec<u8>, RuntimeError> {
    response_fields(response, config)?;
    let encoded = serde_json::to_vec(response)
        .map_err(|error| RuntimeError::Serialization(error.to_string()))?;
    check_len(encoded.len(), response_limit(config), "response bytes")?;
    Ok(encoded)
}

fn response_fields(response: &ServerMessage, config: &LivecellLimits) -> Result<(), RuntimeError> {
    let mut budget = JsonBudget::default();
    budget.node(0)?;
    budget.node(1)?;
    if response.version != PROTOCOL_VERSION {
        return invalid("version");
    }
    budget.field(
        &response.page,
        1,
        MAX_BROWSER_WIRE_FIELD_BYTES,
        false,
        "page",
    )?;
    match (&response.connection, &response.csrf) {
        (Some(connection), Some(csrf)) => {
            budget.field(
                connection,
                1,
                MAX_BROWSER_WIRE_FIELD_BYTES,
                false,
                "connection",
            )?;
            budget.field(csrf, 1, MAX_BROWSER_WIRE_FIELD_BYTES, false, "csrf")?;
        }
        (None, None) => {}
        _ => return invalid("connection and csrf"),
    }
    if let Some(event_id) = &response.event_id {
        budget.field(event_id, 1, MAX_BROWSER_WIRE_FIELD_BYTES, false, "event id")?;
    }
    budget.node(1)?;
    if response.revision > MAX_BROWSER_SAFE_INTEGER {
        return invalid("revision");
    }
    response_collections(response, config, &mut budget)?;
    if let Some(error) = &response.error {
        if response.event_id.is_none() {
            return invalid("error event id");
        }
        budget.node(1)?;
        budget.field(
            &error.code,
            2,
            MAX_BROWSER_WIRE_FIELD_BYTES,
            false,
            "error code",
        )?;
        budget.field(
            &error.message,
            2,
            MAX_BROWSER_JSON_STRING_BYTES,
            true,
            "error message",
        )?;
        budget.node(2)?;
        check_len(
            error.operation_index,
            MAX_BROWSER_RETURNS,
            "error operation index",
        )?;
        budget.field(
            &error.target,
            2,
            MAX_BROWSER_WIRE_FIELD_BYTES,
            false,
            "error target",
        )?;
        if let Some(field) = &error.field {
            budget.field(field, 2, MAX_BROWSER_WIRE_FIELD_BYTES, false, "error field")?;
        }
    }
    budget.node(1)?;
    for asset in &response.assets {
        asset_fields(asset, &mut budget)?;
    }
    budget.node(1)?;
    for effect in &response.effects {
        effect_fields(effect, &mut budget, config)?;
    }
    Ok(())
}

fn response_collections(
    response: &ServerMessage,
    config: &LivecellLimits,
    budget: &mut JsonBudget,
) -> Result<(), RuntimeError> {
    check_len(
        response.returns.len(),
        config.max_returns_per_response.min(MAX_BROWSER_RETURNS),
        "returns per response",
    )?;
    check_len(
        response.dispatches.len(),
        config
            .max_dispatches_per_response
            .min(MAX_BROWSER_DISPATCHES),
        "dispatches per response",
    )?;
    check_len(
        response.assets.len(),
        config.max_assets_per_response.min(MAX_BROWSER_ASSETS),
        "assets per response",
    )?;
    check_len(
        response.effects.len(),
        config.max_effects_per_response.min(MAX_BROWSER_EFFECTS),
        "effects per response",
    )?;
    if !response.returns.is_empty() {
        budget.node(1)?;
        for value in &response.returns {
            budget.json(value, 2)?;
        }
    }
    if !response.dispatches.is_empty() {
        budget.node(1)?;
        for dispatch in &response.dispatches {
            dispatch_fields(dispatch, budget)?;
        }
    }
    Ok(())
}

fn dispatch_fields(dispatch: &Dispatch, budget: &mut JsonBudget) -> Result<(), RuntimeError> {
    budget.node(2)?;
    budget.field(
        &dispatch.name,
        3,
        MAX_BROWSER_WIRE_FIELD_BYTES,
        false,
        "dispatch name",
    )?;
    budget.node(3)?;
    check_len(
        dispatch.params.len(),
        MAX_BROWSER_DISPATCH_PARAMS,
        "dispatch params",
    )?;
    for param in &dispatch.params {
        budget.json(param, 4)?;
    }
    budget.node(3)
}

fn effect_fields(
    effect: &Effect,
    budget: &mut JsonBudget,
    config: &LivecellLimits,
) -> Result<(), RuntimeError> {
    budget.node(2)?;
    budget.node(3)?;
    match effect {
        Effect::Morph { target, html } => {
            budget.field(
                target,
                3,
                MAX_BROWSER_WIRE_FIELD_BYTES,
                false,
                "effect target",
            )?;
            budget.field(
                html,
                3,
                config.max_html_bytes.min(MAX_BROWSER_HTML_BYTES),
                true,
                "html bytes",
            )
        }
        Effect::Redirect { url } => {
            budget.field(url, 3, MAX_BROWSER_URL_BYTES, false, "effect url")?;
            validate_http_url(url, "redirect url")
        }
        Effect::Navigate { url } => {
            budget.field(url, 3, MAX_BROWSER_URL_BYTES, false, "effect url")?;
            navigation_target(url)
                .map(|_| ())
                .map_err(|_| RuntimeError::InvalidResponse("navigate url"))
        }
        Effect::Validation { errors } => budget.json(errors, 3),
        Effect::Event { name, payload } => {
            budget.field(name, 3, MAX_BROWSER_WIRE_FIELD_BYTES, false, "effect name")?;
            budget.json(payload, 3)
        }
        // Remount 只由框架合成，reason 是两值枚举，序列化体积固定为两字段。
        Effect::Remount { .. } => Ok(()),
        Effect::Custom { kind, payload } => {
            check_text(kind, MAX_BROWSER_EFFECT_KIND_BYTES, false, "effect kind")?;
            if [
                "morph",
                "redirect",
                "navigate",
                "validation",
                "event",
                "remount",
            ]
            .contains(&kind.as_str())
            {
                return invalid("custom effect kind");
            }
            budget.json(payload, 3)
        }
    }
}

fn asset_fields(asset: &AssetDescriptor, budget: &mut JsonBudget) -> Result<(), RuntimeError> {
    budget.node(2)?;
    budget.node(3)?;
    let (key, source, script) = match asset {
        AssetDescriptor::Style { key, source } => (key, source, false),
        AssetDescriptor::Script { key, source, .. } => (key, source, true),
    };
    budget.field(key, 3, MAX_BROWSER_ASSET_KEY_BYTES, false, "asset key")?;
    asset_source_fields(source, budget)?;
    if script {
        budget.node(3)?;
        budget.node(3)?;
        budget.node(3)?;
    }
    Ok(())
}

fn asset_source_fields(
    source: &AssetDescriptorSource,
    budget: &mut JsonBudget,
) -> Result<(), RuntimeError> {
    budget.node(3)?;
    budget.node(4)?;
    match source {
        AssetDescriptorSource::Remote { url } => {
            budget.field(url, 4, MAX_BROWSER_URL_BYTES, false, "asset url")?;
            validate_http_url(url, "remote asset url")
        }
        AssetDescriptorSource::File { url } => {
            budget.field(url, 4, MAX_BROWSER_URL_BYTES, false, "asset url")?;
            if !is_content_addressed_asset(url) {
                return invalid("asset file url");
            }
            Ok(())
        }
    }
}

fn response_limit(config: &LivecellLimits) -> usize {
    config.max_response_bytes.min(MAX_BROWSER_RESPONSE_BYTES)
}

fn validate_http_url(url: &str, field: &'static str) -> Result<(), RuntimeError> {
    if is_safe_href(url) {
        Ok(())
    } else {
        invalid(field)
    }
}
