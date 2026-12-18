use kxed_view::prelude::*;

#[test]
fn direct_text_elements_keep_content_free_of_patch_anchors() {
    for (raw, encoded) in [
        ("", ""),
        ("A", "A"),
        ("x & y", "x &amp; y"),
        ("<b>", "&lt;b&gt;"),
        ("第一行\n第二行", "第一行\n第二行"),
        (" \t ", " \t "),
    ] {
        let plain = PreEscaped(raw);
        let html = view! {
            <div>
                <title>{raw}</title>
                <textarea>{raw}</textarea>
                <script>{plain}</script>
                <style>{plain}</style>
                <p>{raw}</p>
            </div>
        }
        .render_to_string();
        for (tag, want) in [
            ("title", encoded),
            ("textarea", encoded),
            ("script", raw),
            ("style", raw),
        ] {
            let text = html
                .split_once(&format!("<{tag}"))
                .unwrap()
                .1
                .split_once('>')
                .unwrap()
                .1
                .split_once(&format!("</{tag}>"))
                .unwrap()
                .0;
            assert_eq!(text, want, "{tag}, {raw:?}");
        }
        assert!(html.contains(&format!("<!--kx:t-->{encoded}<!--/kx:t-->")));
    }
}
