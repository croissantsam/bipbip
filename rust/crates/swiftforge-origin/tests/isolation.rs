//! Cross-origin isolation needs both headers: COOP `same-origin` and a COEP.
//! One alone is not enough, an unknown token never cancels a known one, and a
//! list's last understood token wins.

use swiftforge_origin::isolation::{
    cross_origin_isolated, CrossOriginEmbedderPolicy, CrossOriginOpenerPolicy, IsolationPolicy,
};

fn headers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

#[test]
fn only_a_same_origin_opener_and_an_embedder_policy_are_cross_origin_isolated() {
    assert!(cross_origin_isolated(&headers(&[
        ("Cross-Origin-Opener-Policy", "same-origin"),
        ("Cross-Origin-Embedder-Policy", "require-corp"),
    ])));
    assert!(
        !cross_origin_isolated(&headers(&[("Cross-Origin-Opener-Policy", "same-origin")])),
        "COOP without COEP still lets a cross-origin resource read memory"
    );
    assert!(
        !cross_origin_isolated(&headers(&[("Cross-Origin-Embedder-Policy", "require-corp")])),
        "COEP without COOP still lets an opener script reach the document"
    );
    assert!(
        !cross_origin_isolated(&headers(&[
            ("Cross-Origin-Opener-Policy", "same-origin-allow-popups"),
            ("Cross-Origin-Embedder-Policy", "require-corp"),
        ])),
        "same-origin-allow-popups keeps a site-scoped agent cluster, not an origin one"
    );
    assert!(!cross_origin_isolated(&headers(&[])));
}

#[test]
fn credentialless_counts_as_an_embedder_policy() {
    let policy = IsolationPolicy::from_headers(&headers(&[
        ("cross-origin-opener-policy", "same-origin"),
        ("cross-origin-embedder-policy", "credentialless"),
    ]));
    assert_eq!(policy.embedder, CrossOriginEmbedderPolicy::Credentialless);
    assert!(policy.cross_origin_isolated());
}

#[test]
fn an_unknown_token_never_cancels_a_known_one() {
    let policy = IsolationPolicy::from_headers(&headers(&[
        ("Cross-Origin-Opener-Policy", "same-origin"),
        ("Cross-Origin-Embedder-Policy", "require-corp, nonsense"),
    ]));
    assert_eq!(policy.embedder, CrossOriginEmbedderPolicy::RequireCorp);
    assert!(policy.cross_origin_isolated());
}

#[test]
fn the_last_understood_token_wins() {
    let policy = IsolationPolicy::from_headers(&headers(&[
        ("Cross-Origin-Opener-Policy", "nonsense, same-origin"),
        ("Cross-Origin-Opener-Policy", "same-origin, unsafe-none"),
        ("Cross-Origin-Embedder-Policy", "require-corp"),
    ]));
    assert_eq!(policy.opener, CrossOriginOpenerPolicy::UnsafeNone);
    assert!(!policy.cross_origin_isolated());

    let trimmed = IsolationPolicy::from_headers(&headers(&[(
        "Cross-Origin-Opener-Policy",
        "  SAME-ORIGIN  ",
    )]));
    assert_eq!(trimmed.opener, CrossOriginOpenerPolicy::SameOrigin);
}

#[test]
fn the_wire_tokens_round_trip() {
    for opener in [
        CrossOriginOpenerPolicy::UnsafeNone,
        CrossOriginOpenerPolicy::SameOrigin,
        CrossOriginOpenerPolicy::SameOriginAllowPopups,
        CrossOriginOpenerPolicy::NoopenerAllowPopups,
    ] {
        assert_eq!(CrossOriginOpenerPolicy::parse(opener.as_str()), Some(opener));
    }
    for embedder in [
        CrossOriginEmbedderPolicy::UnsafeNone,
        CrossOriginEmbedderPolicy::RequireCorp,
        CrossOriginEmbedderPolicy::Credentialless,
    ] {
        assert_eq!(
            CrossOriginEmbedderPolicy::parse(embedder.as_str()),
            Some(embedder)
        );
    }
    assert_eq!(CrossOriginOpenerPolicy::parse("restrict-properties"), None);
    assert_eq!(CrossOriginEmbedderPolicy::parse("require-corp "), Some(CrossOriginEmbedderPolicy::RequireCorp));
}
