//! `frame-ancestors`: which documents a page agrees to be embedded by.

use swiftforge_net::csp::{framing_refused, FrameAncestors};

#[test]
fn a_policy_without_frame_ancestors_allows_framing() {
    assert!(
        FrameAncestors::parse("script-src 'none'").is_none(),
        "script-src says nothing about who may embed the document"
    );
}

#[test]
fn frame_ancestors_none_refuses_every_ancestor() {
    let policy = FrameAncestors::parse("frame-ancestors 'none'").expect("a policy");
    assert!(!policy.allows("https://a.example/page", "https://b.example/frame"));
    assert!(!policy.allows("https://b.example/page", "https://b.example/frame"));
}

#[test]
fn frame_ancestors_self_allows_the_documents_own_origin() {
    let policy = FrameAncestors::parse("frame-ancestors 'self'").expect("a policy");
    assert!(policy.allows("https://b.example/page", "https://b.example/frame"));
    assert!(!policy.allows("https://a.example/page", "https://b.example/frame"));
}

#[test]
fn frame_ancestors_takes_hosts_and_wildcards() {
    let policy =
        FrameAncestors::parse("frame-ancestors https://a.example *.apps.example").expect("a policy");
    assert!(policy.allows("https://a.example/page", "https://b.example/frame"));
    assert!(policy.allows("https://x.apps.example/page", "https://b.example/frame"));
    assert!(
        !policy.allows("https://apps.example/page", "https://b.example/frame"),
        "a wildcard covers subdomains only"
    );
    assert!(!policy.allows("https://a.example.evil.com/page", "https://b.example/frame"));
}

#[test]
fn framing_refused_reads_the_response_header() {
    let refusing = vec![(
        "Content-Security-Policy".to_string(),
        "frame-ancestors 'none'".to_string(),
    )];
    assert!(
        framing_refused(&refusing, &["https://a.example/page"], "https://b.example/frame").is_some(),
        "a refusing document must be reported"
    );

    let allowing = vec![(
        "content-security-policy".to_string(),
        "frame-ancestors https://a.example".to_string(),
    )];
    assert!(framing_refused(&allowing, &["https://a.example/page"], "https://b.example/frame").is_none());

    let unrelated = vec![(
        "Content-Security-Policy".to_string(),
        "default-src 'self'".to_string(),
    )];
    assert!(
        framing_refused(&unrelated, &["https://a.example/page"], "https://b.example/frame").is_none(),
        "default-src is not a fallback for frame-ancestors"
    );
}

#[test]
fn connect_src_none_refuses_every_destination() {
    use swiftforge_net::csp::ConnectPolicy;

    let policy = ConnectPolicy::parse("connect-src 'none'").expect("a policy");
    assert!(!policy.allows_url("https://api.test/x", "https://a.example/page"));
    assert!(!policy.allows_url("https://a.example/x", "https://a.example/page"));
}

#[test]
fn connect_src_self_allows_only_the_documents_origin() {
    use swiftforge_net::csp::ConnectPolicy;

    let policy = ConnectPolicy::parse("connect-src 'self'").expect("a policy");
    assert!(policy.allows_url("https://a.example/api", "https://a.example/page"));
    assert!(!policy.allows_url("https://api.test/x", "https://a.example/page"));
}

#[test]
fn default_src_is_connect_src_fallback() {
    use swiftforge_net::csp::ConnectPolicy;

    let policy = ConnectPolicy::parse("default-src 'self'").expect("a policy");
    assert!(policy.allows_url("https://a.example/api", "https://a.example/page"));
    assert!(!policy.allows_url("https://api.test/x", "https://a.example/page"));
}

#[test]
fn connect_src_wins_over_default_src() {
    use swiftforge_net::csp::ConnectPolicy;

    let policy =
        ConnectPolicy::parse("default-src 'none'; connect-src https://api.test").expect("a policy");
    assert!(policy.allows_url("https://api.test/x", "https://a.example/page"));
    assert!(!policy.allows_url("https://other.test/x", "https://a.example/page"));
}

#[test]
fn a_policy_without_connections_has_no_connect_policy() {
    use swiftforge_net::csp::ConnectPolicy;

    assert!(ConnectPolicy::parse("script-src 'none'").is_none());
}

#[test]
fn an_outer_ancestor_can_refuse_the_frame() {
    // The policy lists the immediate parent only: a document framed by the tab
    // through that parent must still be refused.
    let headers = vec![(
        "Content-Security-Policy".to_string(),
        "frame-ancestors https://b.example".to_string(),
    )];
    assert!(
        framing_refused(
            &headers,
            &["https://a.example/", "https://b.example/frame"],
            "https://c.example/frame"
        )
        .is_some(),
        "an allowed parent does not make the grandparent allowed"
    );
    // Listing both is what a two-level embedding needs.
    let headers = vec![(
        "Content-Security-Policy".to_string(),
        "frame-ancestors https://a.example https://b.example".to_string(),
    )];
    assert!(framing_refused(
        &headers,
        &["https://a.example/", "https://b.example/frame"],
        "https://c.example/frame"
    )
    .is_none());
}
