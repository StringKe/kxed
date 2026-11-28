#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_plugins::auth::fuzz_entry::stored_session(data);
});
