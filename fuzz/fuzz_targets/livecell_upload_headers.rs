#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_plugin_livecell::fuzz_entry::upload_headers(data);
});
