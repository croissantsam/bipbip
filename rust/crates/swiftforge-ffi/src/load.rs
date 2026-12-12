//! A load the ABI steps (ADR 0054, D1).
//!
//! Two ways in, one machine: `sf_page_begin_load` + `sf_page_pump_load` step a
//! load, and `sf_page_load_url` is those two calls with no budget, so every
//! caller that existed before this file runs the machine too.
//!
//! The load lives on the page, not in the backend: the id belongs to the page
//! and survives a backend that is replaced at commit. The backend owns the
//! *work* — one arm per side, in `Backend::begin_load/pump_load` (ADR 0046).

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use swiftforge_net::{ReferrerPolicy, UreqFetcher};
use swiftforge_page::load::{LoadJob, StopFlag};

use crate::backend::Backend;
use crate::{err, ok, on_owner_thread, set_error, SFEngine, SFPage, SFStatus};
use crate::{
    SF_ERR_CANCELLED, SF_ERR_INVALID_ARG, SF_ERR_INVALID_HANDLE, SF_ERR_IO, SF_ERR_UNIMPLEMENTED,
};

/// Ids start at 1: 0 is "no load", which the shell reads as "nothing to stop".
static NEXT_LOAD: AtomicU64 = AtomicU64::new(1);

/// How one step of a load ended.
pub(crate) enum LoadPump {
    /// Work remains. Pump again.
    Running,
    /// The document committed: the page replaced the old one.
    Committed,
    /// The flag was set. The old page is untouched.
    Cancelled,
    /// The load cannot finish, with the message the blocking call returned.
    Failed(String),
}

/// One load in flight, with the flag its owner can set.
pub(crate) struct StagedLoad {
    pub(crate) id: u64,
    /// The URL the load commits, for the address bar and session history.
    pub(crate) url: String,
    pub(crate) stop: StopFlag,
    pub(crate) work: LoadWork,
}

/// Where the work happens, which is the only thing the two sides differ in
/// (ADR 0054 D2).
pub(crate) enum LoadWork {
    /// This process: the stage machine holds the document and its subresources.
    Local {
        job: LoadJob<UreqFetcher>,
        prefers_dark: bool,
    },
    /// A renderer process: the document is on its way, and the pump reads the
    /// pipe instead of blocking in one call.
    Remote,
}

/// Start a load and return its id. Nothing is fetched yet: the first
/// `sf_page_pump_load` does the document.
///
/// # Safety
/// `engine` and `page` must be valid handles from the same thread.
#[no_mangle]
pub extern "C" fn sf_page_begin_load(
    engine: *mut SFEngine,
    page: *mut SFPage,
    utf8_url: *const std::ffi::c_char,
    utf8_referrer_policy: *const std::ffi::c_char,
    out_load: *mut u64,
) -> SFStatus {
    if engine.is_null() || page.is_null() || utf8_url.is_null() || out_load.is_null() {
        return err(
            SF_ERR_INVALID_HANDLE,
            "null engine, page, url, or out_load",
        );
    }
    let (engine, page) = unsafe { (&*engine, &mut *page) };
    if !on_owner_thread(engine.owner) || !on_owner_thread(page.owner) {
        return crate::wrong_thread("sf_page_begin_load");
    }
    let url = match unsafe { std::ffi::CStr::from_ptr(utf8_url) }.to_str() {
        Ok(s) => s,
        Err(_) => return err(crate::SF_ERR_INVALID_UTF8, "url not utf-8"),
    };
    let policy = match unsafe { policy_arg(utf8_referrer_policy) } {
        Ok(policy) => policy,
        Err(status) => return status,
    };
    let page = page;
    match begin(page, url, policy) {
        Ok(id) => {
            unsafe { *out_load = id };
            ok()
        }
        Err(status) => status,
    }
}

/// Advance the current load by at most `budget_millis`, or to its end when the
/// budget is 0. `SF_OK` means work remains; any other code is the load's final
/// status.
///
/// # Safety
/// `engine` and `page` must be valid handles from the same thread.
#[no_mangle]
pub extern "C" fn sf_page_pump_load(
    engine: *mut SFEngine,
    page: *mut SFPage,
    budget_millis: u32,
) -> SFStatus {
    if engine.is_null() || page.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null engine or page");
    }
    let (engine, page) = unsafe { (&*engine, &mut *page) };
    if !on_owner_thread(engine.owner) || !on_owner_thread(page.owner) {
        return crate::wrong_thread("sf_page_pump_load");
    }
    pump(page, Duration::from_millis(budget_millis as u64))
}

/// Stop the load `load`. An id that is not the current load is refused:
/// a load that ended between two calls is a caller problem, not a race.
///
/// # Safety
/// `engine` and `page` must be valid handles from the same thread.
#[no_mangle]
pub extern "C" fn sf_page_cancel_load(
    engine: *mut SFEngine,
    page: *mut SFPage,
    load: u64,
) -> SFStatus {
    if engine.is_null() || page.is_null() {
        return err(SF_ERR_INVALID_HANDLE, "null engine or page");
    }
    let (engine, page) = unsafe { (&*engine, &mut *page) };
    if !on_owner_thread(engine.owner) || !on_owner_thread(page.owner) {
        return crate::wrong_thread("sf_page_cancel_load");
    }
    let page = page;
    let Some(staged) = page.load.as_mut() else {
        return err(SF_ERR_INVALID_ARG, "no load is in flight");
    };
    if staged.id != load {
        return err(
            SF_ERR_INVALID_ARG,
            &format!("load {load} is not the load in flight ({})", staged.id),
        );
    }
    let Some(backend) = page.backend.as_mut() else {
        return err(SF_ERR_IO, "the page has no engine");
    };
    if !backend.cancel_load(staged) {
        // The two arms disagree about where the document runs: refusals stay
        // refusals instead of reporting a stop that did not happen.
        return err(
            SF_ERR_INVALID_ARG,
            "the page cannot stop a load it does not run",
        );
    }
    ok()
}

/// The load in flight, or 0. The shell paints its stop button from this.
///
/// # Safety
/// `engine` and `page` must be valid handles, or null.
#[no_mangle]
pub extern "C" fn sf_page_current_load(engine: *mut SFEngine, page: *mut SFPage) -> u64 {
    if engine.is_null() || page.is_null() {
        return 0;
    }
    let (engine, page) = unsafe { (&*engine, &*page) };
    if !on_owner_thread(engine.owner) || !on_owner_thread(page.owner) {
        crate::wrong_thread("sf_page_current_load");
        return 0;
    }
    page.load.as_ref().map_or(0, |load| load.id)
}

/// The referrer policy argument, or the engine default for a null/empty token.
pub(crate) unsafe fn policy_arg(utf8: *const std::ffi::c_char) -> Result<Option<ReferrerPolicy>, SFStatus> {
    if utf8.is_null() {
        return Ok(None);
    }
    let token = match unsafe { std::ffi::CStr::from_ptr(utf8) }.to_str() {
        Ok(s) => s,
        Err(_) => return Err(err(crate::SF_ERR_INVALID_UTF8, "referrer policy not utf-8")),
    };
    if token.is_empty() {
        return Ok(None);
    }
    match ReferrerPolicy::parse(token) {
        Some(policy) => Ok(Some(policy)),
        None => Err(err(
            SF_ERR_INVALID_ARG,
            &format!("unknown referrer policy: {token}"),
        )),
    }
}

/// Start a stepped load on this page. Only an http(s) document is stepped: a
/// file is read in one call, and a renderer process steps its own load.
pub(crate) fn begin(
    page: &mut SFPage,
    url: &str,
    policy: Option<ReferrerPolicy>,
) -> Result<u64, SFStatus> {
    if let Some(failure) = &page.failure {
        return Err(err(SF_ERR_IO, failure));
    }
    if page.load.is_some() {
        return Err(err(SF_ERR_INVALID_ARG, "a load is already in flight"));
    }
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(err(
            SF_ERR_UNIMPLEMENTED,
            "only http:// and https:// loads can be stepped",
        ));
    }
    let backend = Backend::for_load(&mut page.backend, &page.service_workers);
    let id = NEXT_LOAD.fetch_add(1, Ordering::Relaxed);
    let prefers_dark = page.prefers_dark;
    match backend.begin_load(id, url, policy, prefers_dark) {
        // The address and history take the URL at commit, not here: a load
        // that is stopped must not leave a new address over the old page.
        Ok(load) => {
            page.load = Some(load);
            Ok(id)
        }
        Err(message) => Err(err(SF_ERR_UNIMPLEMENTED, &message)),
    }
}

/// One step of the load in flight.
pub(crate) fn pump(page: &mut SFPage, budget: Duration) -> SFStatus {
    if page.failure.is_some() {
        return err(SF_ERR_IO, page.failure.as_deref().unwrap_or("no engine"));
    }
    let outcome = {
        let Some(load) = page.load.as_mut() else {
            return err(SF_ERR_INVALID_ARG, "no load is in flight");
        };
        let Some(backend) = page.backend.as_mut() else {
            page.load = None;
            return err(SF_ERR_IO, "the page has no engine");
        };
        backend.pump_load(load, budget)
    };
    match outcome {
        LoadPump::Running => ok(),
        LoadPump::Committed => {
            // The document is in: the address bar and session history take it
            // here, not at begin, so a stopped load never enters history.
            if let Some(load) = page.load.take() {
                page.source = Some(crate::Source::Url(load.url.clone()));
                page.commit_history(&load.url);
            }
            // The new document hears the history it just entered, so its
            // `:visited` rules match the other entries on the first paint.
            page.share_history();
            page.pump_permission_prompts();
            ok()
        }
        LoadPump::Cancelled => {
            page.load = None;
            err(SF_ERR_CANCELLED, "the load was stopped")
        }
        LoadPump::Failed(message) => {
            page.load = None;
            set_error(&message);
            err(SF_ERR_IO, &message)
        }
    }
}
