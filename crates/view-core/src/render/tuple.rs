use super::{Event, EventPathSegment, RenderSink, RenderSsr};
use crate::block::DynamicSlot;

macro_rules! impl_tuple_ssr {
    ($first:ident:$index:tt $(, $name:ident:$i:tt)*) => {
        impl<$first: RenderSsr, $($name: RenderSsr),*> RenderSsr for ($first, $($name,)*) {
            #[inline]
            fn render_to(&self, sink: &mut RenderSink<'_>) {
                self.$index.render_in_dynamic_slot($index, sink);
                $(self.$i.render_in_dynamic_slot($i, sink);)*
            }

            #[inline]
            fn may_have_events(&self) -> bool {
                self.$index.may_have_events() $(|| self.$i.may_have_events())*
            }

            fn to_dynamic_slot(&self) -> DynamicSlot {
                let parts: &[&dyn RenderSsr] = &[&self.$index, $(&self.$i),*];
                parts.to_dynamic_slot()
            }

            #[inline]
            fn render_in_dynamic_slot(&self, slot_id: u32, sink: &mut RenderSink<'_>) {
                if self.may_have_events() {
                    sink.with_dynamic_scope(slot_id, |sink| self.render_to(sink));
                } else {
                    self.render_to(sink);
                }
            }

            fn count_event_matches_by_path(&self, segments: &[EventPathSegment], depth: usize, id: u32, matches: &mut u32) {
                let parts: &[&dyn RenderSsr] = &[&self.$index, $(&self.$i),*];
                parts.count_event_matches_by_path(segments, depth, id, matches);
            }

            fn dispatch_event_by_path(&self, segments: &[EventPathSegment], depth: usize, id: u32, event: &Event, dispatched: &mut bool) {
                let parts: &[&dyn RenderSsr] = &[&self.$index, $(&self.$i),*];
                parts.dispatch_event_by_path(segments, depth, id, event, dispatched);
            }
        }
    };
}

impl_tuple_ssr!(A:0);
impl_tuple_ssr!(A:0, B:1);
impl_tuple_ssr!(A:0, B:1, C:2);
impl_tuple_ssr!(A:0, B:1, C:2, D:3);
impl_tuple_ssr!(A:0, B:1, C:2, D:3, E:4);
impl_tuple_ssr!(A:0, B:1, C:2, D:3, E:4, F:5);
impl_tuple_ssr!(A:0, B:1, C:2, D:3, E:4, F:5, G:6);
impl_tuple_ssr!(A:0, B:1, C:2, D:3, E:4, F:5, G:6, H:7);
impl_tuple_ssr!(A:0, B:1, C:2, D:3, E:4, F:5, G:6, H:7, I:8);
impl_tuple_ssr!(A:0, B:1, C:2, D:3, E:4, F:5, G:6, H:7, I:8, J:9);
impl_tuple_ssr!(A:0, B:1, C:2, D:3, E:4, F:5, G:6, H:7, I:8, J:9, K:10);
impl_tuple_ssr!(A:0, B:1, C:2, D:3, E:4, F:5, G:6, H:7, I:8, J:9, K:10, L:11);
