#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_plugins::security::fuzz_entry::request_host(data);
});
