//! Mesh-space joins. Only the two edge endpoints and their optional
//! neighbourhood are affected. The input is in stable document layer order.
use super::{Layer, Point, Project, V};
use serde::Deserialize;

#[derive(Deserialize)]
pub(super) struct Seam {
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
            if a.ends
                .iter()
                .chain(b.ends.iter())
                .any(|id| !occupied.insert(*id))
            {
                return Err("seam endpoint already attached".into());
            }
            joins.push(Join {
                a,
                b,
                overlap: s.overlap,
                protect: s.width,
                limit: s.limit,
            });
        }
    }
    Ok(joins)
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
            held.push((left, right));
        }
        // Neighbouring falloffs must not move already constrained endpoints.
        for (j, (a, b)) in self.joins.iter().zip(held) {
            for (i, v) in
                j.a.ends
                    .into_iter()
                    .zip(a)
                    .chain(j.b.ends.into_iter().zip(b))
            {
                p[i] = v.into();
            }
        }
    }
}
