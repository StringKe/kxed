#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_core::crypto::fuzz_entry::signed_token(data);
});
