use super::HtmlElement;

define_svg_elements!(
    Svg {
        xmlns,
        viewbox,
        width,
        height,
        x,
        y,
        preserveaspectratio,
        version,
        focusable
    },
    Path { d, pathlength },
    Circle {
        cx,
        cy,
        r,
        pathlength
    },
    Ellipse {
        cx,
        cy,
        rx,
        ry,
        pathlength
    },
    Rect {
        x,
        y,
        width,
        height,
        rx,
        ry,
        pathlength
    },
    Line {
        x1,
        y1,
        x2,
        y2,
        pathlength
    },
    Polyline { points, pathlength },
    Polygon { points, pathlength },
    G,
    Defs,
    LinearGradient {
        x1,
        y1,
        x2,
        y2,
        gradientunits,
        gradienttransform,
        spreadmethod,
        href
    },
    RadialGradient {
        cx,
        cy,
        r,
        fx,
        fy,
        fr,
        gradientunits,
        gradienttransform,
        spreadmethod,
        href
    },
    Stop {
        offset,
        stop_color,
        stop_opacity
    },
    ClipPath { clippathunits },
    Mask {
        x,
        y,
        width,
        height,
        maskunits,
        maskcontentunits,
        mask_type
    },
    Use {
        href,
        x,
        y,
        width,
        height
    },
    Symbol {
        viewbox,
        width,
        height,
        x,
        y,
        preserveaspectratio,
        refx,
        refy
    },
    Text {
        x,
        y,
        dx,
        dy,
        rotate,
        textlength,
        lengthadjust
    },
    Tspan {
        x,
        y,
        dx,
        dy,
        rotate,
        textlength,
        lengthadjust
    },
    ForeignObject {
        x,
        y,
        width,
        height
    },
    Desc,
    Image {
        href,
        x,
        y,
        width,
        height,
        preserveaspectratio,
        crossorigin
    },
    Pattern {
        x,
        y,
        width,
        height,
        viewbox,
        preserveaspectratio,
        patternunits,
        patterncontentunits,
        patterntransform,
        href
    },
    Marker {
        viewbox,
        preserveaspectratio,
        refx,
        refy,
        markerunits,
        markerwidth,
        markerheight,
        orient
    },
    Filter {
        x,
        y,
        width,
        height,
        filterunits,
        primitiveunits
    },
);
