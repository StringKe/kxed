#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_runtime::fabric::fuzz_entry::gossip_values(data);
});
