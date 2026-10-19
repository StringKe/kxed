#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_plugin_search::fuzz_entry::filter_literal(data);
});
