use super::event::{Event, EventPathSegment};
use super::sink::RenderSink;
use super::ssr::RenderSsr;
use crate::block::DynamicSlot;
use crate::buffer::PreEscaped;
use std::borrow::Cow;
use std::rc::Rc;
use std::sync::Arc;

macro_rules! impl_display_ssr {
    ($($ty:ty),*) => {
        $(
            impl RenderSsr for $ty {
                #[inline]
                fn render_to(&self, sink: &mut RenderSink<'_>) {
                    sink.buf.push_display_escaped(self);
                }

                #[inline]
                fn to_dynamic_slot(&self) -> DynamicSlot {
                    DynamicSlot::Text(self.to_string())
                }
            }
        )*
    };
}

impl_display_ssr!(f32, f64, u128, i128);

impl RenderSsr for char {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        let mut buf = [0u8; 4];
        sink.buf.push_escaped(self.encode_utf8(&mut buf));
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::Text(self.to_string())
    }
}

impl RenderSsr for () {
    #[inline]
    fn render_to(&self, _sink: &mut RenderSink<'_>) {}

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::Text(String::new())
    }
}

impl RenderSsr for Cow<'_, str> {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_escaped(self.as_ref());
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::Text(self.as_ref().to_owned())
    }
}

impl<T: AsRef<str>> RenderSsr for PreEscaped<T> {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        sink.buf.push_raw(self.as_str());
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        DynamicSlot::RawHtml(self.as_str().to_owned())
    }
}

macro_rules! impl_deref_ssr {
    ($($ty:ty),*) => {
        $(
            impl<T: RenderSsr + ?Sized> RenderSsr for $ty {
                #[inline]
                fn render_to(&self, sink: &mut RenderSink<'_>) {
                    (**self).render_to(sink);
                }

                #[inline]
                fn to_dynamic_slot(&self) -> DynamicSlot {
                    (**self).to_dynamic_slot()
                }

                #[inline]
                fn may_have_events(&self) -> bool {
                    (**self).may_have_events()
                }

                #[inline]
                fn render_in_dynamic_slot(&self, slot_id: u32, sink: &mut RenderSink<'_>) {
                    (**self).render_in_dynamic_slot(slot_id, sink);
                }

                #[inline]
                fn count_event_matches_by_path(
                    &self,
                    target_segments: &[EventPathSegment],
                    depth: usize,
                    target_local_id: u32,
                    matches: &mut u32,
                ) {
                    (**self).count_event_matches_by_path(
                        target_segments,
                        depth,
                        target_local_id,
                        matches,
                    );
                }

                #[inline]
                fn dispatch_event_by_path(
                    &self,
                    target_segments: &[EventPathSegment],
                    depth: usize,
                    target_local_id: u32,
                    event: &Event,
                    dispatched: &mut bool,
                ) {
                    (**self).dispatch_event_by_path(
                        target_segments,
                        depth,
                        target_local_id,
                        event,
                        dispatched,
                    );
                }
            }
        )*
    };
}

impl_deref_ssr!(&T, Box<T>, Arc<T>, Rc<T>);

impl<T: RenderSsr> RenderSsr for [T] {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        for (idx, item) in self.iter().enumerate() {
            if item.may_have_events() {
                sink.with_dynamic_scope(idx as u32, |sink| item.render_to(sink));
            } else {
                item.render_to(sink);
            }
        }
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        if self.may_have_events() {
            return DynamicSlot::DynamicList(self.iter().map(RenderSsr::to_dynamic_slot).collect());
        }
        let (mut buf, mut assets) = (
            crate::buffer::HtmlBuffer::new(),
            crate::assets::AssetCollector::new(),
        );
        self.render_to(&mut RenderSink::new(&mut buf, &mut assets));
        DynamicSlot::RawHtml(buf.into_string())
    }

    #[inline]
    fn may_have_events(&self) -> bool {
        self.iter().any(RenderSsr::may_have_events)
    }

    #[inline]
    fn render_in_dynamic_slot(&self, slot_id: u32, sink: &mut RenderSink<'_>) {
        if self.may_have_events() {
            sink.with_dynamic_scope(slot_id, |sink| self.render_to(sink));
        } else {
            self.render_to(sink);
        }
    }

    #[inline]
    fn count_event_matches_by_path(
        &self,
        target_segments: &[EventPathSegment],
        depth: usize,
        target_local_id: u32,
        matches: &mut u32,
    ) {
        if let Some(&EventPathSegment::Dynamic { slot_id }) = target_segments.get(depth) {
            if let Some(item) = self.get(slot_id as usize) {
                item.count_event_matches_by_path(
                    target_segments,
                    depth + 1,
                    target_local_id,
                    matches,
                );
            }
        }
    }

    #[inline]
    fn dispatch_event_by_path(
        &self,
        target_segments: &[EventPathSegment],
        depth: usize,
        target_local_id: u32,
        event: &Event,
        dispatched: &mut bool,
    ) {
        if !*dispatched {
            if let Some(&EventPathSegment::Dynamic { slot_id }) = target_segments.get(depth) {
                if let Some(item) = self.get(slot_id as usize) {
                    item.dispatch_event_by_path(
                        target_segments,
                        depth + 1,
                        target_local_id,
                        event,
                        dispatched,
                    );
                }
            }
        }
    }
}

impl<T: RenderSsr> RenderSsr for Option<T> {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        if let Some(inner) = self {
            inner.render_to(sink);
        }
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        match self {
            Some(inner) => inner.to_dynamic_slot(),
            None => DynamicSlot::Text(String::new()),
        }
    }

    #[inline]
    fn may_have_events(&self) -> bool {
        self.as_ref().is_some_and(RenderSsr::may_have_events)
    }

    #[inline]
    fn render_in_dynamic_slot(&self, slot_id: u32, sink: &mut RenderSink<'_>) {
        if let Some(inner) = self {
            inner.render_in_dynamic_slot(slot_id, sink);
        }
    }

    #[inline]
    fn count_event_matches_by_path(
        &self,
        target_segments: &[EventPathSegment],
        depth: usize,
        target_local_id: u32,
        matches: &mut u32,
    ) {
        if let Some(inner) = self {
            inner.count_event_matches_by_path(target_segments, depth, target_local_id, matches);
        }
    }

    #[inline]
    fn dispatch_event_by_path(
        &self,
        target_segments: &[EventPathSegment],
        depth: usize,
        target_local_id: u32,
        event: &Event,
        dispatched: &mut bool,
    ) {
        if let Some(inner) = self {
            inner.dispatch_event_by_path(
                target_segments,
                depth,
                target_local_id,
                event,
                dispatched,
            );
        }
    }
}

impl<T: RenderSsr> RenderSsr for Vec<T> {
    #[inline]
    fn render_to(&self, sink: &mut RenderSink<'_>) {
        self.as_slice().render_to(sink);
    }

    #[inline]
    fn to_dynamic_slot(&self) -> DynamicSlot {
        self.as_slice().to_dynamic_slot()
    }

    #[inline]
    fn may_have_events(&self) -> bool {
        self.as_slice().may_have_events()
    }

    #[inline]
    fn render_in_dynamic_slot(&self, slot_id: u32, sink: &mut RenderSink<'_>) {
        self.as_slice().render_in_dynamic_slot(slot_id, sink);
    }

    #[inline]
    fn count_event_matches_by_path(
        &self,
        target_segments: &[EventPathSegment],
        depth: usize,
        target_local_id: u32,
        matches: &mut u32,
    ) {
        self.as_slice().count_event_matches_by_path(
            target_segments,
            depth,
            target_local_id,
            matches,
        );
    }

    #[inline]
    fn dispatch_event_by_path(
        &self,
        target_segments: &[EventPathSegment],
        depth: usize,
        target_local_id: u32,
        event: &Event,
        dispatched: &mut bool,
    ) {
        self.as_slice().dispatch_event_by_path(
            target_segments,
            depth,
            target_local_id,
            event,
            dispatched,
        );
    }
}
