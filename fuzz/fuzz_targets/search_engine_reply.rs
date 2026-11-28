#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_plugins::search::fuzz_entry::engine_reply(data);
});
