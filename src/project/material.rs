//! Optional bind-space shape constraints on custom meshes.
//! Solve in a fixed traversal order, with no state carried across frames.
use super::{math::v, Layer, V};
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Material {
    stiffness: Vec<f32>,
    stretch: Vec<f32>,
    bend: Vec<f32>,
    area: Vec<f32>,
}
#[derive(Default)]
pub(super) struct Constraints {
    links: Vec<(usize, usize, f32, f32, f32)>,
    areas: Vec<([usize; 3], f32, f32)>,
}

impl Layer {
    pub(super) fn rest_vertex(&self, i: usize) -> V {
        let uv = self.uv[i];
        v(uv[0] * self.size.x, uv[1] * self.size.y)
    }
    pub(super) fn prepare_material(&mut self) -> Result<(), String> {
        let Some(m) = &self.material else {
            return Ok(());
        };
        for field in [&m.stiffness, &m.stretch, &m.bend, &m.area] {
            if self.coords.is_none()
                || (!field.is_empty() && field.len() != self.uv.len())
                || field.iter().any(|v| !(0.0..=1.0).contains(v))
            {
                return Err("invalid material channel".into());
            }
        }
        let value = |field: &[f32], i: usize| field.get(i).copied().unwrap_or_default();
        let pair = |field: &[f32], i, j| (value(field, i) + value(field, j)) * 0.5;
        let mut opposite = HashMap::new();
        for &tri in self.indices.as_chunks::<3>().0 {
            let [a, b, c] = tri.map(|i| self.rest_vertex(i));
            let area = (b - a).cross(c - a);
            let strength = tri.iter().map(|&id| value(&m.area, id)).sum::<f32>() / 3.;
            if strength > 0. && area.abs() > 1e-6 {
                self.constraints.areas.push((tri, area, strength));
            }
            for k in 0..3 {
                let (i, j, third) = (tri[k], tri[(k + 1) % 3], tri[(k + 2) % 3]);
                let edge = (i.min(j), i.max(j));
                let rigid = pair(&m.stiffness, i, j);
                if let Some(&other) = opposite.get(&edge) {
                    // Preserve the span across a shared edge to resist folding.
                    let bend = pair(&m.bend, i, j).max(rigid * 0.7);
                    if bend > 0. {
                        let len = (self.rest_vertex(third) - self.rest_vertex(other)).length();
                        self.constraints.links.push((third, other, len, bend, 0.));
                    }
                } else {
                    opposite.insert(edge, third);
                    let stretch = pair(&m.stretch, i, j);
                    if rigid > 0. || stretch > 0. {
                        let len = (self.rest_vertex(i) - self.rest_vertex(j)).length();
                        self.constraints.links.push((i, j, len, rigid, stretch));
                    }
                }
            }
        }
        Ok(())
    }
    pub(super) fn relax(&self, p: &mut [V]) {
        let c = &self.constraints;
        if c.links.is_empty() && c.areas.is_empty() {
            return;
        }
        for pass in 0..8 {
            for n in 0..c.links.len() {
                let (a, b, rest, k, s) = c.links[if pass % 2 == 0 {
                    n
                } else {
                    c.links.len() - 1 - n
                }];
                let diff = p[b] - p[a];
                let length = diff.length();
                if length < 1e-6 {
                    continue;
                }
                let factor = if length > rest { k.max(s) } else { k };
                let correction = diff * ((length - rest) * factor * 0.5 / length);
                p[a] += correction;
                p[b] -= correction;
            }
            for &([a, b, d], rest, k) in &c.areas {
                let diff = (p[b] - p[a]).cross(p[d] - p[a]) - rest;
                let ga = (p[b] - p[d]).perp();
                let gb = (p[d] - p[a]).perp();
                let gd = (p[a] - p[b]).perp();
                let scale = diff * k / (ga.sq() + gb.sq() + gd.sq()).max(0.000001);
                p[a] -= ga * scale;
                p[b] -= gb * scale;
                p[d] -= gd * scale;
            }
        }
    }
}
