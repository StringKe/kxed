#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_plugins::seaorm::fuzz_entry::keyset_cursor(data);
});
