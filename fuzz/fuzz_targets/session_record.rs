#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_fuzz::session::session_record(data);
});
