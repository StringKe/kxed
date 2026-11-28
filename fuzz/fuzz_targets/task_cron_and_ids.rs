#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_runtime::task::fuzz_entry::cron_and_ids(data);
});
