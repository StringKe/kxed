#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    kxed_plugin_object_store::fuzz_entry::image_variant(data);
});
