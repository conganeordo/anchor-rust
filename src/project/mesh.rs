use super::{
    math::{v, V},
    Layer, Pin, Point, Project,
};
use serde::Deserialize;
use std::f64::consts::TAU;

#[derive(Deserialize)]
pub(super) struct Effect {
    #[serde(default)]
    tracks: std::collections::HashMap<
        String,
        std::collections::HashMap<String, Vec<super::tracks::Key<f32>>>,
    >,
    id: String,
    amount: f64,
    cycles: f64,
    damping: f64,
    enabled: bool,
    x: f32,
    y: f32,
}
impl Effect {
    pub(super) fn valid_animation(&self, clips: &[super::Clip]) -> bool {
        super::tracks::valid_tracks(&self.tracks, clips, |lanes, n| {
            lanes.iter().all(|(name, keys)| {
                matches!(name.as_str(), "amount" | "cycles" | "damping" | "x" | "y")
                    && super::tracks::valid(keys, n)
                    && keys.iter().all(|k| match name.as_str() {
                        "cycles" => (1.0..=100.).contains(&k.value),
                        "damping" => (0.01..=5.).contains(&k.value),
                        _ => k.value.is_finite(),
                    })
            })
        })
    }
    fn builtin(&self) -> bool {
        if super::secondary::PRESETS.contains(&self.id.as_str()) {
            return true;
        }
        matches!(
            self.id.as_str(),
            "弹簧" | "头发" | "裙摆" | "重力" | "呼吸" | "眨眼" | "圆形碰撞" | "波浪"
        )
    }
    fn validate(&self, hosted: bool) -> Result<(), String> {
        if !(1.0..=100.).contains(&self.cycles) || !(0.01..=5.).contains(&self.damping) {
            return Err("invalid effect parameters".into());
        }
        if self.enabled && !hosted && !self.builtin() {
            return Err(format!(
                "unsupported effect '{}': bake a motion file in Godot",
                self.id
            ));
        }
        Ok(())
    }
    fn apply(&self, l: &Layer, verts: &mut [V], center: V, r: &Project, t: f32) {
        let get = |key: &str, default: f64| {
            self.tracks
                .get(r.name())
                .and_then(|lanes| lanes.get(key))
                .map_or(default, |keys| {
                    super::tracks::scalar(keys, t, default as f32) as f64
                })
        };
        let fx_amount = get("amount", self.amount);
        let fx_cycles = get("cycles", self.cycles);
        let fx_damping = get("damping", self.damping);
        let fx_x = get("x", self.x as f64) as f32;
        let fx_y = get("y", self.y as f64) as f32;
        if super::secondary::PRESETS.contains(&self.id.as_str()) {
            let response = super::secondary::Response::sample(
                r,
                l,
                t,
                [
                    fx_amount as f32,
                    fx_cycles as f32,
                    fx_damping as f32,
                    fx_x,
                    fx_y,
                ],
            );
            for (vert, &distance) in verts.iter_mut().zip(&l.distances) {
                *vert += response.offset(&self.id, distance);
            }
            return;
        }
        let phase = TAU * t as f64 * fx_cycles / r.len() as f64;
        let ratio = fx_cycles * r.fps() as f64 / (r.len() as f64 * 1.6);
        let (a, b) = (1. - ratio * ratio, 2. * fx_damping * ratio);
        let amp = fx_amount / 0.2f64.max(a.hypot(b));
        let lag = b.atan2(a);
        for ((vert, &uv), &distance) in verts.iter_mut().zip(&l.uv).zip(&l.distances) {
            let (x, y) = (uv[0] as f64, uv[1] as f64);
            let offset = match self.id.as_str() {
                "弹簧" => v((amp * (phase - lag).sin() * y) as f32, 0.),
                "头发" => v((amp * (phase - lag - 2. * y).sin() * y * y) as f32, 0.),
                "裙摆" => v(1., 0.35) * (amp * (phase - lag - TAU * x).sin() * y * y) as f32,
                "重力" => v(0., (fx_amount * y * y) as f32),
                "呼吸" => (*vert - center) * 0.01 * fx_amount as f32 * phase.sin() as f32,
                "眨眼" => v(
                    0.,
                    (center.y - vert.y)
                        * (phase.cos().max(0.).powi(40) * (fx_amount / 12.).clamp(0., 1.)) as f32,
                ),
                "圆形碰撞" => {
                    let d = *vert - v(fx_x, fx_y);
                    let unit = if d.length() > 0. {
                        d.normal()
                    } else {
                        v(0., -1.)
                    };
                    unit * (fx_amount as f32 - d.length()).max(0.)
                }
                "波浪" => v(0., (fx_amount * (phase + TAU * x).sin()) as f32),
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
    pub(super) fn prepare(&mut self, pins: &[Pin], hosted: bool) -> Result<(), String> {
        for fx in &self.effects {
            fx.validate(hosted)?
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
        self.check_deform(pins.len())?;
        self.prepare_material()?;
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
        self.geometry_with(r, p, t, [turn, magnify], |_, _| {})
    }
    pub(super) fn warp(&self, r: &Project, p: &[V], x: V, soft: bool, [turn, magnify]: Point) -> V {
        let stretch = r.doc.mode == 2;
        match self.ids.as_slice() {
            [] => {
                self.origin
                    + self.size * 0.5
                    + (x - self.size * 0.5).rotate(self.angle + turn.to_radians()) * magnify
            }
            &[id] => p[id] + (x - self.local[0]).rotate(self.angle + turn.to_radians()) * magnify,
            _ => Fit::new(self, &r.doc.points, x, soft).eval(&self.ids, p, stretch),
        }
    }
    pub(super) fn geometry_with(
        &self,
        r: &Project,
        p: &[V],
        t: f32,
        transform: Point,
        mut host: impl FnMut(usize, &mut [V]),
    ) -> Vec<Point> {
        let stretch = r.doc.mode == 2;
        let warp = |x, soft| self.warp(r, p, x, soft, transform);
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
        self.deform(p, &mut verts, |q| {
            warp(v(q.x * self.size.x, q.y * self.size.y), false)
        });
        let surface = (self.strip.is_some() || !self.fields.is_empty()).then(|| verts.clone());
        if self.wind {
            for ((vert, &uv), &dist) in verts.iter_mut().zip(&self.uv).zip(&self.distances) {
                let phase = TAU * t as f64 / r.len() as f64 - uv[1] as f64 * 3. + uv[0] as f64 * 2.;
                *vert += v(0.7, 1.) * (dist * 0.18).min(14.) * phase.sin() as f32;
            }
        }
        if !self.effects.is_empty() {
            let center = warp(self.size * 0.5, self.soft);
            for (index, fx) in self.effects.iter().enumerate() {
                if !fx.enabled {
                    continue;
                }
                if fx.builtin() {
                    fx.apply(self, &mut verts, center, r, t)
                } else {
                    host(index, &mut verts)
                }
            }
        }
        if let Some(weights) = &self.weights {
            let reference: Vec<_> =
                surface.unwrap_or_else(|| self.uv.iter().copied().map(rigid).collect());
            for (i, x) in verts.iter_mut().enumerate() {
                *x = reference[i].lerp(*x, weights[i]);
            }
            self.relax(&mut verts);
            if self.protect {
                self.prevent_flips(&mut verts, &reference)
            }
        }
        let mut result: Vec<Point> = verts.into_iter().map(Into::into).collect();
        self.protect_tip(&mut result);
        result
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
