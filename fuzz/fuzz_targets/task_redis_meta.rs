#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_task::fuzz_entry::redis_meta(data);
});
