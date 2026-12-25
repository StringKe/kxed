//! `Image` 的比例缩放、裁切、窄容器与加载失败回退样例，供 `/components` 展示与浏览器回归核对几何。

use super::widgets::BROKEN_IMAGE;
use kxed::plugins::livecell::sdui::{Alert, Image, ImageFit, RenderCtx, SchemaRender};
use kxed::view::{View, view};

const TALL_390X844_SVG: &str = "data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSIzOTAiIGhlaWdodD0iODQ0IiB2aWV3Qm94PSIwIDAgMzkwIDg0NCI+PHJlY3Qgd2lkdGg9IjM5MCIgaGVpZ2h0PSI4NDQiIGZpbGw9IiMxZTI5M2IiLz48cmVjdCB4PSI4IiB5PSI4IiB3aWR0aD0iMzc0IiBoZWlnaHQ9IjgyOCIgZmlsbD0ibm9uZSIgc3Ryb2tlPSIjMzhiZGY4IiBzdHJva2Utd2lkdGg9IjE2Ii8+PHJlY3QgeD0iMjQiIHk9IjI0IiB3aWR0aD0iMzQyIiBoZWlnaHQ9IjEyMCIgZmlsbD0iIzIyYzU1ZSIvPjx0ZXh0IHg9IjE5NSIgeT0iOTYiIGZvbnQtZmFtaWx5PSJzYW5zLXNlcmlmIiBmb250LXNpemU9IjQyIiBmb250LXdlaWdodD0iYm9sZCIgZmlsbD0iI2ZmZiIgdGV4dC1hbmNob3I9Im1pZGRsZSI+VE9QIDM5MHg4NDQ8L3RleHQ+PHJlY3QgeD0iMjQiIHk9IjM2MiIgd2lkdGg9IjM0MiIgaGVpZ2h0PSIxMjAiIGZpbGw9IiMzYjgyZjYiLz48dGV4dCB4PSIxOTUiIHk9IjQzNCIgZm9udC1mYW1pbHk9InNhbnMtc2VyaWYiIGZvbnQtc2l6ZT0iNDQiIGZvbnQtd2VpZ2h0PSJib2xkIiBmaWxsPSIjZmZmIiB0ZXh0LWFuY2hvcj0ibWlkZGxlIj5NSURETEU8L3RleHQ+PHJlY3QgeD0iMjQiIHk9IjcwMCIgd2lkdGg9IjM0MiIgaGVpZ2h0PSIxMjAiIGZpbGw9IiNlZjQ0NDQiLz48dGV4dCB4PSIxOTUiIHk9Ijc3MiIgZm9udC1mYW1pbHk9InNhbnMtc2VyaWYiIGZvbnQtc2l6ZT0iNDQiIGZvbnQtd2VpZ2h0PSJib2xkIiBmaWxsPSIjZmZmIiB0ZXh0LWFuY2hvcj0ibWlkZGxlIj5CT1RUT008L3RleHQ+PC9zdmc+";
const TALL_390X844_PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAYYAAANMCAIAAADXDp1JAAAJa0lEQVR42u3UMQnAMBBA0WipikLX6KiY+spYPdlCxmi4g0IKD56CP/xytgmwiSIBYEkAlgRYEoAlAZYEYEmAJQFYEmBJAJYEWBKAJQEElnS8N0CCJQGWBGBJgCUBWBJgSZYEWBJgSZYEWBJgSZYEWBJgSZYEWBKAJQGWBGBJgCUBWBJgSZYEWBJgSZYEWBJgSZYEWBJgSZYEWBKAJQGWBGBJgCUBWBJgSZYEWBJgSZYEWBJgSZYEWBJgSZYEWBKAJQGWBGBJgCUBWBJgSZYEWBJgSZYEWBJgSZYEWBJgSZYEWBKAJQGWBGBJgCUBWBJgSZYEWBJgSZYEWBJgSZYEWBJgSZYEWBKAJQGWBGBJgCUBWBJgSZYEWBJgSZYEWBJgSZYEWBJgSZYEWBKAJQGWBGBJgCUBWBJgSZYEWBJgSZYEWBJgSZYEWBJgSZYEWBKAJQGWBGBJgCUBWBJgSZYEWBJgSZYEWBJgSZYEWBJgSZYEWBKAJQGWBGBJgCUBWBJgSZYEWBJgSZYEWBJgSZYEWBJgSZYEWBKAJQGWBGBJgCUBWBJgSZYEWBJgSZYEWBJgSZYEWBJgSZYEWBKAJQGWBGBJgCUBWBJgSZYEWBJgSZYEWBJgSZYEWBJgSZYEWBKAJQGWBGBJgCUBWBJgSZYEWBJgSZYEWBJgSZYEWBJgSZYEWBKAJQGWBGBJgCUpC1gSYEmWBFgSYEmWBFgSYEmWBFgSYEmWBFgSgCUBlgRgSYAlKQtYEmBJlgRYEmBJlgRYEmBJlgRYEmBJlgRYEoAlAZYEYEmAJckKWBJgSZYEWBJgSZYEWBJgSZYEWBJgSZYEWBKAJQGWBGBJgCVZEmBJgCVZEmBJgCVZEmBJgCVZEmBJgCVZEmBJAJYEWBKAJQGWZEmAJQGWZEmAJQGWZEmAJQGWZEmAJQGWZEmAJQFYEmBJAJYEWJIlAZYEWJIlAZYEWJIlAZYEWJIlAZYEWJIlAZYEYEmAJQFYEmBJlgRYEmBJlgRYEmBJlgRYEmBJlgRYEmBJlgRYEoAlAZYEYEmAJVkSYEmAJVkSYEmAJVkSYEmAJVkSYEkAlgRYEoAlAZYEYEmAJVkSYEmAJVkSYEmAJcWWdD0DIMGSAEsCsCTAkgAsCbAkSwIsCbAkSwIsCbAkSwIsCbAkSwIsCcCSAEsCsCTAkgAsCbAkSwIsCbAkSwIsCbAkSwIsCbAkSwIsCcCSAEsCsCTAkgAsCbAkSwIsCbAkSwIsCbAkSwIsCbAkSwIsCcCSAEsCsCTAkgAsCbAkSwIsCbAkSwIsCbAkSwIsCbAkSwIsCcCSAEsCsCTAkgAsCbAkSwIsCbAkSwIsCbAkSwIsCbAkSwIsCcCSAEsCsCTAkgAsCbAkSwIsCbAkSwIsCbAkSwIsCbAkSwIsCcCSAEsCsCTAkgAsCbAkSwIsCbAkSwIsCbAkSwIsCbAkSwIsCcCSAEsCsCTAkgAsCbAkSwIsCbAkSwIsCbAkSwIsCbAkSwIsCcCSAEsCsCTAkgAsCbAkSwIsCbAkSwIsCbAkSwIsCbAkSwIsCcCSAEsCsCTAkgAsCbAkSwIsCbAkSwIsCbAkSwIsCbAkSwIsCcCSAEsCsCTAkgAsCbAkSwIsCbAkSwIsCbAkSwIsCbAkSwIsCcCSAEsCsCTAkgAsCbAkSwIsCbAkSwIsCbAkSwIsCbAkSwIsCcCSAEsCsCTAkpQFLAmwJEsCLAmwJEsCLAmwJEsCLAmwJEsCLAnAkgBLArAkwJKUBSwJsCRLAiwJsCRLAiwJsCRLAiwJsCRLAiwJwJIASwKwJMCSZAUsCbAkSwIsCbAkSwIsCbAkSwIsCbAkSwIsCcCSAEsCsCTAkiwJsCTAkiwJsCTAkiwJsCTAkiwJsCTAkiwJsCQASwIsCcCSAEuyJMCSAEuyJMCSAEuyJMCSAEuyJMCSAEuyJMCSACwJsCQASwIsyZIASwIsyZIASwIsyZIASwIsyZIASwIsyZIASwKwJMCSACwJsCRLAiwJsCRLAiwJsCRLAiwJsCRLAiwJsCRLAiwJwJIASwKwJMCSLAmwJMCSLAmwJMCSLAmwJMCSLAmwJABLAiwJwJIASwKwJMCSLAmwJMCSLAmwJMCSLAmwJMCSLAmwJABLAiwJwJIASwKwJMCSLAmwJMCSLAmwJMCSgkvqtQIkWBJgSQCWBFgSgCUBlmRJgCUBlmRJgCUBlmRJgCUBlmRJgCUBWBJgSQCWBFgSgCUBlmRJgCUBlmRJgCUBlmRJgCUBlmRJgCUBWBJgSQCWBFgSgCUBlmRJgCUBlmRJgCUBlmRJgCUBlmRJgCUBWBJgSQCWBFgSgCUBlmRJgCUBlmRJgCUBlmRJgCUBlmRJgCUBWBJgSQCWBFgSgCUBlmRJgCUBlmRJgCUBlmRJgCUBlmRJgCUBWBJgSQCWBFgSgCUBlmRJgCUBlmRJgCUBlmRJgCUBlmRJgCUBWBJgSQCWBFgSgCUBlmRJgCUBlmRJgCUBlmRJgCUBlmRJgCUBWBJgSQCWBFgSgCUBlmRJgCUBlmRJgCUBlmRJgCUBlmRJgCUBWBJgSQCWBFgSgCUBlmRJgCUBlmRJgCUBlmRJgCUBlmRJgCUBWBJgSQCWBFgSgCUBlmRJgCUBlmRJgCUBlmRJgCUBlmRJgCUBWBJgSQCWBFgSgCUBlmRJgCUBlmRJgCUBlmRJgCUBlmRJgCUBWBJgSQCWBFgSgCUBlmRJgCUBlmRJgCUBlmRJgCUBlmRJgCUBWBJgSQCWBFiSsoAlAZZkSYAlAZZkSYAlAZZkSYAlAZZkSYAlAVgSYEkAlgRYkrKAJQGWZEmAJQGWZEmAJQGWZEmAJQGWZEmAJQFYEmBJAJYEWJKsgCUBlmRJgCUBlmRJgCUBlmRJgCUBlmRJgCUBWBJgSQCWBFiSJQGWBFiSJQGWBFiSJQGWBFiSJQGWBFiSJQGWBGBJgCUBWBJgSZYEWBJgSZYEWBJgSZYEWBJgSZYEWBJgSZYEWBKAJQGWBGBJgCVZEmBJgCVZEmBJgCVZEmBJgCVZEmBJgCVZEmBJAJYEWBKAJQGWZEmAJQGWZEmAJQGWZEmAJQGWZEmAJQGWZEmAJQFYEmBJAJYEWJIlAZYEWJIlAZYEWJIlAZYEWJIlAZYEYEmAJQFYEmBJAJYEWJIlAZYEWJIlAb9YEsDXLAmwJABLAiwJwJIASwKwJMCSACwJsCQASwIsCcCSAOYCU3rUlubhHWUAAAAASUVORK5CYII=";
const WIDE_2000X200_SVG: &str = "data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSIyMDAwIiBoZWlnaHQ9IjIwMCIgdmlld0JveD0iMCAwIDIwMDAgMjAwIj48cmVjdCB3aWR0aD0iMjAwMCIgaGVpZ2h0PSIyMDAiIGZpbGw9IiMxZTI5M2IiLz48cmVjdCB4PSI2IiB5PSI2IiB3aWR0aD0iMTk4OCIgaGVpZ2h0PSIxODgiIGZpbGw9Im5vbmUiIHN0cm9rZT0iI2Y1OWUwYiIgc3Ryb2tlLXdpZHRoPSIxMiIvPjxyZWN0IHg9IjIwIiB5PSIyMCIgd2lkdGg9IjMwMCIgaGVpZ2h0PSIxNjAiIGZpbGw9IiMyMmM1NWUiLz48dGV4dCB4PSIxNzAiIHk9IjExOCIgZm9udC1mYW1pbHk9InNhbnMtc2VyaWYiIGZvbnQtc2l6ZT0iNTYiIGZvbnQtd2VpZ2h0PSJib2xkIiBmaWxsPSIjZmZmIiB0ZXh0LWFuY2hvcj0ibWlkZGxlIj5MRUZUPC90ZXh0PjxyZWN0IHg9Ijg1MCIgeT0iMjAiIHdpZHRoPSIzMDAiIGhlaWdodD0iMTYwIiBmaWxsPSIjM2I4MmY2Ii8+PHRleHQgeD0iMTAwMCIgeT0iMTE4IiBmb250LWZhbWlseT0ic2Fucy1zZXJpZiIgZm9udC1zaXplPSI0OCIgZm9udC13ZWlnaHQ9ImJvbGQiIGZpbGw9IiNmZmYiIHRleHQtYW5jaG9yPSJtaWRkbGUiPjIwMDB4MjAwPC90ZXh0PjxyZWN0IHg9IjE2ODAiIHk9IjIwIiB3aWR0aD0iMzAwIiBoZWlnaHQ9IjE2MCIgZmlsbD0iI2VmNDQ0NCIvPjx0ZXh0IHg9IjE4MzAiIHk9IjExOCIgZm9udC1mYW1pbHk9InNhbnMtc2VyaWYiIGZvbnQtc2l6ZT0iNTYiIGZvbnQtd2VpZ2h0PSJib2xkIiBmaWxsPSIjZmZmIiB0ZXh0LWFuY2hvcj0ibWlkZGxlIj5SSUdIVDwvdGV4dD48L3N2Zz4=";
const SQUARE_400X400_SVG: &str = "data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHdpZHRoPSI0MDAiIGhlaWdodD0iNDAwIiB2aWV3Qm94PSIwIDAgNDAwIDQwMCI+PHJlY3Qgd2lkdGg9IjQwMCIgaGVpZ2h0PSI0MDAiIGZpbGw9IiMxZTI5M2IiLz48cmVjdCB4PSI4IiB5PSI4IiB3aWR0aD0iMzg0IiBoZWlnaHQ9IjM4NCIgZmlsbD0ibm9uZSIgc3Ryb2tlPSIjYTg1NWY3IiBzdHJva2Utd2lkdGg9IjE2Ii8+PHJlY3QgeD0iNDAiIHk9IjE0MCIgd2lkdGg9IjMyMCIgaGVpZ2h0PSIxMjAiIGZpbGw9IiM4YjVjZjYiLz48dGV4dCB4PSIyMDAiIHk9IjIxNCIgZm9udC1mYW1pbHk9InNhbnMtc2VyaWYiIGZvbnQtc2l6ZT0iNDQiIGZvbnQtd2VpZ2h0PSJib2xkIiBmaWxsPSIjZmZmIiB0ZXh0LWFuY2hvcj0ibWlkZGxlIj40MDB4NDAwPC90ZXh0Pjwvc3ZnPg==";

/// 覆盖极高 PNG/SVG、极宽、正方、Cover、加载失败回退与 160px 窄容器。
pub(super) fn image_samples(ctx: RenderCtx<'_>) -> impl View + '_ {
    view! {
        <div id="image-fit-samples" style="display:flex;flex-wrap:wrap;align-items:flex-start;gap:var(--kxed-space-4)">
            <div data-image-sample="contain-tall-png">
                {ctx.render(
                    Image::make(TALL_390X844_PNG, "Tall PNG poster")
                        .dimensions(224, 168)
                        .fit(ImageFit::Contain)
                        .caption("Tall 390x844 PNG contain")
                        .fallback(Alert::warning("Poster unavailable")),
                )}
            </div>
            <div data-image-sample="contain-tall-svg">
                {ctx.render(
                    Image::make(TALL_390X844_SVG, "Tall SVG poster")
                        .dimensions(224, 168)
                        .fit(ImageFit::Contain)
                        .caption("Tall 390x844 SVG contain")
                        .fallback(Alert::warning("Poster unavailable")),
                )}
            </div>
            <div data-image-sample="contain-wide">
                {ctx.render(
                    Image::make(WIDE_2000X200_SVG, "Wide banner")
                        .dimensions(224, 168)
                        .fit(ImageFit::Contain)
                        .caption("Wide 2000x200 contain"),
                )}
            </div>
            <div data-image-sample="contain-square">
                {ctx.render(
                    Image::make(SQUARE_400X400_SVG, "Square icon")
                        .dimensions(224, 168)
                        .fit(ImageFit::Contain)
                        .caption("Square 400x400 contain"),
                )}
            </div>
            <div data-image-sample="cover-tall">
                {ctx.render(
                    Image::make(TALL_390X844_SVG, "Tall cover poster")
                        .dimensions(224, 168)
                        .fit(ImageFit::Cover)
                        .caption("Tall 390x844 cover"),
                )}
            </div>
            <div data-image-sample="fallback-alert">
                {ctx.render(
                    Image::make(BROKEN_IMAGE, "Broken poster")
                        .dimensions(224, 168)
                        .fit(ImageFit::Contain)
                        .caption("Broken fallback alert")
                        .fallback(Alert::warning("Image failed to load")),
                )}
            </div>
            <div data-image-sample="narrow-contain-tall" style="width:160px;outline:1px dashed var(--kxed-border)">
                {ctx.render(
                    Image::make(TALL_390X844_PNG, "Narrow tall poster")
                        .dimensions(224, 168)
                        .fit(ImageFit::Contain)
                        .caption("Narrow 160px tall")
                        .fallback(Alert::warning("Poster unavailable")),
                )}
            </div>
            <div data-image-sample="narrow-contain-wide" style="width:160px;outline:1px dashed var(--kxed-border)">
                {ctx.render(
                    Image::make(WIDE_2000X200_SVG, "Narrow wide banner")
                        .dimensions(224, 168)
                        .fit(ImageFit::Contain)
                        .caption("Narrow 160px wide"),
                )}
            </div>
        </div>
    }
}
