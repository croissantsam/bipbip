//! Serving one browser connection: the message loop, the documents one renderer
//! process hosts, and the stdio entry point the binary calls.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::sync::Arc;

use swiftforge_ipc::{IpcError, Message};

use crate::brokered::FetchRouter;
use crate::link::Link;
use crate::sandbox;
use crate::Renderer;

/// How the renderer should behave when serving a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServeOptions {
    /// Frames through shared memory; `false` forces copies over the pipe.
    pub shared_frames: bool,
}

impl Default for ServeOptions {
    fn default() -> Self {
        ServeOptions {
            shared_frames: true,
        }
    }
}

/// Serve one browser connection until the pipe closes or `Shutdown` arrives.
pub fn serve<R: Read + 'static, W: Write + Send + 'static>(
    reader: R,
    writer: W,
) -> Result<(), IpcError> {
    serve_with(reader, writer, ServeOptions::default())
}

/// Serve with explicit options (tests use this to force copied frames).
pub fn serve_with<R: Read + 'static, W: Write + Send + 'static>(
    reader: R,
    writer: W,
    options: ServeOptions,
) -> Result<(), IpcError> {
    let link = Link::new(reader, writer);
    let mut documents = Documents::new(link, options);
    while let Some(msg) = documents.link.next()? {
        match msg {
            Message::Shutdown => break,
            Message::Attach { token } => documents.attach(token),
            Message::CloseTarget { target } => documents.close(target),
            // The browser hosts workers in processes of its own: no realm here.
            Message::ServiceWorkerHosted { hosted } => {
                crate::service_worker::set_hosted(hosted)
            }
            Message::ToTarget { target, inner } => {
                // An envelope may not smuggle the other side's verbs past the
                // direction check, and envelopes do not nest.
                if inner.direction() != swiftforge_ipc::Direction::BrowserToRenderer
                    || inner.target().is_some()
                {
                    documents.protocol_error(
                        target,
                        format!("malformed envelope around {}", inner.name()),
                    )?;
                    continue;
                }
                documents.handle(target, *inner)?;
            }
            other => {
                if other.direction() != swiftforge_ipc::Direction::BrowserToRenderer {
                    documents.protocol_error(
                        0,
                        format!("renderer received a message it may not send: {}", other.name()),
                    )?;
                    continue;
                }
                // An unscoped message addresses the single document at 0, which
                // is what a one-document client speaks.
                documents.handle(0, other)?;
            }
        }
    }
    // A fetch worker with no answer in flight must not outlive the connection.
    documents.shutdown();
    Ok(())
}

/// The documents one renderer process hosts, keyed by the browser's target id.
///
/// Process-per-site (ADR 0010, D2) means one sandboxed process serves every tab
/// of a site. Each tab is a target here: it has its own `Renderer` — page, DOM,
/// counters and frame buffer — and shares only the process, the pipe and the
/// sandbox. Killing one tab's document drops its buffer; the process lives on.
struct Documents {
    link: Link,
    token: Option<String>,
    shared_frames: bool,
    targets: HashMap<u64, Renderer>,
    /// Answers for the workers that page script's `fetch` runs on: this loop
    /// owns the reader, so it is the only place an answer can be handed back
    /// (ADR 0056, step 2).
    fetch_router: Arc<FetchRouter>,
    /// The live bodies page script reads (an event stream): the loop hands
    /// each chunk the browser sends to the reader waiting for it.
    stream_router: Arc<crate::brokered::StreamRouter>,
}

impl Documents {
    fn new(link: Link, options: ServeOptions) -> Self {
        Documents {
            link,
            token: None,
            shared_frames: options.shared_frames,
            targets: HashMap::new(),
            fetch_router: Arc::new(FetchRouter::new()),
            stream_router: Arc::new(crate::brokered::StreamRouter::new()),
        }
    }

    fn attach(&mut self, token: String) {
        for renderer in self.targets.values_mut() {
            renderer.handle(&Message::Attach {
                token: token.clone(),
            });
        }
        self.token = Some(token);
    }

    fn close(&mut self, target: u64) {
        // A worker waiting on this document's fetch must not hold its thread
        // for an answer no one will route: closing wakes it now.
        if let Some(mut renderer) = self.targets.remove(&target) {
            renderer.close_fetches();
        }
        // Dropping the renderer drops its shared buffer, and the creator
        // unlinks it, so a closed tab leaves no object behind.
    }

    /// The connection is over: no document here will route an answer again.
    fn shutdown(&mut self) {
        for (_, mut renderer) in self.targets.drain() {
            renderer.close_fetches();
        }
    }

    /// Send `msg` on behalf of `target`. Everything but target 0 is scoped, so
    /// the browser can tell whose frame it just received.
    fn send(&self, target: u64, msg: Message) -> Result<(), IpcError> {
        if target == 0 {
            return self.link.send(&msg);
        }
        self.link.send(&Message::FromTarget {
            target,
            inner: Box::new(msg),
        })
    }

    fn protocol_error(&self, target: u64, text: String) -> Result<(), IpcError> {
        self.send(
            target,
            Message::Console {
                level: swiftforge_ipc::ConsoleLevel::Error,
                text,
            },
        )
    }

    fn renderer(&mut self, target: u64) -> Renderer {
        let mut renderer = Renderer::new();
        renderer.set_link(self.link.clone());
        renderer.set_fetch_router(self.fetch_router.clone());
        renderer.set_stream_router(self.stream_router.clone());
        renderer.set_shared_frames(self.shared_frames);
        renderer.set_target(target);
        if let Some(token) = &self.token {
            renderer.handle(&Message::Attach {
                token: token.clone(),
            });
        }
        renderer
    }

    /// Handle one message for one document, replying on its behalf.
    fn handle(&mut self, target: u64, msg: Message) -> Result<(), IpcError> {
        // An answer a fetch worker is waiting for goes to it, not to the
        // document: the worker sent its request and cannot read the pipe.
        if self.route_to_fetch(&msg) {
            // A live body's bytes are a page task the document has not run yet.
            // The browser draws on a cached "wants a frame" flag, so the frame
            // that could run it has to be asked for here: nothing in the page
            // moved, and no timer is due.
            if matches!(msg, Message::StreamChunk { .. }) {
                if let Some(renderer) = self.targets.get(&target) {
                    if let Some(wake) = renderer.needs_frame() {
                        self.send(target, wake)?;
                    }
                }
            }
            return Ok(());
        }
        // Taken out of the map for the duration of the call so the renderer and
        // the link can be borrowed at the same time; it goes back in below.
        let mut renderer = match self.targets.remove(&target) {
            Some(renderer) => renderer,
            None => self.renderer(target),
        };
        if let Message::Query { request_id, kind } = &msg {
            let (result, repaint) = renderer.answer(kind);
            let reply = match result {
                Ok(value) => Message::QueryResult {
                    request_id: *request_id,
                    value,
                },
                Err(reason) => Message::QueryFailed {
                    request_id: *request_id,
                    reason,
                },
            };
            self.send(target, reply)?;
            for demand in renderer.take_picture_demands() {
                self.send(target, demand)?;
            }
            let mut frames = if repaint {
                renderer.render()
            } else if renderer.take_scroll_repaint() {
                renderer.frame_messages()
            } else {
                Vec::new()
            };
            for frame in frames.drain(..) {
                self.send(target, frame)?;
            }
            if let Some(navigation) = renderer.take_navigation() {
                self.send(target, navigation)?;
            }
            self.targets.insert(target, renderer);
            return Ok(());
        }
        let scheme_changed = matches!(&msg, Message::SetColorScheme { .. });
        let mut out = renderer.handle(&msg);
        // The commit goes out before the subresources it governs: the browser
        // applies the document's referrer policy to them, and a script's `fetch`
        // runs below, before the first frame exists.
        for reply in out.drain(..) {
            self.send(target, reply)?;
        }
        if renderer.needs_render(&msg) {
            // Ask the browser for the document's subresources, then apply the
            // answers before painting.
            for request in renderer.request_resources() {
                self.send(target, request)?;
            }
            self.collect_resources(target, &mut renderer)?;
            for console in renderer.run_scripts() {
                out.push(console);
            }
            for demand in renderer.take_picture_demands() {
                self.send(target, demand)?;
            }
            for console in renderer.run_module_scripts() {
                out.push(console);
            }
            // The document's scripts are done, so its deferred work can start:
            // `DOMContentLoaded` reaches a page that bootstraps from it.
            renderer.fire_load_events();
            out.extend(renderer.render());
            // A script may have asked to navigate: the browser loads it.
            if let Some(navigation) = renderer.take_navigation() {
                out.push(navigation);
            }
        } else if scheme_changed {
            // A scheme change styles an already-running document: no script
            // runs again, only the cascade and the pixels.
            out.extend(renderer.render());
        }
        for reply in out {
            self.send(target, reply)?;
        }
        self.targets.insert(target, renderer);
        Ok(())
    }

    /// Hand an answer to the fetch worker waiting for it, if one is.
    /// `false` means the message belongs to the document's own loads.
    fn route_to_fetch(&self, msg: &Message) -> bool {
        // A live body's bytes belong to its reader first: only an id no stream
        // waits for can be a fetch worker's answer.
        self.stream_router.route(msg) || self.fetch_router.route(msg)
    }

    /// Read answers until every request is settled. Anything else that arrives
    /// in the meantime (a resize, a stop, another tab's message) is handled or
    /// deferred, never dropped.
    fn collect_resources(
        &mut self,
        target: u64,
        renderer: &mut Renderer,
    ) -> Result<(), IpcError> {
        // A malformed peer must not spin here forever.
        let mut budget = 256usize;
        while renderer.has_pending_resources() {
            if budget == 0 {
                return Ok(());
            }
            budget -= 1;
            match self.link.next_raw()? {
                None => return Ok(()),
                Some(ref answer) if self.route_to_fetch(answer) => {}
                Some(Message::ResourceReady {
                    request_id,
                    content_type,
                    body,
                    ..
                }) => {
                    if let Some(console) =
                        renderer.apply_resource(request_id, &content_type, &body)
                    {
                        self.send(target, console)?;
                    }
                }
                Some(Message::ResourceFailed { request_id, reason }) => {
                    let console = renderer.fail_resource(request_id, &reason);
                    self.send(target, console)?;
                }
                // The browser offered this process's worker a request it
                // controls. The wait for a subresource is already reading the
                // pipe, so the event is answered here (ADR 0058, D6).
                Some(Message::ServiceWorkerFetch { id, url, method }) => {
                    let answer = crate::service_worker::answer_fetch(id, &url, &method);
                    self.send(target, answer)?;
                }
                Some(Message::Shutdown) => {
                    self.link.defer(Message::Shutdown);
                    return Ok(());
                }
                Some(Message::ToTarget {
                    target: t,
                    inner,
                }) if t == target => match *inner {
                    Message::Resize { width, height } => {
                        renderer.width = width;
                        renderer.height = height;
                    }
                    Message::Shutdown => {
                        self.link.defer(Message::Shutdown);
                        return Ok(());
                    }
                    Message::ServiceWorkerFetch { id, url, method } => {
                        let answer = crate::service_worker::answer_fetch(id, &url, &method);
                        self.send(target, answer)?;
                    }
                    other => self.link.defer(Message::ToTarget {
                        target: t,
                        inner: Box::new(other),
                    }),
                },
                Some(other) => self.link.defer(other),
            }
        }
        Ok(())
    }
}

/// Entry point used by the binary: serve stdio with the default options.
pub fn serve_stdio() -> io::Result<()> {
    serve_stdio_with(&[])
}

/// Serve stdio, reading options from the process arguments. The binary passes
/// its own `args` here so tests can spawn it with different behaviour.
pub fn serve_stdio_with(args: &[String]) -> io::Result<()> {
    // `--sandbox-check` confines this process and reports what the profile
    // actually permits, so the confinement can be asserted from outside.
    if args.iter().any(|a| a == "--sandbox-check") {
        // Baseline before confinement: proves the service we probe is really
        // there, so "denied" later is the sandbox and not a missing service.
        println!(
            "mach-lookup-before={}",
            if sandbox::mach_lookup(sandbox::MACH_PROBE_SERVICE) {
                "found"
            } else {
                "absent"
            }
        );
        if let Err(err) = sandbox::apply() {
            println!("sandbox-apply=error:{err}");
            return Ok(());
        }
        for probe in sandbox::probe() {
            println!(
                "{}={}",
                probe.name,
                if probe.allowed { "allowed" } else { "denied" }
            );
        }
        return io::stdout().flush();
    }
    let options = ServeOptions {
        shared_frames: !args.iter().any(|a| a == "--no-shared-frames"),
    };
    // Confine before the first message is read, and refuse to serve when that
    // is impossible: a renderer that quietly runs unsandboxed would still be
    // handed hostile documents (ADR 0010, D6). `--no-sandbox` is the explicit
    // escape hatch; there is no silent one, including on platforms that have no
    // sandbox implementation yet.
    if let Err(err) = sandbox::confine(args) {
        return Err(io::Error::other(format!(
            "cannot confine this renderer ({err}); pass --no-sandbox to run without a sandbox"
        )));
    }
    let stdout = io::stdout();
    let writer = io::BufWriter::new(stdout);
    serve_with(io::stdin(), writer, options).map_err(io::Error::other)
}
