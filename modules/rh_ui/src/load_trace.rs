//! Dev-only, opt-in scope for one synchronous Cook or full load on the current thread.
use std::cell::RefCell;
use web_time::Instant;
type Parts = Vec<(&'static str, u64)>;
thread_local! {static TRACE:RefCell<Option<(Instant,Parts)>>=const{RefCell::new(None)};}
pub(crate) fn mark(stage: &'static str) {
    TRACE.with_borrow_mut(|trace| {
        if let Some((from, parts)) = trace {
            let now = Instant::now();
            parts.push((stage, now.duration_since(*from).as_nanos() as u64));
            *from = now;
        }
    })
}
/// Returns output, non-overlapping stage durations, and the outer elapsed time (ns).
pub fn measure_ui_load<T>(f: impl FnOnce() -> T) -> (T, Parts, u64) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            TRACE.take();
        }
    }
    let parts = Vec::with_capacity(20);
    let start = TRACE.with_borrow_mut(|trace| {
        assert!(trace.is_none(), "nested load measurement");
        let start = Instant::now();
        *trace = Some((start, parts));
        start
    });
    let _reset = Reset;
    let out = f();
    let end = Instant::now();
    let (last, mut parts) = TRACE.take().unwrap();
    parts.push(("tail", end.duration_since(last).as_nanos() as u64));
    (out, parts, end.duration_since(start).as_nanos() as u64)
}
