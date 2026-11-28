#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_fuzz::wire::presence_topic_members(data);
});
