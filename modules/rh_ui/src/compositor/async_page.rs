//! Bounded preparation for replacing a whole screen. Only the presenter owns the live runtime.
use super::UniversalUiRuntime as Ui;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
};

/// One-shot, scoped to a loader and the target runtime at request time.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UiPageTicket {
    serial: u64,
    owner: u64,
    template: u64,
    config: u64,
    fonts: u64,
}
type Page = Result<Box<Ui>, String>;
type Prepare = Box<dyn FnOnce() -> Page + Send>;

#[derive(Default)]
struct State {
    latest: Option<UiPageTicket>,
    pending: Option<Prepare>,
    ready: Option<(UiPageTicket, Page)>,
    retired: Option<Box<Ui>>,
    stop: bool,
}
#[derive(Default)]
struct Worker {
    state: Mutex<State>,
    wake: Condvar,
}

impl Worker {
    fn run(&self) {
        loop {
            let mut s = self.state.lock().unwrap();
            while !s.stop
                && s.pending.is_none()
                && s.retired.is_none()
                && s.ready.as_ref().is_none_or(|(t, _)| Some(*t) == s.latest)
            {
                s = self.wake.wait(s).unwrap();
            }
            if s.stop {
                return;
            }
            // Never destroy a tree or run user code under the queue lock.
            let retired = s.retired.take();
            let stale = s.ready.take();
            let job = s.pending.take().zip(s.latest);
            drop(s);
            drop((retired, stale));
            if let Some((build, ticket)) = job {
                let page = catch_unwind(AssertUnwindSafe(build))
                    .unwrap_or_else(|_| Err("UI page preparation panicked".into()));
                let mut s = self.state.lock().unwrap();
                if s.latest == Some(ticket) && !s.stop {
                    s.ready = Some((ticket, page));
                }
                drop(s);
            }
        }
    }
}

/// Reuse one loader for all navigation in a surface. At most one job runs and one waits.
/// Dropping it cancels queued work without joining a running setup on the UI thread.
pub struct UiPageLoader(Arc<Worker>);
impl Drop for UiPageLoader {
    fn drop(&mut self) {
        self.0.state.lock().unwrap().stop = true;
        self.0.wake.notify_one();
    }
}
impl UiPageLoader {
    pub fn new() -> std::io::Result<Self> {
        let worker = Arc::new(Worker::default());
        let handle = worker.clone();
        thread::Builder::new()
            .name("rh-ui-page".into())
            .spawn(move || handle.run())?;
        Ok(Self(worker))
    }

    /// Queue an in-memory RHUIB1 asset. A newer request supersedes the previous ticket.
    pub fn request(&mut self, live: &Ui, cooked: Arc<str>) -> UiPageTicket {
        self.request_with(live, cooked, |_| Ok(()))
    }

    /// Setup runs on the worker, before loading. Use it for page-local VM values, fonts,
    /// components, icons and binding overrides. No window or device is owned by the worker.
    /// Registered pure functions and localization providers must support background reads.
    pub fn request_with(
        &mut self,
        live: &Ui,
        cooked: Arc<str>,
        setup: impl FnOnce(&mut Ui) -> Result<(), String> + Send + 'static,
    ) -> UiPageTicket {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let ticket = UiPageTicket {
            serial: NEXT.fetch_add(1, Ordering::Relaxed),
            owner: live.runtime_id,
            template: live.template_generation,
            config: live.page_config_generation,
            fonts: live.atlas.engine.font_revision(),
        };
        let bindings = live.world_bindings.for_new_page();
        let fonts = live.atlas.engine.fork();
        let prefer_gpu_vector = live.atlas.prefer_gpu_vector;
        let env = live.env.clone();
        let dpi = live.dpi_scale;
        let tier = live.quality_tier;
        let stylesheet = live.stylesheet.clone();
        let locale = live.loc_service.clone();
        let rtl = live.force_rtl;
        let pseudo = live.pseudo_loc_scale;
        let presented = live.presented_pointer_frame.is_some();
        let paints = live.collect_pointer_paints;
        let stencil = live.collect_resolved_stencil_clips;
        let graphs = live.allow_graph_textures;
        let job = Box::new(move || {
            if !cooked.starts_with(crate::world_binding::MAGIC) {
                return Err("expected cooked RHUIB1 page".into());
            }
            let mut page = Box::new(Ui::new_with_text_engine(
                env.viewport_w,
                env.viewport_h,
                fonts,
            ));
            page.atlas.prefer_gpu_vector = prefer_gpu_vector;
            page.env = env;
            page.template_generation = ticket.template;
            page.world_bindings = bindings;
            page.dpi_scale = dpi;
            page.quality_tier = tier;
            page.stylesheet = stylesheet;
            page.loc_service = locale;
            page.force_rtl = rtl;
            page.pseudo_loc_scale = pseudo;
            page.collect_pointer_paints = paints;
            page.collect_resolved_stencil_clips = stencil;
            page.allow_graph_textures = graphs;
            if presented {
                page.use_presented_pointer_frames();
            }
            setup(&mut page)?;
            page.hot_reload_rhui(&cooked)?;
            if page.world_stats().failed != 0 {
                return Err("UI page binding failed during preparation".into());
            }
            Ok(page)
        });
        let mut s = self.0.state.lock().unwrap();
        s.latest = Some(ticket);
        let discarded = s.pending.replace(job);
        drop(s);
        self.0.wake.notify_one();
        drop(discarded);
        ticket
    }

    pub fn cancel(&mut self, t: UiPageTicket) -> bool {
        let mut s = self.0.state.lock().unwrap();
        if s.latest != Some(t) {
            return false;
        }
        s.latest = None;
        let discarded = s.pending.take();
        drop(s);
        self.0.wake.notify_one();
        drop(discarded);
        true
    }

    /// True for a completed preparation, including a deferred error.
    pub fn is_ready(&self, t: UiPageTicket) -> bool {
        let s = self.0.state.lock().unwrap();
        s.latest == Some(t) && s.ready.as_ref().is_some_and(|(ticket, _)| *ticket == t)
    }

    /// Call once per frame until true. False leaves the live page interactive.
    /// The callback receives the final packet (including current World values). Return Ok
    /// only on acceptance; errors consume the ticket and preserve all old UI state.
    pub fn try_publish(
        &mut self,
        live: &mut Ui,
        t: UiPageTicket,
        submit: impl FnOnce(&Ui) -> Result<(), String>,
    ) -> Result<bool, String> {
        self.try_publish_with_view(live, t, None, submit)
    }

    /// As above, with camera inputs for projected widgets. Never resample after submission.
    pub fn try_publish_with_view(
        &mut self,
        live: &mut Ui,
        t: UiPageTicket,
        view: Option<&dyn crate::UiViewInputs>,
        submit: impl FnOnce(&Ui) -> Result<(), String>,
    ) -> Result<bool, String> {
        let mut s = self.0.state.lock().unwrap();
        if s.latest != Some(t) {
            return Err("stale UI page ticket".into());
        }
        if s.ready.as_ref().is_none_or(|(ticket, _)| *ticket != t) {
            return Ok(false);
        }
        s.latest = None;
        let (_, result) = s.ready.take().unwrap();
        drop(s);
        let mut page = result?;
        let publish = || -> Result<(), String> {
            let a = &live.env.safe_area;
            let b = &page.env.safe_area;
            if live.runtime_id != t.owner
                || live.template_generation != t.template
                || live.page_config_generation != t.config
                || live.atlas.engine.font_revision() != t.fonts
                || live.logical_viewport() != page.logical_viewport()
                || live.dpi_scale != page.dpi_scale
                || live.quality_tier != page.quality_tier
                || [a.left, a.top, a.right, a.bottom] != [b.left, b.top, b.right, b.bottom]
                || live.presented_pointer_frame.is_some() != page.presented_pointer_frame.is_some()
                || live.allow_graph_textures != page.allow_graph_textures
            {
                return Err("UI page target changed during preparation".into());
            }
            // No live mutation or GPU work before the last incremental World poll.
            page.build_frame_with_view(0., view);
            if page.world_stats().failed != 0 {
                return Err("UI page binding failed at publication".into());
            }
            submit(&page)?;
            if let Some(frame) = page.take_pointer_frame(true) {
                page.publish_pointer_frame(Some(frame));
            }
            // Surface services belong to the host; page-local focus and capture do not.
            std::mem::swap(&mut live.clipboard, &mut page.clipboard);
            std::mem::swap(&mut live.display_host, &mut page.display_host);
            std::mem::swap(live, &mut *page);
            Ok(())
        };
        let result = publish();
        // There cannot be another publication until this worker completes another job.
        self.0.state.lock().unwrap().retired = Some(page);
        self.0.wake.notify_one();
        result.map(|_| true)
    }
}

impl Ui {
    pub(crate) fn invalidate_page_requests(&mut self) {
        self.page_config_generation = self.page_config_generation.wrapping_add(1);
    }
}
