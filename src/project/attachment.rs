use super::{sample, Clip, Pin, Project, V};
use serde::Deserialize;

#[derive(Deserialize)]
pub(super) struct Attachment {
    direction: usize,
    origin: V,
    axis: V,
    offset: V,
    translation: f32,
    rotation: f32,
    scale: f32,
    angle: f32,
    min_angle: f32,
    max_angle: f32,
}

// Both parent and direction are dependencies. Compile once, without recursion.
pub(super) fn order(points: &[Pin]) -> Result<Vec<usize>, String> {
    if !points.iter().any(|pin| pin.attachment.is_some()) {
        return Ok(vec![]);
    }
    let mut pending = vec![0; points.len()];
    let mut children = vec![vec![]; points.len()];
    for (i, pin) in points.iter().enumerate() {
        if let Some(id) = pin.parent {
            children[id].push(i);
            pending[i] += 1;
        }
        if let Some(a) = &pin.attachment {
            if pin.parent.is_none()
                || pin.parent == Some(a.direction)
                || a.direction >= points.len()
                || a.axis.length() < 0.0001
                || !a.axis.length().is_finite()
                || ![a.translation, a.rotation, a.scale]
                    .iter()
                    .all(|x| (0.0..=1.0).contains(x))
                || a.min_angle < -360.
                || a.max_angle > 360.
                || a.min_angle > a.max_angle
                || a.angle.abs() > 360.
            {
                return Err(format!("invalid attachment at {i}"));
            }
            children[a.direction].push(i);
            pending[i] += 1;
        }
    }
    let mut ready: Vec<_> = (0..points.len()).filter(|i| pending[*i] == 0).collect();
    let mut ordered = vec![];
    while let Some(i) = ready.pop() {
        if points[i].attachment.is_some() {
            ordered.push(i);
        }
        for &child in &children[i] {
            pending[child] -= 1;
            if pending[child] == 0 {
                ready.push(child);
            }
        }
    }
    if pending.iter().any(|v| *v != 0) {
        return Err("circular attachment".into());
    }
    Ok(ordered)
}

impl Project {
    pub(super) fn attach(&self, clip: &Clip, t: f32, p: &mut [V]) {
        let solver = self.solver(clip, t);
        for &i in &self.attachments {
            let pin = &self.doc.points[i];
            let ctrl = solver.control(i);
            if ctrl.locked || pin.fixed || !ctrl.follow {
                continue;
            }
            let a = pin.attachment.as_ref().unwrap();
            let parent = pin.parent.unwrap();
            let origin = p[parent];
            let axis = p[a.direction] - origin;
            // Unwrap against authored keys, not the last sampled time (random seek).
            let mut prev = a.axis;
            let mut angle = 0.;
            for key in &clip.frames {
                if key.frame as f32 > t {
                    break;
                }
                let delta = key.pose.p[a.direction] - key.pose.p[parent];
                if delta.length() > 0.0001 {
                    angle += prev.angle(delta);
                    prev = delta;
                }
            }
            let axis = if axis.length() < 0.0001 { prev } else { axis };
            angle += prev.angle(axis);
            let turn = (angle.to_degrees() * a.rotation + a.angle).clamp(a.min_angle, a.max_angle);
            let scale = 1. + (axis.length() / a.axis.length() - 1.) * a.scale;
            let offset = pin
                .tracks
                .get(&clip.title)
                .and_then(|k| sample(&k.relative, t, V::lerp))
                .unwrap_or(a.offset);
            p[i] = a.origin.lerp(origin, a.translation) + offset.rotate(turn.to_radians()) * scale;
        }
    }
}
