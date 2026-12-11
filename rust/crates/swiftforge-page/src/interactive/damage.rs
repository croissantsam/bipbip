//! The display-list diff: which device-pixel region a mutation frame has to
//! repaint, and the pixel identity of the ops it compares.
//!
//! Split out of `paint.rs` so that file stays under the size limit
//! (`AGENTS.md` rule 6). The behaviour is the one that lived there.

use swiftforge_display::{DisplayList, Rect};

/// The device-pixel regions a mutation frame has to repaint. Empty when the two
/// lists are identical.
///
/// Only the items that differ count, old bounds and new: a box that moved has to
/// erase where it was. Repainting the whole list clipped to these regions then
/// reproduces every pixel inside them — paint order is preserved and each region
/// starts from the background, so an op that overlaps a changed box is replayed
/// exactly as a full frame would replay it, and an unchanged op that comes
/// after a changed one costs nothing because it stays outside the regions.
///
/// The answer is a **list**, not one union: a caret at the top and a clock at the
/// bottom of the screen are two small regions, and the band between them is
/// pixels nobody touched (ADR 0055 D2).
pub(super) fn changed_rects(
    previous: &DisplayList,
    previous_keys: &[u64],
    current: &DisplayList,
    current_keys: &[u64],
    scale: f32,
    width: usize,
    height: usize,
) -> Vec<Rect> {
    let mut boxes: Vec<Rect> = Vec::new();
    let (mut i, mut j) = (0usize, 0usize);
    while i < previous.items.len() || j < current.items.len() {
        match (previous.items.get(i), current.items.get(j)) {
            (Some(a), Some(b)) if same_op(a, key_at(previous_keys, i), b, key_at(current_keys, j)) => {
                i += 1;
                j += 1;
            }
            (Some(a), Some(b)) => {
                // An item present on one side only shifts every later index, so
                // a plain item-by-item walk would call the whole rest of the
                // document changed. If the two tails line up after skipping a
                // few items on exactly one side, only the skipped ones are new
                // or gone.
                if let Some((ni, nj)) = resync(
                    previous,
                    previous_keys,
                    i,
                    current,
                    current_keys,
                    j,
                ) {
                    for item in &previous.items[i..ni] {
                        boxes.push(paint_bounds(&item.paint));
                    }
                    for item in &current.items[j..nj] {
                        boxes.push(paint_bounds(&item.paint));
                    }
                    i = ni;
                    j = nj;
                } else {
                    // A replaced op (or an edit too tangled to realign): both
                    // versions are repainted.
                    boxes.push(paint_bounds(&a.paint));
                    boxes.push(paint_bounds(&b.paint));
                    i += 1;
                    j += 1;
                }
            }
            (Some(a), None) => {
                boxes.push(paint_bounds(&a.paint));
                i += 1;
            }
            (None, Some(b)) => {
                boxes.push(paint_bounds(&b.paint));
                j += 1;
            }
            (None, None) => break,
        }
    }
    // A rounded corner and a blurred shadow are coverage, so the pixel just
    // outside the box belongs to it: two device pixels of margin, clamped to the
    // canvas. A box entirely outside the canvas damages nothing, which is why the
    // list can be shorter than the boxes collected.
    let mut rects: Vec<Rect> = boxes
        .into_iter()
        .filter_map(|b| device_rect(b, scale, width, height))
        .collect();
    merge_rects(&mut rects);
    rects
}

/// One changed box, in CSS pixels, as a device-pixel rect clamped to the canvas.
fn device_rect(box_: Rect, scale: f32, width: usize, height: usize) -> Option<Rect> {
    let x0 = (box_.x * scale - 2.0).max(0.0);
    let y0 = (box_.y * scale - 2.0).max(0.0);
    let x1 = ((box_.x + box_.width) * scale + 2.0).min(width as f32);
    let y1 = ((box_.y + box_.height) * scale + 2.0).min(height as f32);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(Rect {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    })
}

/// Merge rects that cost little to join, then enforce the 32-rect cap.
///
/// Two rects that overlap or nearly touch are painted more cheaply as one; two
/// rects a screen apart are not, and joining them would repaint the band nobody
/// touched — the whole reason D2 exists. Past the cap the rects are merged
/// anyway, smallest union first: a long list is worse than a slightly larger
/// one, and painting more than asked for is always correct.
fn merge_rects(rects: &mut Vec<Rect>) {
    /// A merge may grow the covered area by this much and still be a win.
    const GROWTH_ALLOWED: f32 = 0.25;
    /// The most rects a frame may report (ADR 0055 D2, `RectSet::MAX`).
    const MAX_RECTS: usize = 32;

    fn area(r: Rect) -> f32 {
        r.width.max(0.0) * r.height.max(0.0)
    }

    // Pass 1: join cheap pairs until none is left. Each join removes one rect,
    // so the loop runs at most `len` times and the lists are short.
    'join: loop {
        for i in 0..rects.len() {
            for j in (i + 1)..rects.len() {
                let sum = area(rects[i]) + area(rects[j]);
                let joined = union_of(rects[i], rects[j]);
                if area(joined) - sum <= sum * GROWTH_ALLOWED {
                    rects[i] = joined;
                    rects.remove(j);
                    continue 'join;
                }
            }
        }
        break;
    }
    // Pass 2: over the cap, join the pair whose union is smallest.
    while rects.len() > MAX_RECTS {
        let (mut bi, mut bj, mut best) = (0usize, 1usize, f32::INFINITY);
        for i in 0..rects.len() {
            for j in (i + 1)..rects.len() {
                let joined = union_of(rects[i], rects[j]);
                if area(joined) < best {
                    best = area(joined);
                    bi = i;
                    bj = j;
                }
            }
        }
        rects[bi] = union_of(rects[bi], rects[bj]);
        rects.remove(bj);
    }
}

/// The smallest rect containing both.
fn union_of(a: Rect, b: Rect) -> Rect {
    let x = a.x.min(b.x);
    let y = a.y.min(b.y);
    let x1 = (a.x + a.width).max(b.x + b.width);
    let y1 = (a.y + a.height).max(b.y + b.height);
    Rect {
        x,
        y,
        width: x1 - x,
        height: y1 - y,
    }
}

/// Where the two lists line up again after one contiguous insertion or removal.
///
/// Accepted only when everything past that point is identical, so the guess can
/// never hide a changed op: the common frame (a box appeared or went away and
/// nothing else moved) realigns, anything more tangled does not and falls back
/// to repainting both versions item by item.
fn resync(
    previous: &DisplayList,
    previous_keys: &[u64],
    i: usize,
    current: &DisplayList,
    current_keys: &[u64],
    j: usize,
) -> Option<(usize, usize)> {
    /// A longer insertion than this is not worth realigning: it is not the
    /// "one box appeared" shape a frame usually has.
    const MAX_SKIP: usize = 4;
    for skip in 1..=MAX_SKIP {
        if tails_match(previous, previous_keys, i, current, current_keys, j + skip) {
            return Some((i, j + skip));
        }
        if tails_match(previous, previous_keys, i + skip, current, current_keys, j) {
            return Some((i + skip, j));
        }
    }
    None
}

/// Whether both lists hold the same ops from these indices to their end.
fn tails_match(
    previous: &DisplayList,
    previous_keys: &[u64],
    i: usize,
    current: &DisplayList,
    current_keys: &[u64],
    j: usize,
) -> bool {
    let (left, right) = (&previous.items, &current.items);
    i <= left.len()
        && j <= right.len()
        && left.len() - i == right.len() - j
        && (i..left.len()).zip(j..right.len()).all(|(a, b)| {
            same_op(
                &left[a],
                key_at(previous_keys, a),
                &right[b],
                key_at(current_keys, b),
            )
        })
}

/// The pixel identity of an op, when the op carries pixels of its own.
///
/// Two images are the same picture when they come from the same decoded source
/// at the same size and byte length; comparing the bytes themselves would walk
/// every pixel of every image on every frame, which is what a diff must not do.
/// An image re-fetched under the same source, size and length would go
/// unnoticed — inline SVG and data URLs are keyed by their own markup, so they
/// cannot hit that case.
pub(super) fn image_key(src: &str, width: u32, height: u32, len: usize) -> u64 {
    // FNV-1a over the source, then the shape: both cheap and stable per frame.
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in src.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash ^ u64::from(width).wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ u64::from(height).wrapping_mul(0xc2b2_ae3d_27d4_eb4f)
        ^ u64::try_from(len).unwrap_or(u64::MAX)
}

/// Whether two ops paint the same pixels.
///
/// Images are compared by their key and their geometry instead of their bytes;
/// every other op is plain data and compares directly.
fn same_op(
    a: &swiftforge_display::DisplayItem,
    a_key: u64,
    b: &swiftforge_display::DisplayItem,
    b_key: u64,
) -> bool {
    use swiftforge_display::Paint;
    match (&a.paint, &b.paint) {
        (
            Paint::Image {
                rect: ra,
                img_width: wa,
                img_height: ha,
                ..
            },
            Paint::Image {
                rect: rb,
                img_width: wb,
                img_height: hb,
                ..
            },
        ) => {
            a.node == b.node
                && a.clip == b.clip
                && ra == rb
                && wa == wb
                && ha == hb
                && a_key == b_key
        }
        _ => a == b,
    }
}

/// The key of the item at `index`, with `0` for ops that carry none.
fn key_at(keys: &[u64], index: usize) -> u64 {
    keys.get(index).copied().unwrap_or(0)
}

/// The area a paint op can touch, in CSS pixels.
fn paint_bounds(paint: &swiftforge_display::Paint) -> Rect {
    use swiftforge_display::Paint;
    match paint {
        Paint::FillRect { rect, .. }
        | Paint::Gradient { rect, .. }
        | Paint::BorderRect { rect, .. }
        | Paint::BackdropBlur { rect, .. }
        | Paint::Image { rect, .. } => *rect,
        Paint::BoxShadow {
            rect,
            dx,
            dy,
            blur,
            spread,
            inset,
            ..
        } => {
            // An inset shadow is cast inwards and stays inside the box; an outer
            // one reaches past it by its blur, its spread and its offset.
            if *inset {
                return *rect;
            }
            let reach = blur.abs() + spread.abs();
            Rect {
                x: rect.x - reach - dx.abs(),
                y: rect.y - reach - dy.abs(),
                width: rect.width + 2.0 * (reach + dx.abs()),
                height: rect.height + 2.0 * (reach + dy.abs()),
            }
        }
        // The canvas carries no text (the host shapes it), but a run that
        // changed still widens the region, so the host redraws over fresh pixels.
        Paint::TextRun {
            x,
            baseline_y,
            font_size,
            text,
            ..
        } => {
            let width = font_size * text.chars().count() as f32;
            Rect {
                x: *x,
                y: baseline_y - font_size,
                width: width.max(*font_size),
                height: font_size * 2.0,
            }
        }
    }
}
