#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_plugin_session::fuzz_entry::reissue(data);
});
