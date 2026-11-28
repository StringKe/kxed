fn main() {
    let manifest = tauri_build::AppManifest::new().commands(&kxed_tauri::COMMANDS);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
        .expect("tauri-build runs");
}
