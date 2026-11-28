#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_plugins::livecell::fuzz_entry::relay_markup(data);
});
