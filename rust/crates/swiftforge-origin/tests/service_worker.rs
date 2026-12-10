//! Service worker registration belongs to one origin, and a scope covers its
//! own path but never a sibling that merely shares its prefix.

use swiftforge_origin::service_worker::{
    scope_covers, RegisterError, ServiceWorkerRegistry, WorkerState,
};
use swiftforge_origin::Origin;

fn origin(url: &str) -> Origin {
    Origin::parse(url).expect("origin parses")
}

#[test]
fn a_registration_is_read_back_for_its_origin() {
    let site = origin("https://app.test/");
    let mut registry = ServiceWorkerRegistry::new();
    let registration = registry
        .register(&site, "https://app.test/sw.js", None)
        .expect("register");

    assert_eq!(registration.script_url, "https://app.test/sw.js");
    assert_eq!(registration.scope, "https://app.test/");
    assert_eq!(registration.state(), WorkerState::Installing);
    assert_eq!(
        registry.registration(&site).map(|r| r.script_url.as_str()),
        Some("https://app.test/sw.js")
    );
}

#[test]
fn one_registration_per_origin_replaces_the_previous_script() {
    let site = origin("https://app.test/");
    let mut registry = ServiceWorkerRegistry::new();
    registry
        .register(&site, "https://app.test/old-sw.js", None)
        .expect("first register");
    registry
        .register(&site, "https://app.test/new-sw.js", None)
        .expect("second register");

    assert_eq!(
        registry.registration(&site).map(|r| r.script_url.as_str()),
        Some("https://app.test/new-sw.js"),
        "an update replaces the script instead of adding a second worker"
    );
}

#[test]
fn a_scope_covers_its_own_path_and_not_a_prefix_sibling() {
    assert!(scope_covers("/app/", "/app/index.html"));
    assert!(scope_covers("/app/", "/app/"));
    assert!(!scope_covers("/app/", "/application/x"));
    assert!(scope_covers("/app", "/app"));
    assert!(scope_covers("/app", "/app/x"));
    assert!(!scope_covers("/app", "/application"));
    assert!(scope_covers("/", "/anything"));
    assert!(!scope_covers("/app/", "/other/app/x"));
}

#[test]
fn an_activated_worker_controls_only_its_own_origin_and_scope() {
    let site = origin("https://app.test/");
    let mut registry = ServiceWorkerRegistry::new();
    registry
        .register(&site, "https://app.test/sw.js", Some("https://app.test/app/"))
        .expect("register");

    assert!(
        registry
            .controller_for(&site, "https://app.test/app/index.html")
            .is_none(),
        "an installing worker controls nothing yet"
    );

    assert!(registry.advance(&site, WorkerState::Activated));
    assert!(registry
        .controller_for(&site, "https://app.test/app/index.html")
        .is_some());
    assert!(
        registry
            .controller_for(&site, "https://app.test/other/index.html")
            .is_none(),
        "a path outside the scope is not controlled"
    );
    assert!(
        registry
            .controller_for(&site, "https://evil.test/app/index.html")
            .is_none(),
        "a cross-origin request must never reach the worker"
    );
}

#[test]
fn a_script_on_another_origin_is_refused() {
    let site = origin("https://app.test/");
    let mut registry = ServiceWorkerRegistry::new();
    assert_eq!(
        registry
            .register(&site, "https://evil.test/sw.js", None)
            .unwrap_err(),
        RegisterError::ScriptNotSameOrigin {
            script: "https://evil.test/sw.js".to_string()
        }
    );
    assert!(registry.registration(&site).is_none());
}

#[test]
fn a_scope_outside_the_script_directory_is_refused() {
    // `/app/sw.js` may cover `/app/` but not a sibling like `/deep/`.
    let site = origin("https://app.test/");
    let mut registry = ServiceWorkerRegistry::new();
    assert!(registry
        .register(&site, "https://app.test/app/sw.js", Some("https://app.test/app/"))
        .is_ok());
    match registry.register(
        &site,
        "https://app.test/app/sw.js",
        Some("https://app.test/deep/"),
    ) {
        Err(RegisterError::ScopeOutsideScriptDirectory { scope, .. }) => {
            assert_eq!(scope, "https://app.test/deep/")
        }
        other => panic!("expected a scope refusal, got {other:?}"),
    }
}

#[test]
fn an_opaque_origin_cannot_register() {
    let file = Origin::from_page_url("file:///tmp/app.html");
    let mut registry = ServiceWorkerRegistry::new();
    assert_eq!(
        registry
            .register(&file, "file:///tmp/sw.js", None)
            .unwrap_err(),
        RegisterError::OpaqueOrigin
    );
    assert!(registry.registration(&file).is_none());
    assert!(!registry.unregister(&file));
}
