#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed::fuzz_entry::ws_handshake_parse(data);
});
