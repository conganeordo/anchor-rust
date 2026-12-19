//! Pin-local surface fields and circular, constant-width strip coordinates.
use super::{Layer, V};
use serde::Deserialize;

#[derive(Deserialize)]
pub(super) struct Field {
    pin: usize,
    center: V,
    rest: V,
    radius: f32,
    gain: f32,
    cap: f32,
}

#[derive(Deserialize)]
pub(super) struct Strip {
    pub(super) pins: [usize; 3],
    #[serde(default)]
    pub(super) swing: bool,
    from: f32,
    to: f32,
    round: f32,
}

impl Layer {
    pub(super) fn check_deform(&self, n: usize) -> Result<(), String> {
        if (self.strip.is_some() || !self.fields.is_empty() || self.cut.is_some())
            && self.coords.is_none()
        {
            return Err("deformation requires a custom mesh".into());
        }
        if self
            .cut
            .is_some_and(|[a, b]| a == b || a >= self.uv.len() || b >= self.uv.len())
        {
            return Err("invalid clip edge".into());
        }
        for f in &self.fields {
            if f.pin >= n
                || !(0.01..=100000.).contains(&f.radius)
                || f.gain.abs() > 4.
                || !(0.0..=100000.).contains(&f.cap)
                || [f.rest.x, f.rest.y, f.center.x, f.center.y]
                    .iter()
                    .any(|x| x.abs() > 1000.)
            {
                return Err("invalid deformation field".into());
            }
        }
        if let Some(s) = &self.strip {
            let [a, b, c] = s.pins;
            if a == b
                || b == c
                || a == c
                || a.max(b).max(c) >= n
                || s.from >= s.to
                || s.from < -4.
                || s.to > 6.
                || !(0.01..=1.).contains(&s.round)
            {
                return Err("invalid strip".into());
            }
        }
        Ok(())
    }

    pub(super) fn deform(&self, p: &[V], vertices: &mut [V], map: impl Fn(V) -> V) {
        if let Some(strip) = &self.strip {
            let [a, b, c] = strip.pins.map(|i| p[i]);
            let u = (b - a).normal();
            let v = (c - b).normal();
            let l = (b - a).length();
            let m = (c - b).length();
            let turn = u.cross(v).atan2(u.dot(v));
            let k = l.min(m) * strip.round;
            let r = k / (turn.abs() * 0.5).tan().max(1e-6);
            if l.min(m) > 0.001 {
                for (q, &[x, y]) in vertices.iter_mut().zip(&self.uv) {
                    let t = strip.from + (strip.to - strip.from) * y - 1.;
                    let d = t * if t < 0. { l } else { m };
                    let w = (x - 0.5) * self.size.x;
                    let (center, tangent) = if d <= -k || turn.abs() < 0.0001 {
                        (b + u * d, u)
                    } else if d >= k {
                        (b + v * d, v)
                    } else {
                        let dir = u.rotate(turn * (0.5 + 0.5 * d / k));
                        (
                            b - u * k + (dir.perp() - u.perp()) * (r * turn.signum()),
                            dir,
                        )
                    };
                    // At tight bends compress only the inside of the turn, continuously.
                    let side = -turn.signum();
                    let start = 0.55 * r;
                    let inside = side * w - start;
                    let width = if inside > 0. && turn.abs() > 0.0001 {
                        let span = (0.40 * r).max(0.00001);
                        side * (start + span * (inside / (span + inside)))
                    } else {
                        w
                    };
                    *q = center + tangent.perp() * width;
                }
            }
        }
        if self.fields.is_empty() {
            return;
        }
        let base = vertices.to_vec();
        let mut sums = vec![0_f32; vertices.len()];
        for f in &self.fields {
            let delta = (p[f.pin] - map(f.rest)) * f.gain;
            let delta = delta.normal() * delta.length().min(f.cap);
            for (i, &[x, y]) in self.uv.iter().enumerate() {
                let dist = super::math::v(
                    (x - f.center.x) * self.size.x,
                    (y - f.center.y) * self.size.y,
                )
                .length();
                let u = (1. - dist / f.radius).max(0.);
                let weight = u * u * (3. - 2. * u);
                sums[i] += weight;
                vertices[i] += delta * weight;
            }
        }
        for (i, q) in vertices.iter_mut().enumerate() {
            *q = base[i].lerp(*q, 1. / sums[i].max(1.));
        }
        // Reduce the combined displacement, never accept a new inverted triangle.
        for _ in 0..12 {
            if self.indices.as_chunks::<3>().0.iter().all(|&[a, b, c]| {
                let signed = |v: &[V]| (v[b] - v[a]).cross(v[c] - v[a]);
                let area = signed(&base);
                signed(vertices) * area >= 0.16 * area * area
            }) {
                return;
            }
            for (q, &old) in vertices.iter_mut().zip(&base) {
                *q = old.lerp(*q, 0.5)
            }
        }
        vertices.copy_from_slice(&base);
    }
}
