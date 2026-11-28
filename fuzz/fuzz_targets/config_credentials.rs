#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_core::credentials_fuzz_entry::credentials(data);
});
