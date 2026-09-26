use crate::Html;

mod json_script;
pub(crate) use json_script::json_script;

#[doc(hidden)]
pub fn append_html(output: &mut String, html: &Html) {
    output.push_str(html.as_str());
}

#[macro_export]
macro_rules! html {
    ($($tokens:tt)*) => {{
        let mut output = String::new();
        let assets = &mut $crate::Assets::default();
        $crate::__kxed_html_parts!(output, assets; $($tokens)*);
        $crate::Html::trusted(output).with_assets(assets)
    }};
}

#[doc(hidden)]
#[macro_export]
macro_rules! __kxed_html_parts {
    ($output:ident, $assets:ident;) => {};
    ($output:ident, $assets:ident; @text $value:expr $(, $($rest:tt)*)?) => {{
        $output.push_str(&$crate::escape_text(&$value.to_string()));
        $crate::__kxed_html_parts!($output, $assets; $($($rest)*)?);
    }};
    ($output:ident, $assets:ident; @attr $value:expr $(, $($rest:tt)*)?) => {{
        $output.push_str(&$crate::escape_attribute(&$value.to_string()));
        $crate::__kxed_html_parts!($output, $assets; $($($rest)*)?);
    }};
    ($output:ident, $assets:ident; @html $value:expr $(, $($rest:tt)*)?) => {{
        let html = $value;
        $crate::append_html(&mut $output, &html);
        $assets.extend(html.assets());
        $crate::__kxed_html_parts!($output, $assets; $($($rest)*)?);
    }};
    ($output:ident, $assets:ident; $literal:literal $(, $($rest:tt)*)?) => {{
        $output.push_str($literal);
        $crate::__kxed_html_parts!($output, $assets; $($($rest)*)?);
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_macro_keeps_authored_markup_and_escapes_dynamic_text() {
        let name = "<Admin>";
        let child = Html::trusted("<strong>child</strong>");
        let html = crate::html!("<div>", @text name, @html child, "</div>");
        assert_eq!(
            html.as_str(),
            "<div>&lt;Admin&gt;<strong>child</strong></div>"
        );
    }

    #[test]
    fn html_macro_escapes_quotes_in_attribute_values() {
        let title = "a\" onclick=\"x' <b>";
        let html = crate::html!("<p title=\"", @attr title, "\">", @text "ok", "</p>");
        assert_eq!(
            html.as_str(),
            "<p title=\"a&quot; onclick=&quot;x&#39; &lt;b&gt;\">ok</p>"
        );
    }

    #[test]
    fn style_macro_supports_component_css_without_closing_style_injection() {
        let style = crate::style!(inline: ".counter { color: red; }");
        assert_eq!(style.source.content(), ".counter { color: red; }");
    }

    #[test]
    fn html_macro_keeps_child_asset_metadata() {
        let child = Html::text("child").style(crate::style!(inline: ".child{}"));
        let html = crate::html!("<div>", @html child, "</div>");

        assert_eq!(html.assets().descriptors().len(), 1);
    }
}
