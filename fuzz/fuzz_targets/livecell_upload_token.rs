#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_fuzz::text::livecell_upload_token(data);
});
