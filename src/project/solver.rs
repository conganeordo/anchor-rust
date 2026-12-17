use super::{
    math::{v, V},
    Project,
};
use std::f64::consts::PI;
pub(super) struct Edge(pub usize, pub usize, pub f32);
impl Edge {
    fn other(&self, i: usize) -> Option<usize> {
        if i == self.0 {
            Some(self.1)
        } else if i == self.1 {
            Some(self.0)
        } else {
            None
        }
    }
}
const EPS: f32 = 0.00001;
pub(super) struct Solver<'a> {
    project: &'a Project,
    clip: &'a super::Clip,
    t: f32,
}
impl Project {
    pub(super) fn solver<'a>(&'a self, clip: &'a super::Clip, t: f32) -> Solver<'a> {
        Solver {
            project: self,
            clip,
            t,
        }
    }
}
impl std::ops::Deref for Solver<'_> {
    type Target = Project;
    fn deref(&self) -> &Project {
        self.project
    }
}
impl Solver<'_> {
    pub(super) fn control(&self, i: usize) -> super::tracks::Control {
        let p = &self.doc.points[i];
        p.tracks
            .get(&self.clip.title)
            .and_then(|k| k.at(self.t))
            .unwrap_or(super::tracks::Control {
                follow: p.follow.unwrap_or(true),
                locked: p.locked,
                block: p.block,
                world: p.p,
            })
    }
    pub(super) fn anchored(&self, i: usize) -> bool {
        let c = self.control(i);
        self.doc.points[i].fixed || c.locked || c.block
    }
    pub(super) fn apply_targets(&self, p: &mut [V], targets: &[(usize, V)]) {
        if let [(id, target)] = targets {
            if self.limb(p, *id, *target) {
                return;
            }
        }
        if !targets.is_empty() {
            self.place(p, targets);
            if self.doc.mode != 2 {
                self.project(p, 64, targets);
            }
            self.project(p, 48, &[]);
        }
    }

    fn neighbors(&self, i: usize) -> Vec<(usize, f32)> {
        let mut neighbors = Vec::<(usize, f32)>::new();
        for e in &self.edges {
            let Some(j) = e.other(i) else { continue };
            if let Some(&(_, len)) = neighbors.iter().find(|&&(k, _)| k == j) {
                if (e.2 - len).abs() > EPS {
                    return vec![];
                }
            } else {
                neighbors.push((j, e.2))
            }
        }
        neighbors
    }
    pub(super) fn place(&self, p: &mut [V], targets: &[(usize, V)]) {
        let mut children = vec![Vec::new(); p.len()];
        let mut explicit = vec![false; p.len()];
        for &(i, _) in targets {
            explicit[i] = true;
        }
        for (i, pin) in self.doc.points.iter().enumerate() {
            if let Some(parent) = pin.parent {
                if !explicit[i] && !pin.fixed && !self.control(i).locked && self.control(i).follow {
                    children[parent].push(i);
                }
            }
        }
        let mut pending = targets.to_vec();
        while let Some((i, target)) = pending.pop() {
            let delta = target - p[i];
            p[i] = target;
            for &k in &children[i] {
                pending.push((k, p[k] + delta));
            }
        }
    }
    fn stationary(&self, positions: &[V], i: usize) -> bool {
        if self.anchored(i) {
            return true;
        }
        for layer in &self.doc.layers {
            if layer.soft || !layer.ids.contains(&i) {
                continue;
            }
            let mut fixed = layer.ids.iter().filter(|&&k| self.anchored(k));
            if let Some(&base) = fixed.next() {
                if fixed.any(|&k| (positions[k] - positions[base]).sq() > EPS) {
                    return true;
                }
            }
        }
        false
    }
    fn translate(&self, positions: &mut [V], i: usize, delta: V) -> bool {
        let mut seen = vec![false; positions.len()];
        let mut queue = vec![i];
        seen[i] = true;
        while let Some(k) = queue.pop() {
            if self.control(k).locked || self.control(k).block {
                return true;
            }
            if self.doc.points[k].rail.is_some() {
                return false;
            }
            for e in &self.edges {
                if let Some(j) = e.other(k) {
                    if !seen[j] {
                        queue.push(j);
                        seen[j] = true;
                    }
                }
            }
        }
        for (p, move_it) in positions.iter_mut().zip(seen) {
            if move_it {
                *p += delta
            }
        }
        true
    }
    /// Resolve a leaf with exactly one free joint and a stationary base.
    /// Fall back to the network projector when other constraints share the chain.
    pub(super) fn limb(&self, p: &mut [V], id: usize, target: V) -> bool {
        let points = &self.doc.points;
        let end = &points[id];
        if self.anchored(id) || end.rail.is_some() || end.hinge.is_some() {
            return false;
        }
        let [(j, b)] = self.neighbors(id)[..] else {
            return false;
        };
        let joint = &points[j];
        if self.anchored(j) || joint.rail.is_some() {
            return false;
        }
        let mut links = self.neighbors(j);
        if links.len() != 2 {
            return false;
        }
        links.retain(|&(i, _)| i != id);
        let [(k, a)] = links[..] else { return false };
        if !self.stationary(p, k) || points[k].hinge.is_some() || a.min(b) < EPS {
            return false;
        }
        let (lo, hi) = match joint.hinge {
            None => (-PI, PI),
            Some((x, y, lo, hi)) if (x, y) == (k, id) => {
                ((lo as f64).to_radians(), (hi as f64).to_radians())
            }
            Some((x, y, lo, hi)) if (x, y) == (id, k) => {
                ((-hi as f64).to_radians(), (-lo as f64).to_radians())
            }
            _ => return false,
        };
        let previous = p[j] - p[k];
        let angle = previous.angle(p[id] - p[j]);
        let mut dir = target - p[k];
        let d = dir.length();
        if d < EPS {
            dir = p[id] - p[k];
            if dir.length() < EPS {
                dir = previous
            }
        }
        if dir.length() < EPS {
            dir = v(1., 0.)
        }
        dir = dir.normal();
        let (a, b, d, eps) = (a as f64, b as f64, d as f64, EPS as f64);
        let raw = ((d * d - a * a - b * b) / (2. * a * b))
            .clamp(-1., 1.)
            .acos();
        let (pos, neg) = (raw.clamp(lo, hi), (-raw).clamp(lo, hi));
        let (ep, en) = ((raw - pos.abs()).abs(), (raw - neg.abs()).abs());
        let turn = if ep + eps < en {
            pos
        } else if en + eps < ep || angle < 0. {
            neg
        } else {
            pos
        };
        let (along, across) = (a + b * turn.cos(), b * turn.sin());
        let reach = along.hypot(across);
        if self.doc.mode == 1 && (reach - d).abs() > eps {
            let delta = target - (p[k] + dir * reach as f32);
            if !self.translate(p, k, delta) {
                return false;
            }
        }
        let ratio = if self.doc.mode == 2 && reach > eps {
            d / reach
        } else {
            1.
        };
        if reach < eps {
            let arm = if previous.length() > EPS {
                previous.normal()
            } else {
                dir.perp()
            };
            self.place(p, &[(j, p[k] + arm * a as f32), (id, p[k])]);
        } else {
            self.place(
                p,
                &[
                    (
                        j,
                        p[k] + dir.rotate(-across.atan2(along) as f32) * a as f32 * ratio as f32,
                    ),
                    (id, p[k] + dir * reach as f32 * ratio as f32),
                ],
            );
        }
        true
    }
    /// Solve in identical edge and joint order to the editor. Stopping early
    /// matters for parity on underconstrained networks.
    pub(super) fn project(&self, p: &mut [V], iterations: usize, held: &[(usize, V)]) {
        let mut mobility: Vec<_> = self
            .doc
            .points
            .iter()
            .enumerate()
            .map(|(i, a)| if self.anchored(i) { 0. } else { 1. / a.mass })
            .collect();
        for &(i, _) in held {
            mobility[i] = 0.;
        }
        let edges = if self.doc.mode == 2 {
            &[][..]
        } else {
            &self.edges[..]
        };
        for _ in 0..iterations {
            let mut error = 0f32;
            for &Edge(i, j, length) in edges {
                let (wa, wb) = (mobility[i], mobility[j]);
                if wa + wb == 0. {
                    continue;
                }
                let d = p[j] - p[i];
                let diff = d.length() - length;
                error = error.max(diff.abs());
                let dir = if d.length() > 0.0001 {
                    d.normal()
                } else {
                    v(0., 1.)
                };
                let correction = dir * diff / (wa + wb);
                p[i] += correction * wa;
                p[j] -= correction * wb;
            }
            for (i, pin) in self.doc.points.iter().enumerate() {
                if let Some((a, b, lo, hi)) = pin.hinge {
                    let (left, right) = (p[i] - p[a], p[b] - p[i]);
                    if left.sq().min(right.sq()) > EPS {
                        let angle = left.angle(right).to_degrees();
                        let limit = angle.clamp(lo, hi);
                        let diff = (limit - angle).to_radians();
                        if diff.abs() > 0.000001 {
                            error = error.max(diff.abs() * right.length());
                            let (wa, wb) = (mobility[a], mobility[b]);
                            if wa + wb > 0. {
                                if wa > 0. {
                                    p[a] = p[i] - left.rotate(-diff * wa / (wa + wb));
                                }
                                if wb > 0. {
                                    p[b] = p[i] + right.rotate(diff * wb / (wa + wb));
                                }
                            } else if mobility[i] > 0. {
                                let chord = p[b] - p[a];
                                if chord.length() > 0.001 {
                                    p[i] = (p[a] + p[b]) * 0.5
                                        + chord.perp()
                                            * 0.5
                                            * ((limit as f64).to_radians() * 0.5).tan() as f32;
                                }
                            }
                        }
                    }
                }
                if let (Some(origin), Some(angle)) = (pin.rail, pin.axis) {
                    if !self.anchored(i) {
                        let axis = v(1., 0.).rotate(angle.to_radians());
                        let shift = p[i] - origin;
                        let delta = axis * axis.dot(shift) - shift;
                        p[i] += delta;
                        error = error.max(delta.length());
                    }
                }
            }
            if error < 0.001 {
                break;
            }
        }
    }
}
