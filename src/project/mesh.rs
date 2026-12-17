use super::{
    math::{v, V},
    Layer, Pin, Point, Project,
};
use serde::Deserialize;
use std::f64::consts::TAU;

#[derive(Deserialize)]
pub(super) struct Effect {
    id: String,
    amount: f64,
    cycles: f64,
    damping: f64,
    enabled: bool,
    x: f32,
    y: f32,
}
impl Effect {
    fn validate(&self) -> Result<(), String> {
        if !(1.0..=100.).contains(&self.cycles) || !(0.01..=5.).contains(&self.damping) {
            return Err("invalid effect parameters".into());
        }
        if self.enabled
            && !matches!(
                self.id.as_str(),
                "弹簧" | "头发" | "裙摆" | "重力" | "呼吸" | "眨眼" | "圆形碰撞" | "波浪"
            )
        {
            return Err(format!(
                "unsupported effect '{}': bake a motion file in Godot",
                self.id
            ));
        }
        Ok(())
    }
    fn apply(&self, l: &Layer, verts: &mut [V], center: V, r: &Project, t: f32) {
        let phase = TAU * t as f64 * self.cycles / r.len() as f64;
        let ratio = self.cycles * r.fps() as f64 / (r.len() as f64 * 1.6);
        let (a, b) = (1. - ratio * ratio, 2. * self.damping * ratio);
        let amp = self.amount / 0.2f64.max(a.hypot(b));
        let lag = b.atan2(a);
        for ((vert, &uv), &distance) in verts.iter_mut().zip(&l.uv).zip(&l.distances) {
            let (x, y) = (uv[0] as f64, uv[1] as f64);
            let offset = match self.id.as_str() {
                "弹簧" => v((amp * (phase - lag).sin() * y) as f32, 0.),
                "头发" => v((amp * (phase - lag - 2. * y).sin() * y * y) as f32, 0.),
                "裙摆" => v(1., 0.35) * (amp * (phase - lag - TAU * x).sin() * y * y) as f32,
                "重力" => v(0., (self.amount * y * y) as f32),
                "呼吸" => (*vert - center) * 0.01 * self.amount as f32 * phase.sin() as f32,
                "眨眼" => v(
                    0.,
                    (center.y - vert.y)
                        * (phase.cos().max(0.).powi(40) * (self.amount / 12.).clamp(0., 1.)) as f32,
                ),
                "圆形碰撞" => {
                    let d = *vert - v(self.x, self.y);
                    let unit = if d.length() > 0. {
                        d.normal()
                    } else {
                        v(0., -1.)
                    };
                    unit * (self.amount as f32 - d.length()).max(0.)
                }
                "波浪" => v(0., (self.amount * (phase + TAU * x).sin()) as f32),
                _ => V::default(),
            };
            *vert += offset
                * if l.local.is_empty() {
                    1.
                } else {
                    (distance / 18.).min(1.)
                };
        }
    }
}

// Precompute bind-space weights once. At runtime each vertex needs only
// a weighted position and the rotation/scale of the least-squares fit.
pub(super) struct Fit {
    weights: Vec<f32>,
    coeff: Vec<V>,
    sum: f32,
    norm: f32,
    offset: V,
}
impl Fit {
    fn new(l: &Layer, pins: &[Pin], pixel: V, soft: bool) -> Self {
        let mut weights = Vec::with_capacity(l.ids.len());
        let mut src = V::default();
        let mut sum = 0f64;
        for (&id, &bind) in l.ids.iter().zip(&l.local) {
            let d = if soft {
                (pixel - bind).sq().max(0.00001)
            } else {
                1.
            };
            let weight = pins[id].influence as f64 / d as f64;
            sum += weight;
            weights.push(weight as f32);
            src += bind * weight as f32;
        }
        src = src / sum as f32;
        let mut norm = 0.;
        let coeff = l
            .local
            .iter()
            .zip(&weights)
            .map(|(&bind, &w)| {
                let a = bind - src;
                norm += a.sq() * w;
                a * w
            })
            .collect();
        Self {
            weights,
            coeff,
            sum: sum as f32,
            norm,
            offset: pixel - src,
        }
    }
    fn eval(&self, ids: &[usize], p: &[V], stretch: bool) -> V {
        let mut dst = V::default();
        for (&i, &w) in ids.iter().zip(&self.weights) {
            dst += p[i] * w;
        }
        dst = dst / self.sum;
        let mut cs = V::default();
        for (&i, &a) in ids.iter().zip(&self.coeff) {
            let b = p[i] - dst;
            cs += v(a.dot(b), a.cross(b));
        }
        let scale = if stretch && self.norm > 0.000001 {
            cs.length() / self.norm
        } else {
            1.
        };
        // cs is the unnormalized (cos, sin) of the fit. Avoid a round
        // trip through atan2/sin_cos, including at near-degenerate poses.
        let length = cs.length();
        if length == 0. || !length.is_finite() {
            return dst + self.offset.rotate(cs.y.atan2(cs.x)) * scale;
        }
        let axis = cs / length;
        dst + v(
            self.offset.x * axis.x - self.offset.y * axis.y,
            self.offset.x * axis.y + self.offset.y * axis.x,
        ) * scale
    }
}

impl Layer {
    fn pixel(&self, uv: Point) -> V {
        v(uv[0] * self.size.x, uv[1] * self.size.y)
    }
    fn distance(&self, uv: Point, fallback: f32) -> f32 {
        let x = self.pixel(uv);
        self.local
            .iter()
            .map(|&a| (x - a).length())
            .reduce(f32::min)
            .unwrap_or(fallback)
    }
    pub(super) fn prepare(&mut self, pins: &[Pin]) -> Result<(), String> {
        for fx in &self.effects {
            fx.validate()?
        }
        let flexible = self.soft && self.ids.len() > 1;
        match (&self.coords, &self.weights, &self.tris) {
            (Some(uv), Some(w), Some(tris)) => {
                if !(4..=5000).contains(&uv.len())
                    || w.len() != uv.len()
                    || w.iter().any(|x| !(0.0..=1.).contains(x))
                    || tris.is_empty()
                    || tris.len() % 3 != 0
                    || tris.iter().any(|&i| i >= uv.len())
                {
                    return Err("invalid custom mesh".into());
                }
                self.uv = uv.iter().map(|&p| p.into()).collect();
                self.indices = tris.clone();
            }
            (None, None, None) if !flexible && !self.wind && self.effects.is_empty() => {
                self.uv = vec![[0., 0.], [1., 0.], [0., 1.], [1., 1.]];
                self.indices = vec![0, 1, 3, 0, 3, 2];
            }
            (None, None, None) => {
                const N: usize = 22;
                for y in 0..=N {
                    for x in 0..=N {
                        self.uv.push([x as f32 / N as f32, y as f32 / N as f32]);
                        if x < N && y < N {
                            let i = y * (N + 1) + x;
                            self.indices
                                .extend([i, i + 1, i + N + 1, i + 1, i + N + 2, i + N + 1])
                        }
                    }
                }
            }
            _ => return Err("incomplete custom mesh".into()),
        }
        if self.wind || !self.effects.is_empty() {
            self.distances = self
                .uv
                .iter()
                .map(|&uv| self.distance(uv, self.pixel(uv).y))
                .collect();
        }
        if self.ids.len() > 1 && (!flexible || self.weights.is_some()) {
            self.rigid = [V::default(), v(self.size.x, 0.), v(0., self.size.y)]
                .map(|x| Fit::new(self, pins, x, false))
                .into();
        }
        if flexible {
            self.fits = self
                .uv
                .iter()
                .map(|&uv| Fit::new(self, pins, self.pixel(uv), true))
                .collect();
        }
        Ok(())
    }

    pub(super) fn geometry(
        &self,
        r: &Project,
        p: &[V],
        t: f32,
        turn: f32,
        magnify: f32,
    ) -> Vec<Point> {
        let stretch = r.doc.mode == 2;
        let warp = |x: V, soft: bool| match self.ids.as_slice() {
            [] => {
                self.origin
                    + self.size * 0.5
                    + (x - self.size * 0.5).rotate(self.angle + turn.to_radians()) * magnify
            }
            &[id] => p[id] + (x - self.local[0]).rotate(self.angle + turn.to_radians()) * magnify,
            _ => Fit::new(self, &r.doc.points, x, soft).eval(&self.ids, p, stretch),
        };
        let [base, right, bottom] = if self.ids.len() <= 1 {
            [V::default(), v(self.size.x, 0.), v(0., self.size.y)].map(|x| warp(x, false))
        } else if self.rigid.is_empty() {
            // Fully flexible, no painted rigid contribution.
            [V::default(); 3]
        } else {
            std::array::from_fn(|i| self.rigid[i].eval(&self.ids, p, stretch))
        };
        let dx = right - base;
        let dy = bottom - base;
        let rigid = |uv: Point| base + dx * uv[0] + dy * uv[1];
        let mut verts: Vec<_> = self
            .uv
            .iter()
            .enumerate()
            .map(|(i, &uv)| {
                if self.fits.is_empty() {
                    rigid(uv)
                } else {
                    self.fits[i].eval(&self.ids, p, stretch)
                }
            })
            .collect();
        if self.wind {
            for ((vert, &uv), &dist) in verts.iter_mut().zip(&self.uv).zip(&self.distances) {
                let phase = TAU * t as f64 / r.len() as f64 - uv[1] as f64 * 3. + uv[0] as f64 * 2.;
                *vert += v(0.7, 1.) * (dist * 0.18).min(14.) * phase.sin() as f32;
            }
        }
        if !self.effects.is_empty() {
            let center = warp(self.size * 0.5, self.soft);
            for fx in self.effects.iter().filter(|fx| fx.enabled) {
                fx.apply(self, &mut verts, center, r, t)
            }
        }
        if let Some(weights) = &self.weights {
            let reference: Vec<_> = self.uv.iter().copied().map(rigid).collect();
            for (i, x) in verts.iter_mut().enumerate() {
                *x = reference[i].lerp(*x, weights[i]);
            }
            if self.protect {
                self.prevent_flips(&mut verts, &reference)
            }
        }
        verts.into_iter().map(Into::into).collect()
    }
    fn prevent_flips(&self, verts: &mut [V], base: &[V]) {
        for _ in 0..10 {
            if self.indices.as_chunks::<3>().0.iter().all(|tri| {
                let (i, j, k) = (tri[0], tri[1], tri[2]);
                (verts[j] - verts[i]).cross(verts[k] - verts[i])
                    * (base[j] - base[i]).cross(base[k] - base[i])
                    > 0.
            }) {
                return;
            }
            for (p, &b) in verts.iter_mut().zip(base) {
                *p = p.lerp(b, 0.4);
            }
        }
        verts.copy_from_slice(base);
    }
}
