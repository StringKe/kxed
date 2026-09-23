pub(crate) mod fixtures;
mod hardening;
mod helpers;
mod operations;
mod rollout;
mod routes;
mod services;
mod workloads;

use anyhow::{bail, Context, Result};
use helpers::{boolean, contract, display_name, integer, one, sequence, text};
use serde::Deserialize;
use serde_yaml_ng::Value;
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read};

pub fn run(overlay: &str) -> Result<()> {
    let mut source = String::new();
    io::stdin()
        .read_to_string(&mut source)
        .context("could not read rendered YAML from stdin")?;
    let documents = parse_documents(&source, "stdin")?;

    validate_namespaces(&documents)?;
    validate_labels(&documents)?;
    validate_mesh(&documents)?;
    validate_network_policy(&documents)?;
    workloads::validate(&documents, overlay)?;
    routes::validate(&documents, overlay)?;

    println!("PASS: {overlay} satisfies the deployment contract");
    Ok(())
}

pub fn parse_files(paths: &[String]) -> Result<()> {
    if paths.is_empty() {
        bail!("yaml-parse requires at least one path");
    }
    for path in paths {
        let source =
            fs::read_to_string(path).with_context(|| format!("could not read YAML file {path}"))?;
        parse_documents(&source, path)?;
    }
    Ok(())
}

fn parse_documents(source: &str, label: &str) -> Result<Vec<Value>> {
    let mut documents = Vec::new();
    for document in serde_yaml_ng::Deserializer::from_str(source) {
        let value =
            Value::deserialize(document).with_context(|| format!("invalid YAML in {label}"))?;
        if !value.is_null() {
            documents.push(value);
        }
    }
    Ok(documents)
}

fn validate_namespaces(documents: &[Value]) -> Result<()> {
    for document in documents {
        let kind = text(document, &["kind"])
            .ok_or_else(|| anyhow::anyhow!("document kind must be a string"))?;
        let namespace = helpers::at(document, &["metadata", "namespace"]);
        if matches!(kind, "GatewayClass" | "Namespace") {
            contract(
                namespace.is_none_or(Value::is_null),
                format!("{kind} must not have metadata.namespace"),
            )?;
        } else {
            contract(
                namespace.and_then(Value::as_str) == Some("kxed"),
                format!("{kind}/{} must use namespace kxed", display_name(document)),
            )?;
        }
    }
    Ok(())
}

fn validate_labels(documents: &[Value]) -> Result<()> {
    for document in documents {
        validate_label_maps(document)?;
    }
    Ok(())
}

fn validate_label_maps(value: &Value) -> Result<()> {
    match value {
        Value::Mapping(mapping) => {
            for (key, child) in mapping {
                let key = key.as_str().unwrap_or_default();
                let direct_selector = key == "selector"
                    && child.as_mapping().is_some_and(|labels| {
                        labels.values().all(|value| value.as_str().is_some())
                    });
                if matches!(key, "labels" | "matchLabels") || direct_selector {
                    validate_label_map(child)?;
                }
                validate_label_maps(child)?;
            }
        }
        Value::Sequence(sequence) => {
            for child in sequence {
                validate_label_maps(child)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn validate_label_map(value: &Value) -> Result<()> {
    let labels = value
        .as_mapping()
        .ok_or_else(|| anyhow::anyhow!("labels must be a mapping"))?;
    for (key, value) in labels {
        let key = key
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("label key must be a string"))?;
        let value = value
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("label value must be a string"))?;
        contract(
            !has_execution_type(key) && !has_execution_type(value),
            format!("{key}={value} must not encode an execution type"),
        )?;
    }
    Ok(())
}

fn has_execution_type(value: &str) -> bool {
    value
        .split(|character: char| !character.is_ascii_alphanumeric())
        .any(|part| {
            matches!(
                part.to_ascii_lowercase().as_str(),
                "role" | "gateway" | "worker"
            )
        })
}

fn validate_mesh(documents: &[Value]) -> Result<()> {
    let mesh = one(documents, "Service", "kxed-mesh")?;
    contract(
        text(mesh, &["spec", "clusterIP"]) == Some("None"),
        "kxed-mesh must be headless",
    )?;
    contract(
        boolean(mesh, &["spec", "publishNotReadyAddresses"]) == Some(false),
        "kxed-mesh must not publish unready addresses",
    )?;
    let mut ports = BTreeMap::new();
    for port in sequence(mesh, &["spec", "ports"], "kxed-mesh ports")? {
        let number = integer(port, &["port"])
            .ok_or_else(|| anyhow::anyhow!("kxed-mesh port must be an integer"))?;
        let protocol = text(port, &["protocol"])
            .ok_or_else(|| anyhow::anyhow!("kxed-mesh protocol must be a string"))?;
        ports.insert(number, protocol);
    }
    let expected = BTreeMap::from([(7900, "TCP"), (7901, "UDP")]);
    contract(
        ports == expected,
        "kxed-mesh must expose only private Fabric TCP and gossip UDP",
    )
}

fn validate_network_policy(documents: &[Value]) -> Result<()> {
    let policy = one(documents, "NetworkPolicy", "kxed-ingress")?;
    let ingress = sequence(
        policy,
        &["spec", "ingress"],
        "NetworkPolicy/kxed-ingress ingress",
    )?;
    let mut fabric_rule = None;
    for rule in ingress {
        let mut ports =
            helpers::sequence_or_empty(rule, "ports", "NetworkPolicy/kxed-ingress rule ports")?
                .iter()
                .map(|port| {
                    integer(port, &["port"]).ok_or_else(|| {
                        anyhow::anyhow!("NetworkPolicy/kxed-ingress port must be an integer")
                    })
                })
                .collect::<Result<Vec<_>>>()?;
        ports.sort();
        if ports == [7900, 7901] {
            fabric_rule = Some(rule);
            break;
        }
    }
    contract(
        fabric_rule.is_some(),
        "NetworkPolicy must contain a Fabric-only ingress rule",
    )?;
    let peers = helpers::sequence_or_empty(
        fabric_rule.expect("presence checked"),
        "from",
        "Fabric ingress peers",
    )?;
    contract(
        peers.len() == 1,
        "Fabric ingress must have one restricted peer selector",
    )?;
    contract(
        text(
            &peers[0],
            &["podSelector", "matchLabels", "app.kubernetes.io/name"],
        ) == Some("kxed-full-backend"),
        "Fabric ingress must only accept same-namespace kxed application Pods",
    )
}
