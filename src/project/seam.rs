//! Mesh-space joins. Only the two edge endpoints and their optional
//! neighbourhood are affected. The input is in stable document layer order.
use super::{Layer, Point, Project, V};
use serde::Deserialize;

#[derive(Clone, Copy, Deserialize, Default, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Mode {
    #[default]
    Weld,
    Region,
    Shared,
    Section,
    Angle,
    Distance,
    Probe,
}

#[derive(Deserialize, Default, Clone, Copy)]
struct Options {
    #[serde(default)]
    mode: Mode,
    #[serde(default)]
    slide: f32,
    #[serde(default)]
    start: f32,
    #[serde(default)]
    end: f32,
    #[serde(default)]
    disabled: bool,
    #[serde(default)]
    area: f32,
}
#[derive(Deserialize)]
pub(super) struct Seam {
    #[serde(flatten)]
    opts: Options,
    other: usize,
    edge: [usize; 2],
    paired: [usize; 2],
    overlap: f32,
    radius: f32,
    width: f32,
    limit: f32,
}

struct Span {
    ends: [usize; 2],
    // Vertex id, longitudinal coordinate and influence in bind space.
    support: Vec<(usize, f32, f32)>,
    width: f32,
}

impl Span {
    fn new(l: &Layer, ends: [usize; 2], base: usize, radius: f32) -> Result<Self, String> {
        if l.coords.is_none() || ends.iter().any(|&i| i >= l.uv.len()) {
            return Err("seam needs two custom mesh vertices".into());
        }
        let [a, b] = ends.map(|i| l.rest_vertex(i));
        let axis = b - a;
        let width = axis.length();
        if width < 0.0001 || !width.is_finite() {
            return Err("empty seam edge".into());
        }
        let mut support = vec![];
        for i in 0..l.uv.len() {
            if ends.contains(&i) {
                continue;
            }
            let d = l.rest_vertex(i) - a;
            let u = (d.dot(axis) / axis.sq()).clamp(0., 1.);
            let distance = (d - axis * u).length();
            let weight = if distance < 0.0001 {
                1.
            } else if distance < radius {
                let x = 1. - distance / radius;
                x * x * (3. - 2. * x)
            } else {
                continue;
            };
            support.push((base + i, u, weight));
        }
        Ok(Self {
            ends: ends.map(|i| i + base),
            support,
            width,
        })
    }
    fn endpoints(&self, p: &[Point]) -> [V; 2] {
        self.ends.map(|i| V {
            x: p[i][0],
            y: p[i][1],
        })
    }
    fn move_to(&self, p: &mut [Point], targets: [V; 2]) {
        let old = self.endpoints(p);
        let shifts = [targets[0] - old[0], targets[1] - old[1]];
        for &(i, u, w) in &self.support {
            let v = V {
                x: p[i][0],
                y: p[i][1],
            };
            let target = if w == 1. {
                targets[0].lerp(targets[1], u)
            } else {
                v + shifts[0].lerp(shifts[1], u) * w
            };
            p[i] = target.into();
        }
        for (index, v) in self.ends.into_iter().zip(targets) {
            p[index] = v.into();
        }
    }
}

pub(super) struct Join {
    opts: Options,
    copy: (usize, usize, usize),
    a: Span,
    b: Span,
    overlap: f32,
    protect: f32,
    limit: f32,
}
pub(super) fn compile(layers: &[Layer]) -> Result<Vec<Join>, String> {
    let mut base = vec![0];
    for l in layers {
        base.push(base.last().unwrap() + l.uv.len());
    }
    let mut joins = vec![];
    let mut occupied = std::collections::HashSet::new();
    let mut followers = std::collections::HashSet::new();
    for (i, l) in layers.iter().enumerate() {
        for s in &l.seams {
            if i == s.other
                || s.other >= layers.len()
                || !(0.0..=1.0).contains(&s.width)
                || !(1.0..=10.0).contains(&s.limit)
                || !(0.0..=100000.0).contains(&s.radius)
                || s.overlap.abs() > 10000.
            {
                return Err("invalid seam".into());
            }
            let a = Span::new(l, s.edge, base[i], s.radius)?;
            let b = Span::new(&layers[s.other], s.paired, base[s.other], s.radius)?;
            let o = s.opts;
            if !(0.0..=10000.).contains(&o.slide)
                || !(0.0..=1.).contains(&o.area)
                || !(-100000.0..=100000.).contains(&o.start)
                || !(-100000.0..=100000.).contains(&o.end)
                || (matches!(o.mode, Mode::Angle | Mode::Distance)
                    && (o.end - o.start).abs() < 0.0001)
            {
                return Err("invalid interface settings".into());
            }
            if o.disabled || o.mode == Mode::Probe {
                continue;
            }
            if o.mode == Mode::Shared
                && (!followers.insert(i)
                    || l.uv != layers[s.other].uv
                    || l.indices != layers[s.other].indices)
            {
                return Err("shared surface requires matching topology and a single driver".into());
            }
            if matches!(o.mode, Mode::Weld | Mode::Region | Mode::Section)
                && a.ends
                    .iter()
                    .chain(b.ends.iter().filter(|_| o.mode == Mode::Weld))
                    .any(|id| !occupied.insert(*id))
            {
                return Err("seam endpoint already attached".into());
            }
            joins.push(Join {
                opts: o,
                copy: (base[i], base[s.other], l.uv.len()),
                a,
                b,
                overlap: s.overlap,
                protect: s.width,
                limit: s.limit,
            });
        }
    }
    for (i, l) in layers.iter().enumerate() {
        for s in l.seams.iter().filter(|s| !s.opts.disabled) {
            if followers.contains(&s.other)
                || (followers.contains(&i) && s.opts.mode != Mode::Shared)
            {
                return Err("a shared follower cannot drive other constraints".into());
            }
        }
    }
    joins.sort_by_key(|s| match s.opts.mode {
        Mode::Angle | Mode::Distance => 0,
        Mode::Section => 1,
        Mode::Weld => 2,
        Mode::Region => 3,
        Mode::Shared | Mode::Probe => 4,
    });
    Ok(joins)
}

// A later seam can fold a mesh even when its individual layer passed
// flip protection. Keep both spans pinned, project the free vertices only.
pub(super) struct Guard {
    pub(super) ids: [usize; 3],
    pub(super) free: [bool; 3],
    pub(super) min_area: f32,
}
pub(super) fn guards(layers: &[Layer], joins: &[Join]) -> Vec<Guard> {
    if joins.is_empty() {
        return vec![];
    }
    let mut fixed = vec![false; layers.iter().map(|l| l.uv.len()).sum()];
    let mut floors = vec![0.1_f32; fixed.len()];
    let mut protect = vec![false; fixed.len()];
    for j in joins {
        if j.opts.mode == Mode::Shared {
            continue;
        }
        let (start, _, n) = j.copy;
        for v in start..start + n {
            floors[v] = floors[v].max(j.opts.area);
            protect[v] = true;
        }
        if matches!(j.opts.mode, Mode::Angle | Mode::Distance) {
            continue;
        }
        for s in [&j.a, &j.b]
            .into_iter()
            .take(if j.opts.mode == Mode::Weld { 2 } else { 1 })
        {
            for i in s.ends {
                fixed[i] = true;
            }
            for &(i, _, weight) in &s.support {
                if weight == 1. {
                    fixed[i] = true;
                }
            }
        }
    }
    let mut constraints = vec![];
    let mut base = 0;
    for l in layers {
        if protect[base] || fixed[base..base + l.uv.len()].contains(&true) {
            for &tri in l.indices.as_chunks::<3>().0 {
                let [a, b, c] = tri.map(|i| l.rest_vertex(i));
                let ids = tri.map(|i| base + i);
                let free = ids.map(|i| !fixed[i]);
                let min_area = (b - a).cross(c - a) * floors[base];
                if min_area.abs() > 1e-7 && free.contains(&true) {
                    constraints.push(Guard {
                        ids,
                        free,
                        min_area,
                    });
                }
            }
        }
        base += l.uv.len();
    }
    constraints
}

impl Guard {
    pub(super) fn project(&self, points: &mut [Point]) -> bool {
        let [a, b, c] = self.ids.map(|i| super::math::v(points[i][0], points[i][1]));
        let area = (b - a).cross(c - a);
        if area / self.min_area >= 0.98 {
            return false;
        }
        let mut gradients = [(b - c).perp(), (c - a).perp(), (a - b).perp()];
        for (g, movable) in gradients.iter_mut().zip(self.free) {
            if !movable {
                *g = V::default();
            }
        }
        let norm = gradients.iter().map(|g| g.sq()).sum::<f32>();
        if norm < 1e-8 {
            return false;
        }
        let step = (self.min_area - area) / norm;
        for ((id, x), g) in self.ids.into_iter().zip([a, b, c]).zip(gradients) {
            points[id] = (x + g * step).into();
        }
        true
    }
}

impl Project {
    pub(super) fn stitch(&self, p: &mut [Point]) {
        if self.joins.is_empty() {
            return;
        }
        let mut held = Vec::with_capacity(self.joins.len());
        for join in &self.joins {
            let [a, b] = join.a.endpoints(p);
            let [c, d] = join.b.endpoints(p);
            let o = join.opts;
            if o.mode == Mode::Shared {
                continue;
            }
            if o.mode != Mode::Weld {
                let ab = b - a;
                let cd = d - c;
                if ab.length() < 1e-5 || cd.length() < 1e-5 {
                    continue;
                }
                let axis = ab.normal();
                let center = (a + b) * 0.5;
                let target = (c + d) * 0.5;
                if matches!(o.mode, Mode::Angle | Mode::Distance) {
                    let driver = if o.mode == Mode::Angle {
                        ab.cross(cd).abs().atan2(ab.dot(cd)).to_degrees()
                    } else {
                        (target - center).length()
                    };
                    let t = ((driver - o.start) / (o.end - o.start)).clamp(0., 1.);
                    let delta = axis.perp() * (join.overlap * t * t * (3. - 2. * t));
                    join.a.move_to(p, [a + delta, b + delta]);
                    continue;
                }
                let extent = ab
                    .length()
                    .clamp(join.a.width * join.protect, join.a.width * join.limit);
                let half = axis * (extent * 0.5);
                let mut mid = center;
                if o.mode == Mode::Region {
                    let along = cd.normal();
                    let travel = o
                        .slide
                        .min((cd.length() * 0.5 - half.dot(along).abs()).max(0.));
                    // With signed depth, keep even the shallower end inside the socket.
                    let depth = if join.overlap == 0. {
                        0.
                    } else {
                        join.overlap + join.overlap.signum() * half.dot(along.perp()).abs()
                    };
                    mid = target
                        + along * (center - target).dot(along).clamp(-travel, travel)
                        + along.perp() * depth;
                }
                let ends = [mid - half, mid + half];
                join.a.move_to(p, ends);
                held.push((&join.a, ends));
                continue;
            }
            let middle = (a + b + c + d) * 0.25;
            let both = ((b - a) + (d - c)) * 0.5;
            let axis = if both.length() > 0.0001 {
                both.normal()
            } else if (b - a).length() > 0.0001 {
                (b - a).normal()
            } else {
                super::math::v(1., 0.)
            };
            let rest = (join.a.width + join.b.width) * 0.5;
            let width = both.length().clamp(rest * join.protect, rest * join.limit);
            let normal = axis.perp() * (join.overlap * 0.5);
            let half = axis * (width * 0.5);
            let left = [middle - half - normal, middle + half - normal];
            let right = [middle - half + normal, middle + half + normal];
            join.a.move_to(p, left);
            join.b.move_to(p, right);
            held.push((&join.a, left));
            held.push((&join.b, right));
        }
        // Neighbouring falloffs must not move already constrained endpoints.
        for (side, ends) in held {
            for (i, v) in side.ends.into_iter().zip(ends) {
                p[i] = v.into();
            }
            for &(i, u, w) in &side.support {
                if w == 1. {
                    p[i] = ends[0].lerp(ends[1], u).into();
                }
            }
        }
        for _ in 0..32 {
            let mut changed = false;
            for g in &self.guards {
                changed |= g.project(p);
            }
            if !changed {
                break;
            }
        }
        for j in &self.joins {
            if j.opts.mode == Mode::Shared {
                let (to, from, n) = j.copy;
                p.copy_within(from..from + n, to);
            }
        }
    }
}
