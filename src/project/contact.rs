//! Authored plant intervals in clip time. Displacement is the supplied
//! world motion over the interval, never an instruction to move the host.
use super::{Clip, Project, V};
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Deserialize)]
pub(super) struct Contact {
    pins: Vec<usize>,
    targets: Vec<V>,
    start: usize,
    end: usize,
    ease_in: usize,
    ease_out: usize,
    displacement: V,
    weight: f32,
    tolerance: f32,
}

impl Clip {
    pub(super) fn validate_contacts(&self, count: usize) -> Result<(), String> {
        let mut intervals: HashMap<usize, Vec<(usize, usize)>> = HashMap::new();
        for c in &self.contacts {
            if !(1..=2).contains(&c.pins.len())
                || c.pins.len() != c.targets.len()
                || c.end > self.length
                || c.start > c.end
                || c.ease_in.saturating_add(c.ease_out) > c.end - c.start
                || !(0.0..=1.0).contains(&c.weight)
                || c.tolerance < 0.
                || !c.displacement.length().is_finite()
                || (c.pins.len() == 2 && (c.targets[0] - c.targets[1]).length() < 0.0001)
            {
                return Err(format!("invalid contact in {}", self.title));
            }
            for &id in &c.pins {
                if id >= count {
                    return Err("invalid contact pin".into());
                }
                intervals.entry(id).or_default().push((c.start, c.end));
            }
        }
        for list in intervals.values_mut() {
            list.sort_unstable();
            if list.windows(2).any(|w| w[0].1 >= w[1].0) {
                return Err("conflicting contact intervals".into());
            }
        }
        Ok(())
    }
}
fn fade(x: f32, len: usize) -> f32 {
    if len == 0 {
        return 1.;
    }
    let t = (x / len as f32).clamp(0., 1.);
    t * t * (3. - 2. * t)
}
impl Project {
    pub(super) fn plant(&self, clip: &Clip, t: f32, p: &mut [V]) {
        if clip.contacts.is_empty() {
            return;
        }
        let solver = self.solver(clip, t);
        let mut held = Vec::new();
        for c in &clip.contacts {
            let elapsed = t - c.start as f32;
            let left = c.end as f32 - t;
            if elapsed < 0. || left < 0. {
                continue;
            }
            let u = elapsed / (c.end - c.start).max(1) as f32;
            let weight = c.weight * fade(elapsed, c.ease_in) * fade(left, c.ease_out);
            if weight <= 0. {
                continue;
            }
            for (&id, &world) in c.pins.iter().zip(&c.targets) {
                let pin = &self.doc.points[id];
                let ctrl = solver.control(id);
                if ctrl.locked || pin.fixed || (pin.attachment.is_some() && ctrl.follow) {
                    continue;
                }
                let target = world - c.displacement * u;
                held.push((id, p[id].lerp(target, weight)));
            }
        }
        if !held.is_empty() {
            solver.place(p, &held);
            solver.project(p, 48, &held);
        }
    }
}

impl Contact {
    fn covers(&self, t: f32) -> bool {
        self.weight > 0.
            && t >= (self.start + self.ease_in) as f32
            && t <= (self.end - self.ease_out) as f32
    }
}

impl Project {
    /// Nearest reachable phase of a shared support. A moving support gives a
    /// least-squares projection on its trajectory, independent of anatomy.
    pub(super) fn support_frame(&self, name: &str, time: f32, positions: &[V]) -> Option<f32> {
        let next = self.doc.clips.iter().find(|c| c.title == name)?;
        if positions.len() != self.doc.points.len() {
            return None;
        }
        let mut best = None;
        let mut score = f32::INFINITY;
        for c in &next.contacts {
            if c.weight <= 0. || c.displacement.sq() < 1e-6 || c.start == c.end {
                continue;
            }
            if !self
                .clip()
                .contacts
                .iter()
                .any(|src| src.covers(time) && c.pins.iter().all(|i| src.pins.contains(i)))
            {
                continue;
            }
            let span = (c.end - c.start) as f32;
            let mut offset = V::default();
            for (&i, &target) in c.pins.iter().zip(&c.targets) {
                offset += target - positions[i];
            }
            let u = (offset.dot(c.displacement) / (c.pins.len() as f32 * c.displacement.sq()))
                .clamp(c.ease_in as f32 / span, 1. - c.ease_out as f32 / span);
            let error = c
                .pins
                .iter()
                .zip(&c.targets)
                .map(|(&id, &goal)| (goal - c.displacement * u - positions[id]).sq())
                .sum::<f32>()
                / c.pins.len() as f32;
            let frame = c.start as f32 + span * u;
            if error < score && frame < next.length as f32 {
                best = Some(frame);
                score = error;
            }
        }
        best
    }
    // Pull the incoming contact towards its moving target. Smooth takeover
    // starts at zero weight, even when interrupted by a third clip.
    pub(super) fn handoff(&self, p: &mut [V], t: f32, u: f32) {
        let clip = self.clip();
        let solver = self.solver(clip, t);
        for c in &clip.contacts {
            if t < c.start as f32 || t > c.end as f32 {
                continue;
            }
            let q = (t - c.start as f32) / (c.end - c.start).max(1) as f32;
            let w = (u * 2.).min(1.);
            for (&i, &goal) in c.pins.iter().zip(&c.targets) {
                let a = &self.doc.points[i];
                let ctrl = solver.control(i);
                if ctrl.locked || a.fixed || (a.attachment.is_some() && ctrl.follow) {
                    continue;
                }
                p[i] = p[i].lerp(
                    goal - c.displacement * q,
                    w * w
                        * (3. - 2. * w)
                        * c.weight
                        * fade(t - c.start as f32, c.ease_in)
                        * fade(c.end as f32 - t, c.ease_out),
                );
            }
        }
    }
    /// Follow world travel from the first sample of a plant. Existing
    /// offsets decay with the same blend as the rest of the pose.
    pub(super) fn preserve_support(
        &self,
        p: &mut [V],
        entry: f32,
        t: f32,
        fade: f32,
    ) -> Vec<(usize, V)> {
        let clip = self.clip();
        let solver = self.solver(clip, t);
        let mut held = vec![];
        for c in &clip.contacts {
            if !c.covers(entry) || c.weight < 1. {
                continue;
            }
            let step = c.displacement / ((c.end - c.start).max(1) as f32);
            if c.pins.iter().any(|&id| {
                let a = &self.doc.points[id];
                let ctrl = solver.control(id);
                ctrl.locked || a.fixed || (a.attachment.is_some() && ctrl.follow)
            }) {
                continue;
            }
            let elapsed = t - entry;
            let limit = (clip.length as f32) * 0.5;
            let adjusted = if elapsed.abs() > limit {
                elapsed - elapsed.signum() * 2. * limit
            } else {
                elapsed
            };
            let dt = adjusted.clamp(c.start as f32 - entry, c.end as f32 - entry);
            for &id in &c.pins {
                p[id] -= step * (dt * (1. - fade));
                if c.covers(t) && elapsed == adjusted {
                    held.push((id, p[id]));
                }
            }
        }
        held
    }
}
