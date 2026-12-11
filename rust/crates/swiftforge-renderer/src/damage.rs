//! Frame damage: what a new frame changes about the last one.
//!
//! Split out of `lib.rs` so that file can shrink below its size (`AGENTS.md`
//! rule 6). The behaviour is the one that lived there: two identical display
//! lists rasterize to identical pixels, so the diff of the lists is the damage,
//! and a pure scroll ships one band instead of the whole canvas.

use swiftforge_display::{DisplayList, Paint};
use swiftforge_ipc::Rect;

/// What a new frame changes about the last one: rects to restamp, and a scroll
/// the reader should apply to its own pixels first.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Damage {
    pub(crate) rects: Vec<Rect>,
    pub(crate) shift: i32,
}

impl Damage {
    pub(crate) fn everything(width: u32, height: u32) -> Self {
        Damage {
            rects: full_rect(width, height),
            shift: 0,
        }
    }
}

/// The whole canvas.
pub(crate) fn full_rect(width: u32, height: u32) -> Vec<Rect> {
    vec![Rect {
        x: 0,
        y: 0,
        width,
        height,
    }]
}

/// The pixels a display-list diff says changed.
///
/// Two identical lists rasterize to identical pixels, so the diff is the
/// damage: unchanged pixels are never copied, and a change in one box does not
/// ship the rest of the frame.
pub(crate) fn list_damage(
    previous: Option<&DisplayList>,
    current: Option<&DisplayList>,
    width: u32,
    height: u32,
) -> Damage {
    let none = Damage {
        rects: Vec::new(),
        shift: 0,
    };
    let Some(current) = current else {
        return none;
    };
    let Some(previous) = previous else {
        return Damage::everything(width, height);
    };
    // A scroll translates the whole list: the reader can shift its own pixels
    // and restamp only the band that scrolled into view.
    if let Some((rects, shift)) = translated_damage(previous, current, width, height) {
        return Damage { rects, shift };
    }
    // Trim unchanged head and tail so an inserted or removed item damages
    // itself instead of everything after it.
    let (old_count, new_count) = (previous.items.len(), current.items.len());
    let mut prefix = 0;
    while prefix < old_count
        && prefix < new_count
        && previous.items[prefix] == current.items[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old_count.saturating_sub(prefix)
        && suffix < new_count.saturating_sub(prefix)
        && previous.items[old_count - 1 - suffix] == current.items[new_count - 1 - suffix]
    {
        suffix += 1;
    }
    if prefix == old_count && prefix == new_count {
        return none;
    }
    let changed_old = &previous.items[prefix..old_count - suffix];
    let changed_new = &current.items[prefix..new_count - suffix];
    let mut rects: Vec<Rect> = Vec::new();
    for item in changed_old.iter().chain(changed_new.iter()) {
        if let Some(rect) = paint_bounds(&item.paint, width, height) {
            rects.push(rect);
        }
    }
    if rects.is_empty() {
        return none;
    }
    let merged = merge_rects(rects);
    // Many scattered changes are cheaper to ship as one frame than as dozens of
    // rects; the same goes for damage covering most of the canvas.
    let covered: u64 = merged
        .iter()
        .map(|r| u64::from(r.width) * u64::from(r.height))
        .sum();
    let area = u64::from(width) * u64::from(height);
    if merged.len() > 32 || covered * 10 >= area * 6 {
        return Damage::everything(width, height);
    }
    Damage {
        rects: merged,
        shift: 0,
    }
}

/// The band exposed by a pure vertical translation of the list, or `None` when
/// the two lists are not the same list moved.
fn translated_damage(
    previous: &DisplayList,
    current: &DisplayList,
    width: u32,
    height: u32,
) -> Option<(Vec<Rect>, i32)> {
    if previous.items.is_empty() || previous.items.len() != current.items.len() {
        return None;
    }
    let mut shift: Option<f32> = None;
    for (old, new) in previous.items.iter().zip(current.items.iter()) {
        if old.node != new.node {
            return None;
        }
        let dy = paint_shift(&old.paint, &new.paint)?;
        match shift {
            None => shift = Some(dy),
            Some(existing) if (existing - dy).abs() <= 0.01 => {}
            Some(_) => return None,
        }
    }
    let dy = shift?;
    let band = dy.abs().ceil();
    if band < 0.5 {
        // Identical position: the head/tail trim handles it.
        return None;
    }
    let band = band.min(height as f32) as u32;
    if band == 0 {
        return None;
    }
    let y = if dy < 0.0 { height - band } else { 0 };
    Some((
        vec![Rect {
            x: 0,
            y: y as i32,
            width,
            height: band,
        }],
        dy.round() as i32,
    ))
}

/// The vertical offset between two paint ops, when they differ by nothing else.
fn paint_shift(old: &Paint, new: &Paint) -> Option<f32> {
    match (old, new) {
        (
            Paint::FillRect {
                rect: a,
                color: c1,
                corners: r1,
                blur: b1,
                opacity: o1,
            },
            Paint::FillRect {
                rect: b,
                color: c2,
                corners: r2,
                blur: b2,
                opacity: o2,
            },
        ) if c1 == c2
            && r1 == r2
            && b1 == b2
            && o1 == o2
            && a.x == b.x
            && a.width == b.width
            && a.height == b.height =>
        {
            Some(b.y - a.y)
        }
        (
            Paint::Gradient {
                rect: a,
                gradient: g1,
                corners: r1,
                blur: b1,
                opacity: o1,
            },
            Paint::Gradient {
                rect: b,
                gradient: g2,
                corners: r2,
                blur: b2,
                opacity: o2,
            },
        ) if g1 == g2
            && r1 == r2
            && b1 == b2
            && o1 == o2
            && a.x == b.x
            && a.width == b.width
            && a.height == b.height =>
        {
            Some(b.y - a.y)
        }
        (
            Paint::BorderRect {
                rect: a,
                colors: c1,
                corners: r1,
                blur: f1,
                top: t1,
                right: ri1,
                bottom: b1,
                left: le1,
                opacity: o1,
                styles: s1,
            },
            Paint::BorderRect {
                rect: b,
                colors: c2,
                corners: r2,
                blur: f2,
                top: t2,
                right: ri2,
                bottom: b2,
                left: le2,
                opacity: o2,
                styles: s2,
            },
        ) if c1 == c2
            && r1 == r2
            && f1 == f2
            && s1 == s2
            && t1 == t2
            && ri1 == ri2
            && b1 == b2
            && le1 == le2
            && o1 == o2
            && a.x == b.x
            && a.width == b.width
            && a.height == b.height =>
        {
            Some(b.y - a.y)
        }
        (
            Paint::BoxShadow {
                rect: a,
                inset: in1,
                corners: r1,
                dx: dx1,
                dy: dy1,
                blur: bl1,
                spread: sp1,
                color: c1,
                opacity: o1,
            },
            Paint::BoxShadow {
                rect: b,
                inset: in2,
                corners: r2,
                dx: dx2,
                dy: dy2,
                blur: bl2,
                spread: sp2,
                color: c2,
                opacity: o2,
            },
        ) if c1 == c2
            && in1 == in2
            && r1 == r2
            && dx1 == dx2
            && dy1 == dy2
            && bl1 == bl2
            && sp1 == sp2
            && o1 == o2
            && a.x == b.x
            && a.width == b.width
            && a.height == b.height =>
        {
            Some(b.y - a.y)
        }
        (
            Paint::Image {
                rect: a,
                pixels: p1,
                img_width: w1,
                img_height: h1,
            },
            Paint::Image {
                rect: b,
                pixels: p2,
                img_width: w2,
                img_height: h2,
            },
        ) if w1 == w2
            && h1 == h2
            && p1.len() == p2.len()
            && a.x == b.x
            && a.width == b.width
            && a.height == b.height =>
        {
            Some(b.y - a.y)
        }
        (
            Paint::TextRun {
                x: x1,
                baseline_y: y1,
                font_size: f1,
                font: face1,
                color: c1,
                text: t1,
                ..
            },
            Paint::TextRun {
                x: x2,
                baseline_y: y2,
                font_size: f2,
                font: face2,
                color: c2,
                text: t2,
                ..
            },
        ) if x1 == x2 && f1 == f2 && face1 == face2 && c1 == c2 && t1 == t2 => Some(y2 - y1),
        _ => None,
    }
}

/// The device-pixel box a paint op covers, clamped to the canvas. Text runs are
/// excluded: glyphs are shaped by the host from [`swiftforge_ipc::Message`]'s
/// text runs, and `render_without_text` paints no pixels for them.
fn paint_bounds(paint: &Paint, width: u32, height: u32) -> Option<Rect> {
    let (x, y, w, h) = match paint {
        Paint::FillRect { rect, .. }
        | Paint::Gradient { rect, .. }
        | Paint::BorderRect { rect, .. }
        | Paint::BackdropBlur { rect, .. }
        | Paint::Image { rect, .. } => (rect.x, rect.y, rect.width, rect.height),
        // An outer shadow reaches past the box by its offset, spread and blur;
        // an inset one is contained by the padding box it is handed.
        Paint::BoxShadow { rect, dx, dy, blur, spread, inset: false, .. } => {
            let reach = blur.max(0.0) / 2.0 + 1.0;
            let grow = spread + reach;
            (
                rect.x + dx - grow,
                rect.y + dy - grow,
                rect.width + grow * 2.0,
                rect.height + grow * 2.0,
            )
        }
        Paint::BoxShadow { rect, inset: true, .. } => (rect.x, rect.y, rect.width, rect.height),
        Paint::TextRun { .. } => return None,
    };
    let (max_w, max_h) = (width as f32, height as f32);
    let x0 = x.floor().max(0.0).min(max_w);
    let y0 = y.floor().max(0.0).min(max_h);
    let x1 = (x + w).ceil().max(0.0).min(max_w);
    let y1 = (y + h).ceil().max(0.0).min(max_h);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(Rect {
        x: x0 as i32,
        y: y0 as i32,
        width: (x1 - x0) as u32,
        height: (y1 - y0) as u32,
    })
}

/// Merge overlapping or touching rects so a band of changes ships as one.
fn merge_rects(mut rects: Vec<Rect>) -> Vec<Rect> {
    loop {
        let mut merged = Vec::with_capacity(rects.len());
        let mut absorbed = false;
        for rect in rects.drain(..) {
            match merged.iter_mut().find(|existing| touches(existing, &rect)) {
                Some(existing) => {
                    *existing = union(existing, &rect);
                    absorbed = true;
                }
                None => merged.push(rect),
            }
        }
        rects = merged;
        if !absorbed {
            return rects;
        }
    }
}

fn touches(a: &Rect, b: &Rect) -> bool {
    let (ax1, ay1) = (a.x + a.width as i32, a.y + a.height as i32);
    let (bx1, by1) = (b.x + b.width as i32, b.y + b.height as i32);
    const SLACK: i32 = 2;
    a.x <= bx1 + SLACK
        && b.x <= ax1 + SLACK
        && a.y <= by1 + SLACK
        && b.y <= ay1 + SLACK
}

fn union(a: &Rect, b: &Rect) -> Rect {
    let x0 = a.x.min(b.x);
    let y0 = a.y.min(b.y);
    let x1 = (a.x + a.width as i32).max(b.x + b.width as i32);
    let y1 = (a.y + a.height as i32).max(b.y + b.height as i32);
    Rect {
        x: x0,
        y: y0,
        width: (x1 - x0) as u32,
        height: (y1 - y0) as u32,
    }
}

/// Copy the pixels inside `rect` from `src` into `dst` (both full frames).
#[cfg(unix)]
pub(crate) fn copy_rect(dst: &mut [u8], src: &[u8], width: u32, rect: Rect) {
    let stride = width as usize * 4;
    if stride == 0 {
        return;
    }
    let rows = src.len() / stride;
    let x0 = rect.x.max(0) as usize * 4;
    let span = rect.width.max(0) as usize * 4;
    let y0 = rect.y.max(0) as usize;
    let y1 = ((rect.y + rect.height as i32).max(0) as usize).min(rows);
    for y in y0..y1 {
        let row = y * stride;
        let from = row + x0;
        let to = (from + span).min(row + stride);
        if to > from && to <= dst.len() && to <= src.len() {
            dst[from..to].copy_from_slice(&src[from..to]);
        }
    }
}

