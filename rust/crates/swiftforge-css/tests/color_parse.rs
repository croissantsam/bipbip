//! Color parser sanity checks.

use swiftforge_css::Value;

fn rgb(s: &str) -> Option<(u8, u8, u8)> {
    swiftforge_css::parse_value(s).and_then(|v| v.to_rgb())
}

fn near(a: u8, b: i32) -> bool {
    (a as i32 - b).abs() <= 1
}

#[test]
fn hex_and_rgb() {
    assert_eq!(rgb("#ff0000"), Some((255, 0, 0)));
    assert_eq!(rgb("#f00"), Some((255, 0, 0)));
    assert_eq!(rgb("rgb(255, 0, 0)"), Some((255, 0, 0)));
    let (r, g, b) = rgb("rgba(255,0,0,0.5)").unwrap();
    assert!(r == 255 && near(g, 128) && near(b, 128), "got {:?}", (r,g,b));
    assert_eq!(rgb("rgb(100% 0% 0%)"), Some((255, 0, 0)));
    // 8-digit hex with alpha 0x80 (~0.5) over white.
    let (r, g, b) = rgb("#ff000080").unwrap();
    assert!(r == 255 && near(g, 128) && near(b, 128), "got {:?}", (r,g,b));
}

#[test]
fn hsl_oklch() {
    assert_eq!(rgb("hsl(0, 100%, 50%)"), Some((255, 0, 0)));
    assert_eq!(rgb("hsl(120, 100%, 50%)"), Some((0, 255, 0)));
    // OKLCH neutral endpoints.
    assert_eq!(rgb("oklch(100% 0 0)"), Some((255, 255, 255)));
    assert_eq!(rgb("oklch(0% 0 0)"), Some((0, 0, 0)));
    // oklch(0.627 0.257 149) is a saturated green (hue 149° ≈ green).
    let (r, g, b) = rgb("oklch(62.7% 0.257 149deg)").unwrap();
    assert!(g > r && g > b && g > 120, "got {:?}", (r, g, b));
}

#[test]
fn var_and_mix() {
    // var() is resolved during the cascade; in isolation it stays a Var.
    assert!(matches!(
        swiftforge_css::parse_value("var(--x, #ff0000)"),
        Some(Value::Var(_, _))
    ));
    assert_eq!(Value::Var("x".into(), None).to_rgb(), None);
}