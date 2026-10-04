#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_fabric::fuzz_entry::handshake(data);
});
