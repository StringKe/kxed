use kxed_view::{
    prelude::*,
    render::{DispatchOutcome, Event},
};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

struct CountingAlloc;

thread_local! {
    static TRACKING: Cell<bool> = const { Cell::new(false) };
    static ALLOC_CALLS: Cell<usize> = const { Cell::new(0) };
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

#[allow(unsafe_code)]
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        TRACKING.with(|tracking| {
            if tracking.get() {
                ALLOC_CALLS.with(|calls| calls.set(calls.get() + 1));
            }
        });
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        TRACKING.with(|tracking| {
            if tracking.get() {
                ALLOC_CALLS.with(|calls| calls.set(calls.get() + 1));
            }
        });
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

fn measure_allocs(f: impl FnOnce()) -> usize {
    ALLOC_CALLS.with(|calls| calls.set(0));
    TRACKING.with(|tracking| tracking.set(true));
    f();
    TRACKING.with(|tracking| tracking.set(false));
    ALLOC_CALLS.with(Cell::get)
}

#[test]
fn string_keyed_plain_list_ssr_performs_zero_heap_allocations() {
    assert!(
        measure_allocs(|| {
            std::hint::black_box(vec![1u8; 64]);
        }) > 0
    );
    let n = 1_000usize;
    let rows: Vec<(u64, String)> = (0..n).map(|id| (id as u64, id.to_string())).collect();
    let rows = rows.as_slice();

    for clean in [true, false] {
        let mut uint_buf = HtmlBuffer::with_capacity(160 * n);
        let mut uint_assets = AssetCollector::new();
        let mut uint_sink = if clean {
            RenderSink::ssr_clean(&mut uint_buf, &mut uint_assets)
        } else {
            RenderSink::new(&mut uint_buf, &mut uint_assets)
        };
        let uint_allocs = measure_allocs(|| {
            view! {
                <ul>@for r in rows key=r.0 {<li>{r.1.as_str()}</li>}</ul>
            }
            .render_to(&mut uint_sink);
        });
        let expected = uint_buf.into_string();

        let mut str_buf = HtmlBuffer::with_capacity(160 * n);
        let mut str_assets = AssetCollector::new();
        let mut str_sink = if clean {
            RenderSink::ssr_clean(&mut str_buf, &mut str_assets)
        } else {
            RenderSink::new(&mut str_buf, &mut str_assets)
        };
        let str_allocs = measure_allocs(|| {
            view! {
                <ul>@for r in rows key=r.1.as_str() {<li>{r.1.as_str()}</li>}</ul>
            }
            .render_to(&mut str_sink);
        });

        assert_eq!(str_buf.into_string(), expected);
        assert_eq!(uint_allocs, 0);
        assert_eq!(
            str_allocs, 0,
            "clean={clean} string-keyed @for must not allocate"
        );
    }

    // 对照：字符串键列表内含动态子视图事件时仍精准保留完整事件路径
    let mut rt = ScopedRuntime::new();
    with_runtime(&mut rt, || {
        let hit = signal(String::new());
        let items = [("alpha", "A"), ("beta", "B")];
        let v = view! {
            <ul>
                @for (k, label) in items key=k {
                    <li>
                        {view! { <button on:click=move || { hit.set(k.to_owned()); }>{label}</button> }}
                    </li>
                }
            </ul>
        };
        let html = v.render_to_string();
        let ids: Vec<u32> = html
            .split("data-kx-on-click=\"")
            .skip(1)
            .map(|s| s.split('"').next().unwrap().parse::<u32>().unwrap())
            .collect();
        assert_eq!(ids.len(), 2);
        assert_ne!(ids[0], ids[1]);
        assert_eq!(
            v.dispatch_event_checked(ids[1], &Event::click()),
            DispatchOutcome::Handled
        );
        assert_eq!(hit.get(), "beta");
    });
}
