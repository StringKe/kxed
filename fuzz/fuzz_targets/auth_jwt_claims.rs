#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_plugin_auth::fuzz_entry::jwt_claims(data);
});
