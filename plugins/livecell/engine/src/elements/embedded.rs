use super::element::{
    boolean_attribute, container_element, number_attribute, text_attribute, void_element,
};

container_element!(HtmlPicture, "picture");
container_element!(HtmlIframe, "iframe");
container_element!(HtmlVideo, "video");
container_element!(HtmlAudio, "audio");
container_element!(HtmlMap, "map");
container_element!(HtmlObject, "object");
container_element!(HtmlCanvas, "canvas");
void_element!(HtmlImg, "img");
void_element!(HtmlSource, "source");
void_element!(HtmlTrack, "track");
void_element!(HtmlArea, "area");
void_element!(HtmlEmbed, "embed");

impl HtmlImg {
    text_attribute!(src, "src");
    text_attribute!(alt, "alt");
    text_attribute!(srcset, "srcset");
    text_attribute!(sizes, "sizes");
    text_attribute!(loading, "loading");
    number_attribute!(width, "width", u32);
    number_attribute!(height, "height", u32);
}

impl HtmlSource {
    text_attribute!(src, "src");
    text_attribute!(r#type, "type");
    text_attribute!(srcset, "srcset");
    text_attribute!(sizes, "sizes");
    text_attribute!(media, "media");
}

impl HtmlTrack {
    text_attribute!(kind, "kind");
    text_attribute!(src, "src");
    text_attribute!(srclang, "srclang");
    text_attribute!(label, "label");
    boolean_attribute!(default_track, "default");
}

impl HtmlArea {
    text_attribute!(alt, "alt");
    text_attribute!(coords, "coords");
    text_attribute!(shape, "shape");
    text_attribute!(href, "href");
    text_attribute!(target, "target");
    text_attribute!(rel, "rel");
    text_attribute!(download, "download");
}

impl HtmlEmbed {
    text_attribute!(src, "src");
    text_attribute!(r#type, "type");
    number_attribute!(width, "width", u32);
    number_attribute!(height, "height", u32);
}

impl HtmlIframe {
    text_attribute!(src, "src");
    text_attribute!(srcdoc, "srcdoc");
    text_attribute!(name, "name");
    text_attribute!(sandbox, "sandbox");
    text_attribute!(allow, "allow");
    text_attribute!(loading, "loading");
    text_attribute!(referrerpolicy, "referrerpolicy");
    number_attribute!(width, "width", u32);
    number_attribute!(height, "height", u32);
    boolean_attribute!(allowfullscreen, "allowfullscreen");
}

impl HtmlVideo {
    text_attribute!(src, "src");
    text_attribute!(poster, "poster");
    text_attribute!(preload, "preload");
    number_attribute!(width, "width", u32);
    number_attribute!(height, "height", u32);
    boolean_attribute!(controls, "controls");
    boolean_attribute!(autoplay, "autoplay");
    boolean_attribute!(r#loop, "loop");
    boolean_attribute!(muted, "muted");
    boolean_attribute!(playsinline, "playsinline");
}

impl HtmlAudio {
    text_attribute!(src, "src");
    text_attribute!(preload, "preload");
    boolean_attribute!(controls, "controls");
    boolean_attribute!(autoplay, "autoplay");
    boolean_attribute!(r#loop, "loop");
    boolean_attribute!(muted, "muted");
}

impl HtmlMap {
    text_attribute!(name, "name");
}

impl HtmlObject {
    text_attribute!(data_url, "data");
    text_attribute!(r#type, "type");
    text_attribute!(name, "name");
    number_attribute!(width, "width", u32);
    number_attribute!(height, "height", u32);
}

impl HtmlCanvas {
    number_attribute!(width, "width", u32);
    number_attribute!(height, "height", u32);
}
