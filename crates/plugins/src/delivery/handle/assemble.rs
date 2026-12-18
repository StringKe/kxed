use crate::delivery::crypto::sha256_hex;
use crate::delivery::{
    BundleRelease, DeliveryManifest, DeliveryManifestBundle, DeliveryManifestNotesEntry,
    DeliveryManifestPack, PackRelease, RuntimePlatformAsset, RuntimeRelease,
};
use std::collections::BTreeMap;

pub(super) fn assemble_manifest(
    pkg: Option<BundleRelease>,
    release: Option<RuntimeRelease>,
    active_packs: Vec<PackRelease>,
) -> DeliveryManifest {
    let (version, build, notes, raw_localized, published_at, platforms) = match (&release, &pkg) {
        (Some(rel), Some(p)) if p.build >= rel.build => (
            p.version.clone(),
            p.build,
            p.notes.clone().or_else(|| rel.notes.clone()),
            if !p.localized_notes.is_empty() {
                p.localized_notes.clone()
            } else {
                rel.localized_notes.clone()
            },
            p.created_at_ms,
            rel.platforms.clone(),
        ),
        (Some(rel), _) => (
            rel.version.clone(),
            rel.build,
            rel.notes.clone(),
            rel.localized_notes.clone(),
            rel.created_at_ms,
            rel.platforms.clone(),
        ),
        (None, Some(p)) => (
            p.version.clone(),
            p.build,
            p.notes.clone(),
            p.localized_notes.clone(),
            p.created_at_ms,
            BTreeMap::<String, RuntimePlatformAsset>::new(),
        ),
        (None, None) => {
            let newest = active_packs
                .iter()
                .max_by_key(|p| p.created_at_ms)
                .expect("active_packs non-empty");
            (
                newest.version.clone(),
                newest.build,
                None,
                BTreeMap::new(),
                newest.created_at_ms,
                BTreeMap::new(),
            )
        }
    };

    let mut localized_notes = BTreeMap::new();
    for (locale, content) in &raw_localized {
        localized_notes.insert(
            locale.clone(),
            DeliveryManifestNotesEntry {
                url: format!("notes.{locale}.md"),
                sha256: sha256_hex(content.as_bytes()),
            },
        );
    }

    let package = pkg.map(|p| DeliveryManifestBundle {
        format: p.bundle_format,
        url: format!("assets/{}", p.file_name),
        sha256: p.sha256,
        size: p.size_bytes,
        build: p.build,
        min_runtime: p.min_runtime,
        release_key_id: p.release_key_id,
    });

    let mut packs = BTreeMap::new();
    for p in active_packs {
        packs.insert(
            p.pack_id.clone(),
            DeliveryManifestPack {
                manifest_url: format!("packs/{}/pack.json", p.pack_id),
                url: format!("packs/{}/assets/{}", p.pack_id, p.file_name),
                version: p.version,
                build: p.build,
                min_shell_build: p.min_shell_build,
                sha256: p.sha256,
                size: p.size_bytes,
                entry: p.entry,
                permissions: p.permissions,
            },
        );
    }

    DeliveryManifest {
        version,
        build,
        notes,
        localized_notes,
        package,
        platforms,
        packs,
        published_at,
    }
}
