//! Timer queue: setTimeout/setInterval with a virtual clock.

use std::collections::BTreeMap;

/// A scheduled timer.
#[derive(Clone)]
pub struct Timer {
    pub id: u64,
    pub due: f64,
    pub interval: Option<f64>,
    pub callback: swiftforge_js::Value,
    /// How many times this timer has fired (used to bound runaway intervals).
    pub fires: u64,
}

/// A queue of timers ordered by due time, plus a requestAnimationFrame queue
/// driven by a controllable clock (each frame advances the clock by 16ms).
#[derive(Default)]
pub struct TimerQueue {
    next_id: u64,
    now: f64,
    timers: BTreeMap<u64, Timer>,
    /// rAF callbacks scheduled for the next frame.
    raf: Vec<(u64, swiftforge_js::Value)>,
    raf_next_id: u64,
}

impl TimerQueue {
    pub fn new() -> Self {
        TimerQueue::default()
    }

    pub fn now(&self) -> f64 {
        self.now
    }

    pub fn schedule(
        &mut self,
        delay: f64,
        interval: Option<f64>,
        callback: swiftforge_js::Value,
    ) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let due = self.now + delay.max(0.0);
        self.timers.insert(
            id,
            Timer {
                id,
                due,
                interval,
                callback,
                fires: 0,
            },
        );
        id
    }

    pub fn clear(&mut self, id: u64) {
        self.timers.remove(&id);
    }

    /// Return the id of the next timer to fire (without advancing), if any.
    pub fn next_due(&self) -> Option<u64> {
        self.timers
            .values()
            .min_by(|a, b| a.due.partial_cmp(&b.due).unwrap())
            .map(|t| t.id)
    }

    /// Fire the next timer regardless of its due time (legacy drain helper).
    pub fn fire_next(&mut self) -> Option<swiftforge_js::Value> {
        let id = self.next_due()?;
        let due = self.timers.get(&id).unwrap().due;
        self.now = self.now.max(due);
        self.fire_id(id)
    }

    /// Fire the earliest timer only if its due time has been reached.
    pub fn fire_due(&mut self) -> Option<swiftforge_js::Value> {
        let id = self.next_due()?;
        let due = self.timers.get(&id).unwrap().due;
        if due > self.now {
            return None;
        }
        self.fire_id(id)
    }

    /// Advance the virtual clock by `ms`, for a host that draws frames in real
    /// time: a `setTimeout(…, 50)` then fires about 50 ms later, not after a
    /// fixed number of frames.
    pub fn advance_by(&mut self, ms: f64) {
        if ms.is_finite() && ms > 0.0 {
            self.now += ms;
        }
    }

    /// Milliseconds until the earliest timer is due, or `None` when no timer
    /// waits. A loop of its own (a worker's) sleeps that long before it fires.
    pub fn next_due_in(&self) -> Option<f64> {
        let id = self.next_due()?;
        let due = self.timers.get(&id)?.due;
        Some((due - self.now).max(0.0))
    }

    /// Whether a timer is due now, or within `ms` of the virtual clock.
    ///
    /// A host that draws in real time asks this before a frame. A timer due in
    /// 50 ms must not make the page draw at 60 Hz for 50 ms (ADR 0055 D1).
    pub fn due_within(&self, ms: f64) -> bool {
        let horizon = self.now + ms.max(0.0);
        self.timers.values().any(|timer| timer.due <= horizon)
    }

    /// Take the callbacks queued for the next animation frame without moving
    /// the clock: the host already advanced it by the real frame time.
    pub fn take_raf(&mut self) -> Vec<swiftforge_js::Value> {
        std::mem::take(&mut self.raf)
            .into_iter()
            .map(|(_, cb)| cb)
            .collect()
    }

    /// Advance the virtual clock to the earliest pending timer's due time.
    pub fn advance_to_next_due(&mut self) -> bool {
        let Some(id) = self.next_due() else {
            return false;
        };
        let due = self.timers.get(&id).unwrap().due;
        if due > self.now {
            self.now = due;
        }
        true
    }

    fn fire_id(&mut self, id: u64) -> Option<swiftforge_js::Value> {
        let timer = self.timers.get(&id)?.clone();
        // Bound runaway intervals: a `setInterval` reschedules itself forever,
        // so draining timers in virtual time would never terminate. After a
        // generous number of fires, drop it. One-shot timeouts are unaffected.
        let max_fires = std::env::var("SF_INTERVAL_MAX")
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(1000);
        if let Some(interval) = timer.interval {
            if timer.fires >= max_fires {
                self.timers.remove(&id);
                return Some(timer.callback);
            }
            if let Some(t) = self.timers.get_mut(&id) {
                t.due = self.now + interval;
                t.fires += 1;
            }
        } else {
            self.timers.remove(&id);
        }
        Some(timer.callback)
    }

    /// Schedule a requestAnimationFrame callback for the next frame.
    pub fn schedule_raf(&mut self, callback: swiftforge_js::Value) -> u64 {
        let id = self.raf_next_id;
        self.raf_next_id += 1;
        self.raf.push((id, callback));
        id
    }

    pub fn cancel_raf(&mut self, id: u64) {
        self.raf.retain(|(i, _)| *i != id);
    }

    /// Advance the clock by one frame (16ms) and return the rAF callbacks to run.
    pub fn next_frame(&mut self) -> Vec<swiftforge_js::Value> {
        self.now += 16.0;
        std::mem::take(&mut self.raf)
            .into_iter()
            .map(|(_, cb)| cb)
            .collect()
    }

    pub fn has_raf(&self) -> bool {
        !self.raf.is_empty()
    }

    pub fn len(&self) -> usize {
        self.timers.len()
    }
}
