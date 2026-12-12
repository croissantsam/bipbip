//! The document of one page, on one side of the process split or the other.
//!
//! Production runs a document in a renderer process. A debug/test shell may run
//! it in this process (`SF_RENDERER=in-process`, only when the engine allows
//! it). The C ABI must not care which: every `sf_*` call asks this enum, and
//! this enum is the only place that knows the difference (ADR 0046).
//!
//! Before ADR 0046 each call site held the same `if let Some(remote) { … } else
//! { … }` twice, once per field. A change made to one side could miss the other,
//! and nothing in the type system said so. Here a change is made once, in one
//! `match`.

use std::sync::atomic::Ordering;
use std::time::Duration;

use swiftforge_browser::{DeliveredNotification, PermissionPrompt};
use swiftforge_ipc::LinkInfo;
use swiftforge_net::ReferrerPolicy;
use swiftforge_page::load::LoadStep;
use swiftforge_page::{InteractivePage, Viewport};

use crate::load::{LoadPump, LoadWork, StagedLoad};
use crate::remote::{PointerResult, RemotePage};
use crate::set_error;

/// What a page's document runs in.
pub(crate) enum Backend {
    /// A renderer process: the document lives there, and the browser side keeps
    /// the network and the pixels of the last frame.
    Remote(RemotePage),
    /// This process: debug/test only, never a production build (ADR 0010).
    Local(Box<InteractivePage>),
}

impl Backend {
    /// The backend a load writes into.
    ///
    /// A test shell's page starts with no document and no backend: the first
    /// load creates the local one, at the default viewport the engine has always
    /// used before a document set it. A page whose renderer failed never reaches
    /// here, because every load reports its `failure` first.
    pub(crate) fn for_load<'a>(
        slot: &'a mut Option<Backend>,
        service_workers: &std::sync::Arc<swiftforge_browser::ServiceWorkerStore>,
    ) -> &'a mut Backend {
        slot.get_or_insert_with(|| {
            let page = InteractivePage::new(
                "",
                Viewport {
                    width: 1280.0,
                    height: 800.0,
                },
            );
            // A page in this process still asks a registry, and it is the
            // engine's: the same store every tab of this browser shares
            // (ADR 0058, D5).
            swiftforge_page::service_worker::set_store(&page, service_workers.clone());
            Backend::Local(Box::new(page))
        })
    }

    /// Whether the document runs in its own process.
    pub(crate) fn is_remote(&self) -> bool {
        matches!(self, Backend::Remote(_))
    }

    /// The surface width in pixels, or 0 when nothing rendered.
    pub(crate) fn width(&self) -> u32 {
        match self {
            Backend::Remote(page) => page.pixels().map_or(0, |(_, width, _)| width),
            Backend::Local(page) => page.canvas().map_or(0, |canvas| canvas.width as u32),
        }
    }

    /// The surface height in pixels, or 0 when nothing rendered.
    pub(crate) fn height(&self) -> u32 {
        match self {
            Backend::Remote(page) => page.pixels().map_or(0, |(_, _, height)| height),
            Backend::Local(page) => page.canvas().map_or(0, |canvas| canvas.height as u32),
        }
    }

    /// The last frame as RGBA, with its size.
    pub(crate) fn pixels(&self) -> Option<(&[u8], u32, u32)> {
        match self {
            Backend::Remote(page) => page.pixels(),
            Backend::Local(page) => page
                .canvas()
                .map(|canvas| (canvas.pixels.as_slice(), canvas.width as u32, canvas.height as u32)),
        }
    }

    /// The device-pixel rectangles the last frame changed (ADR 0055).
    ///
    /// A local page answers at most one, and only when the frame was a diff of
    /// the previous canvas. A full repaint or a scroll is reported as the whole
    /// surface: the host did not build those pixels from its own buffer, so it
    /// has nothing to patch.
    pub(crate) fn damage_rects(&self) -> Vec<crate::SFRect> {
        match self {
            Backend::Remote(page) => page.damage().iter().map(crate::SFRect::from_ipc).collect(),
            Backend::Local(page) => {
                let Some(canvas) = page.canvas() else {
                    return Vec::new();
                };
                let (w, h) = (canvas.width, canvas.height);
                if page.last_frame_is_full() {
                    return vec![crate::SFRect::surface(w as u32, h as u32)];
                }
                // One ABI rect per damaged region (ADR 0055 D2): a frame with a
                // caret and a clock answers two small rects, not the band
                // between them.
                page.last_damage()
                    .iter()
                    .filter_map(|rect| {
                        crate::SFRect::clip(rect.x, rect.y, rect.width, rect.height, w, h)
                    })
                    .collect()
            }
        }
    }

    /// How far the last frame scrolled, in device pixels.
    pub(crate) fn damage_shift(&self) -> i32 {
        match self {
            Backend::Remote(page) => page.damage_shift(),
            // A local scroll rebuilds its canvas and reports a full rect, so a
            // host has no shift to apply on that side.
            Backend::Local(_) => 0,
        }
    }

    pub(crate) fn node_count(&self) -> usize {
        match self {
            Backend::Remote(page) => page.node_count(),
            Backend::Local(page) => page.node_count(),
        }
    }

    pub(crate) fn display_items(&self) -> usize {
        match self {
            Backend::Remote(page) => page.display_items(),
            Backend::Local(page) => page.display_items(),
        }
    }

    /// The document's title, empty when it has none.
    ///
    /// A renderer page is asked, because that is where the DOM lives; a local
    /// page answers from its own document.
    pub(crate) fn title(&mut self) -> String {
        match self {
            Backend::Remote(page) => page.eval_string("document.title").unwrap_or_default(),
            Backend::Local(page) => page.dom().borrow().title(),
        }
    }

    /// The last frame's glyph runs, in the JSON shape the shell parses.
    pub(crate) fn text_runs_json(&self) -> Option<String> {
        match self {
            Backend::Remote(page) => page.text_runs_json(),
            Backend::Local(page) => Some(page.text_runs_json()),
        }
    }

    /// What the damage verifier found wrong in the last patched frame
    /// (ADR 0055, D7). Only a debug build with `SF_VERIFY_DAMAGE=1` fills it
    /// in; a renderer page runs its own process, so this side has nothing.
    pub(crate) fn damage_error(&self) -> Option<&str> {
        match self {
            Backend::Remote(_) => None,
            Backend::Local(page) => page.last_damage_error(),
        }
    }

    /// Why the renderer was killed, while its crash page shows. A local page
    /// has no renderer to lose, so it has no reason to name.
    pub(crate) fn crash_reason(&self) -> Option<&str> {
        match self {
            Backend::Remote(page) => page.crash_reason(),
            Backend::Local(_) => None,
        }
    }

    /// The renderer process behind this page, or 0 when it runs in-process.
    pub(crate) fn pid(&self) -> u32 {
        match self {
            Backend::Remote(page) => page.pid(),
            Backend::Local(_) => 0,
        }
    }

    /// One non-blocking pass for a tab nobody is touching. A local page has no
    /// pipe to watch and always answers false.
    pub(crate) fn poll_idle(&mut self) -> bool {
        match self {
            Backend::Remote(page) => page.poll_idle(),
            Backend::Local(_) => false,
        }
    }

    /// How many cross-site frames this page composites from their own processes.
    pub(crate) fn child_frame_count(&self) -> usize {
        match self {
            Backend::Remote(page) => page.child_frame_count(),
            Backend::Local(_) => 0,
        }
    }

    /// Turn out-of-process frames on or off. Answers false when the document
    /// runs in this process and has no child processes to isolate.
    pub(crate) fn set_frame_isolation(&mut self, enabled: bool) -> bool {
        match self {
            Backend::Remote(page) => {
                page.set_frame_isolation(enabled);
                true
            }
            Backend::Local(_) => false,
        }
    }

    /// The accessibility tree as JSON.
    pub(crate) fn accessibility_json(&mut self) -> Result<String, String> {
        match self {
            Backend::Remote(page) => page.accessibility_json(),
            Backend::Local(page) => Ok(swiftforge_page::a11y::AccessibilityTree::of(page).to_json()),
        }
    }

    /// The matches of a find query as JSON.
    pub(crate) fn find_json(&mut self, query: &str) -> Result<String, String> {
        match self {
            Backend::Remote(page) => page.find_json(query),
            Backend::Local(page) => Ok(swiftforge_product::find::Find::of(page, query).to_json()),
        }
    }

    /// The page's media elements as JSON, with the URL resolved and the box
    /// from the frame the document painted (ADR 0066).
    pub(crate) fn media_json(&mut self) -> Result<String, String> {
        match self {
            Backend::Remote(page) => page.media_json(),
            Backend::Local(page) => Ok(page.media_json()),
        }
    }

    /// Hand one media element the picture its host paints (ADR 0077).
    pub(crate) fn media_picture(
        &mut self,
        node: u32,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    ) -> Result<(), String> {
        match self {
            Backend::Remote(page) => page.media_picture(node, width, height, rgba),
            Backend::Local(page) => {
                page.set_media_picture(node, width, height, rgba);
                Ok(())
            }
        }
    }

    /// Drive one media element's transport; whether it took the command.
    pub(crate) fn media_command(
        &mut self,
        node: u32,
        command: &str,
        value: f64,
    ) -> Result<bool, String> {
        match self {
            Backend::Remote(page) => page.media_command(node, command, value),
            Backend::Local(page) => Ok(page.media_command(node, command, value)),
        }
    }

    /// Run a script. The caller paints: `sf_page_render`, or
    /// `sf_page_render_damage` which paints and hands back the frame in one job
    /// (ADR 0055 D6). Painting here would run style and layout twice per input.
    pub(crate) fn eval(&mut self, src: &str) -> Result<(), String> {
        match self {
            Backend::Remote(page) => page.eval(src),
            Backend::Local(page) => page.run_script(src).map(|_| ()).map_err(|e| e),
        }
    }

    pub(crate) fn eval_number(&mut self, src: &str) -> Result<f64, String> {
        match self {
            Backend::Remote(page) => page.eval_number(src),
            Backend::Local(page) => page
                .run_script(src)
                .map(|value| value.to_number())
                .map_err(|e| e),
        }
    }

    pub(crate) fn eval_string(&mut self, src: &str) -> Result<String, String> {
        match self {
            Backend::Remote(page) => page.eval_string(src),
            Backend::Local(page) => page
                .run_script(src)
                .map(|value| value.to_string())
                .map_err(|e| e),
        }
    }

    /// Dispatch a DOM event to a node. The caller paints (ADR 0055 D6).
    pub(crate) fn dispatch(&mut self, node: u32, event: &str) {
        match self {
            Backend::Remote(page) => page.dispatch(node, event),
            Backend::Local(page) => page.dispatch(node, event),
        }
    }

    /// Follow the link at a viewport point.
    ///
    /// The page mutates and the caller paints (ADR 0055 D6): one frame paints
    /// whatever the click, its focus change and its handlers produced.
    pub(crate) fn click(&mut self, x: f32, y: f32) -> Option<LinkInfo> {
        match self {
            Backend::Remote(page) => page.click(x, y),
            Backend::Local(page) => {
                let url = page.click_at(x, y);
                let no_referrer = page.take_link_noreferrer();
                let target = page.take_link_target();
                url.map(|url| LinkInfo::new(url, no_referrer, target))
            }
        }
    }

    /// Resolve the link a new-tab click would open, without following it.
    pub(crate) fn click_in_new_tab(&mut self, x: f32, y: f32) -> Option<LinkInfo> {
        match self {
            Backend::Remote(page) => page.click_in_new_tab(x, y),
            Backend::Local(page) => page
                .link_at(x, y)
                .map(|link| LinkInfo::new(link.url, link.no_referrer, link.target)),
        }
    }

    /// Move the pointer: whether the page repainted, and the link under it.
    pub(crate) fn pointer(&mut self, x: f32, y: f32) -> PointerResult {
        match self {
            Backend::Remote(page) => page.pointer(x, y),
            Backend::Local(page) => {
                let changed = page.set_hover_at(x, y);
                let link = page
                    .link_at(x, y)
                    .map(|link| LinkInfo::new(link.url, link.no_referrer, link.target));
                PointerResult { changed, link }
            }
        }
    }

    /// Deliver one key to the focused element. The caller paints, so a keystroke
    /// runs style and layout once (ADR 0055 D6). Answers whether a text control
    /// took it.
    pub(crate) fn key(&mut self, key: &str) -> bool {
        match self {
            Backend::Remote(page) => page.key(key),
            Backend::Local(page) => page.key(key),
        }
    }

    /// Write one IME composition update into the focused editable element. The
    /// caller paints, as it does after a key.
    pub(crate) fn compose(&mut self, text: &str, commit: bool) -> bool {
        match self {
            Backend::Remote(page) => page.compose(text, commit),
            Backend::Local(page) => page.compose(text, commit),
        }
    }

    /// Start or extend a text selection by dragging from one viewport point to
    /// another. The caller paints, as it does after a key.
    pub(crate) fn select(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) -> bool {
        match self {
            Backend::Remote(page) => page.select(x0, y0, x1, y1),
            Backend::Local(page) => page.select_range(x0, y0, x1, y1),
        }
    }

    /// Extend the current selection to a viewport point, as a Shift+click does.
    /// The caller paints, as it does after a key.
    pub(crate) fn extend_selection(&mut self, x: f32, y: f32) -> bool {
        match self {
            Backend::Remote(page) => page.extend_selection(x, y),
            Backend::Local(page) => page.extend_selection_at(x, y),
        }
    }

    /// The caret's box in viewport CSS pixels, where an input method points its
    /// candidate window. The local page has the box already; the remote one
    /// answers with a round-trip, as for any question about its document.
    pub(crate) fn caret_rect(&mut self) -> Option<(f32, f32, f32, f32)> {
        match self {
            Backend::Remote(page) => page.caret_rect(),
            Backend::Local(page) => page.caret_rect(),
        }
    }

    /// Scroll the isolated frame under a viewport point.
    pub(crate) fn scroll_child(&mut self, x: f32, y: f32, dy: f32) -> bool {
        match self {
            Backend::Remote(page) => page.scroll_child(x, y, dy),
            Backend::Local(_) => false,
        }
    }

    /// Set the viewport and, when it really changed, repaint.
    ///
    /// `device_scale` is the host's pixel ratio. Only the local engine keeps it,
    /// because it rasterizes here; a renderer's scale is fixed by its protocol.
    pub(crate) fn resize(&mut self, width: u32, height: u32, device_scale: f32) {
        match self {
            Backend::Remote(page) => page.resize(width, height),
            Backend::Local(page) => {
                let viewport = Viewport {
                    width: width as f32,
                    height: height as f32,
                };
                // macOS reports 2 on a Retina display, 1 elsewhere; anything
                // else is a host mistake and falls back to 1.
                let scale = if device_scale.is_finite() && (1.0..=3.0).contains(&device_scale) {
                    device_scale
                } else {
                    1.0
                };
                if page.viewport() != viewport || page.device_scale() != scale {
                    page.set_viewport(viewport);
                    page.set_device_scale(scale);
                    // A resize paints here, unlike an input call: the host asks
                    // the surface for its size before it can decide to patch it,
                    // so the new size must exist by the time the call answers.
                    page.render();
                }
            }
        }
    }

    /// Set the vertical scroll offset and pick up the frame it produced.
    pub(crate) fn set_scroll(&mut self, y: f32) {
        match self {
            Backend::Remote(page) => page.scroll_to(y),
            // Fast path: re-translate and re-rasterize the cached layout instead
            // of re-running style and layout for every wheel event.
            Backend::Local(page) => {
                page.scroll_to(y);
            }
        }
    }

    /// Hand the document the URLs this tab visited, so its `:visited` rules
    /// match them. A renderer hears the list over [`Message::SetHistory`].
    pub(crate) fn set_session_history(&mut self, urls: &[String]) {
        match self {
            Backend::Remote(page) => {
                let _ = page.set_session_history(urls);
            }
            Backend::Local(page) => page.set_session_history(urls.to_vec()),
        }
    }

    /// Re-run the pipeline from the current DOM.
    pub(crate) fn render(&mut self) {
        match self {
            Backend::Remote(page) => page.render(),
            Backend::Local(page) => {
                page.render();
            }
        }
    }

    /// Tell the page which colour scheme the host uses.
    pub(crate) fn set_color_scheme(&mut self, dark: bool) -> Result<(), String> {
        match self {
            Backend::Remote(page) => page.set_color_scheme(dark),
            Backend::Local(page) => {
                page.set_prefers_dark(dark);
                Ok(())
            }
        }
    }

    pub(crate) fn has_animations(&self) -> bool {
        match self {
            Backend::Remote(page) => page.has_animations(),
            Backend::Local(page) => page.has_animations(),
        }
    }

    /// Whether the host should draw this page at `now_ms` (ADR 0055 D1).
    ///
    /// The renderer process owns a remote page's clock and timers, so this side
    /// can only ask whether it animates: a remote page keeps the pace it had
    /// before the display link.
    pub(crate) fn frame_due(&mut self, now_ms: f64) -> bool {
        match self {
            Backend::Remote(page) => page.has_animations(),
            Backend::Local(page) => page.frame_due(now_ms),
        }
    }

    /// Tell the page whether its window is on screen (ADR 0055 D1). A remote
    /// page draws on its own process's schedule, so it is not told.
    pub(crate) fn set_visible(&mut self, visible: bool) {
        if let Backend::Local(page) = self {
            page.set_visible(visible);
        }
    }

    pub(crate) fn scroll_y(&self) -> f32 {
        match self {
            Backend::Remote(page) => page.scroll_y(),
            Backend::Local(page) => page.scroll_y(),
        }
    }

    pub(crate) fn content_height(&self) -> f32 {
        match self {
            Backend::Remote(page) => page.content_height(),
            Backend::Local(page) => page.content_height(),
        }
    }

    /// Fetch a document and load it.
    ///
    /// `prefers_dark` is only read by the local engine, which takes the
    /// host's scheme when the page is built; a renderer keeps its own copy,
    /// set through [`Self::set_color_scheme`].
    pub(crate) fn load_url(
        &mut self,
        url: &str,
        referrer_policy: Option<ReferrerPolicy>,
        prefers_dark: bool,
    ) -> Result<(), String> {
        match self {
            Backend::Remote(page) => page.load_url_with_referrer_policy(url, referrer_policy),
            Backend::Local(page) => {
                let viewport = page.viewport();
                let scale = page.device_scale();
                // In process the document is fetched by a transport with no
                // identity: it carries no `Referer` at all, so a navigation's
                // policy has nothing to suppress here. Only the out-of-process
                // browser has a document to refer to.
                let _ = referrer_policy;
                let fetcher = swiftforge_net::UreqFetcher::new();
                let (mut next, report) = swiftforge_page::navigate(&fetcher, url, viewport)
                    .map_err(|e| e.to_string())?;
                // A failed subresource is reported, not fatal: the document
                // itself loaded.
                if let Some(first) = report.failed.into_iter().next() {
                    set_error(&format!("subresource error: {first}"));
                }
                next.set_prefers_dark(prefers_dark);
                next.set_device_scale(scale);
                **page = next;
                Ok(())
            }
        }
    }

    /// Start a staged load. On this side the document is fetched and handed
    /// over in this call, and the pump only reads the pipe; the browser has no
    /// parse to step (ADR 0054 D2). In this process nothing is fetched until the
    /// first pump.
    pub(crate) fn begin_load(
        &mut self,
        id: u64,
        url: &str,
        referrer_policy: Option<ReferrerPolicy>,
        prefers_dark: bool,
    ) -> Result<StagedLoad, String> {
        match self {
            Backend::Remote(page) => {
                page.begin_load(url, referrer_policy)?;
                Ok(StagedLoad {
                    id,
                    url: url.to_string(),
                    stop: swiftforge_page::load::stop_flag(),
                    work: LoadWork::Remote,
                })
            }
            Backend::Local(page) => {
                let viewport = page.viewport();
                // In process the document is fetched by a transport with no
                // identity, so a navigation's referrer policy has nothing to
                // suppress here; only the out-of-process browser has a document
                // to refer to.
                let _ = referrer_policy;
                let stop = swiftforge_page::load::stop_flag();
                let options = swiftforge_page::NavigateOptions {
                    stop: Some(stop.clone()),
                    ..Default::default()
                };
                let job = swiftforge_page::load::LoadJob::new(
                    &swiftforge_net::UreqFetcher::new(),
                    url,
                    viewport,
                    options,
                );
                Ok(StagedLoad {
                    id,
                    url: url.to_string(),
                    stop,
                    work: LoadWork::Local { job, prefers_dark },
                })
            }
        }
    }

    /// One step of the load: the document, one subresource, the render — or, on
    /// the remote side, whatever the renderer has answered inside the budget.
    pub(crate) fn pump_load(&mut self, load: &mut StagedLoad, budget: Duration) -> LoadPump {
        let LoadWork::Local { job, prefers_dark } = &mut load.work else {
            return match self {
                Backend::Remote(page) => page.pump_load(budget),
                Backend::Local(_) => LoadPump::Failed(
                    "the load and the page disagree about where the document runs".to_string(),
                ),
            };
        };
        let prefers_dark = *prefers_dark;
        match self {
            Backend::Remote(_) => LoadPump::Failed(
                "the load and the page disagree about where the document runs".to_string(),
            ),
            Backend::Local(page) => match job.step(budget) {
                LoadStep::Running => LoadPump::Running,
                LoadStep::Cancelled => LoadPump::Cancelled,
                LoadStep::Failed(message) => LoadPump::Failed(message),
                LoadStep::Done(next, report) => {
                    let scale = page.device_scale();
                    let mut next = *next;
                    // A failed subresource is reported, not fatal: the document
                    // itself loaded.
                    if let Some(first) = report.failed.into_iter().next() {
                        set_error(&format!("subresource error: {first}"));
                    }
                    next.set_prefers_dark(prefers_dark);
                    next.set_device_scale(scale);
                    **page = next;
                    LoadPump::Committed
                }
            },
        }
    }

    /// Stop the load: the flag stops the stage machine here, and the wire verb
    /// makes the renderer let its document go there (ADR 0054 D3).
    pub(crate) fn cancel_load(&mut self, load: &StagedLoad) -> bool {
        match (&load.work, self) {
            (LoadWork::Local { .. }, _) => {
                load.stop.store(true, Ordering::Relaxed);
                true
            }
            (LoadWork::Remote, Backend::Remote(page)) => page.cancel_load().is_ok(),
            (LoadWork::Remote, Backend::Local(_)) => false,
        }
    }

    /// Load the document the browser already read from a file.
    pub(crate) fn load_document(
        &mut self,
        url: &str,
        html: &str,
        prefers_dark: bool,
        service_workers: &std::sync::Arc<swiftforge_browser::ServiceWorkerStore>,
    ) -> Result<(), String> {
        match self {
            Backend::Remote(page) => page.load(url, html.as_bytes()),
            Backend::Local(page) => {
                let viewport = page.viewport();
                let scale = page.device_scale();
                let mut next = InteractivePage::new(html, viewport);
                // The document's URL is the one the embedder asked for: scripts
                // read it as `location.href`, and a relative `src` resolves
                // against it (a media snapshot carries that resolved URL).
                next.set_page_url(url.to_string());
                // The new document is a new page object, so the registry is
                // installed again; it is the browser's store, not a copy.
                swiftforge_page::service_worker::set_store(&next, service_workers.clone());
                next.set_prefers_dark(prefers_dark);
                // A new document keeps the display's pixel ratio: it is
                // rasterized at the same resolution as the one it replaces.
                next.set_device_scale(scale);
                let errors = next.run_inline_scripts();
                if let Some(first) = errors.into_iter().next() {
                    set_error(&format!("script error: {first}"));
                }
                next.render();
                **page = next;
                Ok(())
            }
        }
    }

    /// The prompts the document raised and the shell has not shown yet. A local
    /// page asks through its own host, so it has none waiting here.
    pub(crate) fn take_permissions(&mut self) -> Vec<PermissionPrompt> {
        match self {
            Backend::Remote(page) => page.take_permissions(),
            Backend::Local(_) => Vec::new(),
        }
    }

    /// Granted notifications waiting for the shell. A local page delivers
    /// through its own host, so it has none queued here.
    pub(crate) fn take_notifications(&mut self) -> Vec<DeliveredNotification> {
        match self {
            Backend::Remote(page) => page.take_notifications(),
            Backend::Local(_) => Vec::new(),
        }
    }

    /// The media elements whose page read a picture and the shell has not lent
    /// one yet. A local page keeps the demand in its own process, so it is read
    /// there (ADR 0077).
    pub(crate) fn take_media_demands(&mut self) -> Vec<u32> {
        match self {
            Backend::Remote(page) => page.take_media_demands(),
            Backend::Local(page) => page.take_picture_demands(),
        }
    }

    /// The user's answer for `request_id`. Answers false when no prompt with
    /// that id waits.
    pub(crate) fn answer_permission(
        &mut self,
        request_id: u64,
        granted: bool,
        payload: Option<&str>,
    ) -> bool {
        match self {
            Backend::Remote(page) => page.answer_permission(request_id, granted, payload),
            Backend::Local(page) => {
                swiftforge_page::permissions::resolve_host_answer(page, request_id, granted, payload)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The in-process backend is this browser too: its page asks the engine's
    /// store, so `navigator.serviceWorker.register` is not refused for lack of
    /// a host (ADR 0058, D5).
    #[test]
    fn an_in_process_page_registers_into_the_engines_store() {
        let store = swiftforge_browser::ServiceWorkerStore::new();
        let mut slot = None;
        let page = match Backend::for_load(&mut slot, &store) {
            Backend::Local(page) => page,
            Backend::Remote(_) => panic!("a page with no backend starts in this process"),
        };
        page.set_page_url("https://app.test/page.html".to_string());
        page.run_script("navigator.serviceWorker.register('/sw.js');")
            .expect("the registering script runs");
        let origin = swiftforge_origin::Origin::from_page_url("https://app.test/page.html");
        let registration = store
            .registration(&origin)
            .expect("the in-process page must register into the engine's store");
        assert_eq!(registration.script_url, "https://app.test/sw.js");
    }
}
