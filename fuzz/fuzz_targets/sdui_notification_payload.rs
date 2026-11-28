#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_livecell::sdui::fuzz_entry::notification_payload(data);
});
