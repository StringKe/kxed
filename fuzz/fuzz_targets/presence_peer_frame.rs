#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_presence::fuzz_entry::peer_frame(data);
});
