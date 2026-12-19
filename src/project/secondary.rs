//! Finite history evaluated in clip time. A seek never depends on prior renders.
use super::{
    math::{v, V},
    Layer, Project,
};
pub(super) const PRESETS: [&str; 6] = ["惯性拖尾", "摆动", "弹性", "下垂", "悬挂", "风力"];

// Only intrinsic clip state is cached. External poses, draw order, mixer
// targets and overlay weights are intentionally outside this history.
#[derive(Default)]
pub(super) struct History(std::sync::Mutex<std::collections::VecDeque<Sample>>);
struct Sample {
    clip: usize,
    bits: u32,
    p: Vec<V>,
}
impl History {
    fn center(&self, r: &Project, l: &Layer, t: f32) -> V {
        if l.ids.is_empty() {
            return V::default();
        }
        let average =
            |p: &[V]| l.ids.iter().fold(V::default(), |s, &i| s + p[i]) / l.ids.len() as f32;
        let bits = t.to_bits();
        if let Ok(cache) = self.0.lock() {
            if let Some(old) = cache
                .iter()
                .rev()
                .find(|a| a.clip == r.active && a.bits == bits)
            {
                return average(&old.p);
            }
        }
        let p = r.clip_state(r.clip(), t).positions;
        let center = average(&p);
        let count = (65536 / p.len()).min(48);
        if count > 0 {
            if let Ok(mut cache) = self.0.lock() {
                while cache.len() >= count {
                    cache.pop_front();
                }
                cache.push_back(Sample {
                    clip: r.active,
                    bits,
                    p,
                });
            }
        }
        center
    }
}

pub(super) struct Response {
    lag: V,
    rebound: V,
    delay: f32,
    travel: f32,
    phase: f32,
    gain: f32,
    range: f32,
    amplitude: f32,
}

impl Response {
    pub(super) fn sample(r: &Project, l: &Layer, t: f32, values: [f32; 5]) -> Self {
        let [amount, cycles, damping, frames, radius] = values;
        let delay = frames.clamp(0., 120.);
        let duration = r.len() as f32;
        let center = |time: f32| r.history.center(r, l, time);
        let now = center(t);
        let wrap =
            (t < 2. * delay || t >= duration) && (center(0.) - center(duration)).length() < 0.01;
        let past = |f: f32| {
            center(if wrap {
                f.rem_euclid(duration)
            } else {
                f.max(0.)
            })
        };
        let prior = past(t - delay);
        let before = past(t - delay * 2.);
        let lag = prior - now;
        let rebound = lag - (before - prior);
        let w = std::f32::consts::TAU * cycles / duration;
        let ratio = cycles * r.fps() as f32 / (duration * 1.6);
        let damp = 2. * damping * ratio;
        let stiffness = 1. - ratio * ratio;
        Self {
            lag,
            rebound,
            delay: w * delay,
            travel: 1. / (1. + damping),
            phase: w * t - damp.atan2(stiffness),
            gain: amount / stiffness.hypot(damp).max(0.6),
            range: radius.clamp(0.01, 100000.),
            amplitude: amount,
        }
    }
    pub(super) fn offset(&self, id: &str, distance: f32) -> V {
        let z = (distance / self.range).clamp(0., 1.);
        let weight = z * z * (3. - 2. * z);
        let phase = self.phase - self.delay * (0.3 + 0.7 * z);
        let inertial = (self.lag + self.rebound * (0.7 * self.travel)) * self.travel;
        let drift = inertial * (self.amplitude / (18. + inertial.length()));
        let wave = self.gain * phase.sin();
        let motion = match id {
            "惯性拖尾" => drift,
            "摆动" => v(wave, 0.12 * wave.abs()) + drift * 0.45,
            "弹性" => {
                drift
                    + self.rebound * (self.amplitude * self.travel / (12. + self.rebound.length()))
            }
            "下垂" => v(0., self.amplitude * self.travel) + drift * 0.3,
            "悬挂" => v(wave * 0.5 + drift.x, -wave.abs() * 0.14 + drift.y * 0.2),
            "风力" => {
                v(
                    self.gain * (phase - z * 3.).sin(),
                    (phase * 2. - z * 4.).sin() * self.gain * 0.25,
                ) + drift * 0.2
            }
            _ => V::default(),
        };
        motion * weight
    }
}
