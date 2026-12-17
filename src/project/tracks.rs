use super::{math::V, Clip};
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Deserialize, Default)]
#[serde(untagged)]
pub(super) enum Curve {
    #[default]
    Missing,
    Named(String),
    Control(Vec<f64>),
}
impl Curve {
    pub fn valid(&self) -> bool {
        match self {
            Self::Named(c) => matches!(c.as_str(), "step" | "linear"),
            Self::Control(c) => {
                matches!(c.len(), 2 | 4) && c.iter().all(|x| (0.0..=1.).contains(x))
            }
            Self::Missing => true,
        }
    }
    pub fn factor(&self, u: f32) -> f32 {
        fn cubic(t: f64, a: f64, b: f64) -> f64 {
            let v = 1. - t;
            3. * v * v * t * a + 3. * v * t * t * b + t * t * t
        }
        let u = u as f64;
        if u <= 0. || u >= 1. {
            return u as f32;
        }
        match self {
            Self::Named(c) if c == "step" => 0.,
            Self::Control(c) if c.len() == 2 => cubic(u, c[0], c[1]) as f32,
            Self::Control(c) => {
                let (mut lo, mut hi) = (0., 1.);
                for _ in 0..21 {
                    let mid = (lo + hi) * 0.5;
                    if cubic(mid, c[0], c[2]) < u {
                        lo = mid
                    } else {
                        hi = mid
                    }
                }
                cubic((lo + hi) * 0.5, c[1], c[3]) as f32
            }
            _ => u as f32,
        }
    }
}
#[derive(Deserialize)]
pub(super) struct Key<T> {
    t: usize,
    pub value: T,
    curve: Curve,
}
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub(super) struct PinTracks {
    pub p: Vec<Key<V>>,
    pub relative: Vec<Key<V>>,
    pub control: Vec<Key<Control>>,
}
#[derive(Deserialize, Clone, Copy)]
pub(super) struct Control {
    pub follow: bool,
    pub block: bool,
    pub locked: bool,
    pub world: V,
}
impl PinTracks {
    pub fn at(&self, t: f32) -> Option<Control> {
        let i = self.control.partition_point(|k| k.t as f32 <= t);
        i.checked_sub(1).map(|j| self.control[j].value)
    }
}
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub(super) struct LayerTracks {
    pub variant: Vec<Key<usize>>,
    pub opacity: Vec<Key<f32>>,
    pub turn: Vec<Key<f32>>,
    pub magnify: Vec<Key<f32>>,
}
pub(super) fn valid<T>(keys: &[Key<T>], n: usize) -> bool {
    keys.windows(2).all(|pair| pair[0].t < pair[1].t)
        && keys
            .iter()
            .all(|k| k.t <= n && k.curve.valid() && !matches!(k.curve, Curve::Missing))
}
pub(super) fn valid_tracks<T>(
    tracks: &HashMap<String, T>,
    clips: &[Clip],
    check: impl Fn(&T, usize) -> bool,
) -> bool {
    tracks.iter().all(|(title, t)| {
        clips
            .iter()
            .any(|c| &c.title == title && check(t, c.length))
    })
}
impl PinTracks {
    pub fn valid(&self, n: usize) -> bool {
        valid(&self.p, n)
            && valid(&self.relative, n)
            && valid(&self.control, n)
            && self
                .control
                .iter()
                .all(|k| matches!(&k.curve,Curve::Named(c) if c=="step"))
    }
}
impl LayerTracks {
    pub fn valid(&self, n: usize, assets: usize) -> bool {
        valid(&self.variant, n)
            && self
                .variant
                .iter()
                .all(|k| k.value < assets && matches!(&k.curve,Curve::Named(c) if c=="step"))
            && valid(&self.opacity, n)
            && self.opacity.iter().all(|k| (0.0..=1.).contains(&k.value))
            && valid(&self.turn, n)
            && valid(&self.magnify, n)
            && self
                .magnify
                .iter()
                .all(|k| (0.01..=100.).contains(&k.value))
    }
}

pub(super) fn sample<T: Copy>(
    keys: &[Key<T>],
    t: f32,
    blend: impl Fn(T, T, f32) -> T,
) -> Option<T> {
    let i = keys.partition_point(|k| k.t as f32 <= t);
    if i == 0 {
        return keys.first().map(|k| k.value);
    }
    let a = &keys[i - 1];
    let Some(b) = keys.get(i) else {
        return Some(a.value);
    };
    Some(blend(
        a.value,
        b.value,
        a.curve.factor((t - a.t as f32) / (b.t - a.t) as f32),
    ))
}
pub(super) fn scalar(keys: &[Key<f32>], t: f32, base: f32) -> f32 {
    sample(keys, t, |a, b, u| a + (b - a) * u).unwrap_or(base)
}
