//! Which value a keyframe list shows at one instant.
//!
//! A keyframe names a few properties at an offset; this module picks the pair
//! around the instant for each property, hands both to the style engine's
//! interpolator, and answers the declarations the cascade will apply. A
//! property only one of the two names keeps that one value, discretely.

use super::{Fill, Keyframe, Options};
use swiftforge_css::{interpolate, Value};

/// The declarations an animation shows at `t` (ms from its start), or `None`
/// when nothing of it is on screen (its `fill` covers neither end).
pub(crate) fn values_at(
    keyframes: &[Keyframe],
    options: &Options,
    t: f32,
) -> Option<Vec<(String, Value)>> {
    if keyframes.is_empty() {
        return None;
    }
    let local = t - options.delay;
    if local < 0.0 {
        // Still in the delay: only a fill that reaches backwards shows partly.
        return matches!(options.fill, Fill::Backwards | Fill::Both)
            .then(|| at_offset(keyframes, 0.0));
    }
    let active = options.duration.max(0.0) * options.iterations.max(0.0);
    if options.duration <= 0.0 || local >= active {
        return match options.fill {
            Fill::Forwards | Fill::Both => Some(at_offset(keyframes, 1.0)),
            _ => None,
        };
    }
    // Each iteration walks the whole interval again, from its own start.
    let fraction = (local % options.duration) / options.duration;
    let f = swiftforge_css::easing_curve(options.easing.as_deref(), fraction);
    Some(at_offset(keyframes, f))
}

/// The declarations at `f` (0 to 1) on the curve through the keyframes.
fn at_offset(keyframes: &[Keyframe], f: f32) -> Vec<(String, Value)> {
    let mut names: Vec<&str> = Vec::new();
    for k in keyframes {
        for (name, _) in &k.values {
            if !names.iter().any(|n| *n == name.as_str()) {
                names.push(name);
            }
        }
    }
    let mut out = Vec::new();
    for name in names {
        let before = keyframes
            .iter()
            .rev()
            .find(|k| k.offset <= f && value_of(k, name).is_some());
        let after = keyframes
            .iter()
            .find(|k| k.offset >= f && value_of(k, name).is_some());
        let value = match (before, after) {
            (Some(b), Some(a)) if b.offset != a.offset => {
                let (Some(from), Some(to)) = (value_of(b, name), value_of(a, name)) else {
                    continue;
                };
                let span = a.offset - b.offset;
                let t = if span > 0.0 {
                    ((f - b.offset) / span).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                interpolate(from, to, t)
            }
            (Some(b), _) => match value_of(b, name) {
                Some(v) => v.clone(),
                None => continue,
            },
            (None, Some(a)) => match value_of(a, name) {
                Some(v) => v.clone(),
                None => continue,
            },
            (None, None) => continue,
        };
        out.push((name.to_string(), value));
    }
    out
}

/// The value `k` names for `name`, if it names one.
fn value_of<'a>(k: &'a Keyframe, name: &str) -> Option<&'a Value> {
    k.values.iter().find(|(n, _)| n == name).map(|(_, v)| v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use swiftforge_css::LengthUnit;

    fn width_keyframes() -> Vec<Keyframe> {
        let px = |n| Value::Length(n, LengthUnit::Px);
        vec![
            Keyframe {
                offset: 0.0,
                values: vec![("width".to_string(), px(10.0))],
            },
            Keyframe {
                offset: 1.0,
                values: vec![("width".to_string(), px(100.0))],
            },
        ]
    }

    /// Why: a page that asks for `fill: 'forwards'` keeps the end value after
    /// the duration, and that is the value the test in `swiftforge-page` reads
    /// from the pixels.
    #[test]
    fn a_forwards_fill_keeps_the_end_value_after_the_duration() {
        let options = Options {
            duration: 100.0,
            fill: Fill::Forwards,
            ..Options::default()
        };
        let values = values_at(&width_keyframes(), &options, 150.0).expect("the end value is on screen");
        assert_eq!(values[0].1, Value::Length(100.0, LengthUnit::Px));
    }

    /// Why: without a fill the animation leaves the element alone once its
    /// duration is over, which is what `fill: none` means.
    #[test]
    fn no_fill_puts_nothing_after_the_duration() {
        let options = Options {
            duration: 100.0,
            ..Options::default()
        };
        assert!(values_at(&width_keyframes(), &options, 150.0).is_none());
    }

    /// Why: halfway is the interpolated value, not one of the keyframes.
    #[test]
    fn halfway_is_between_the_two_keyframes() {
        let options = Options {
            duration: 100.0,
            ..Options::default()
        };
        let values = values_at(&width_keyframes(), &options, 50.0).expect("mid-flight");
        assert_eq!(values[0].1, Value::Length(55.0, LengthUnit::Px));
    }
}
