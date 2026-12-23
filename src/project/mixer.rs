use super::{math::V, Project};
use crate::{Draw, Playback, Point, Tick};

#[derive(Clone, Copy)]
pub(super) struct Properties {
    pub variant: usize,
    pub opacity: f32,
    pub turn: f32,
    pub magnify: f32,
}

pub(super) struct Pose {
    pub positions: Vec<V>,
    pub offset: V,
    pub properties: Vec<Properties>,
}

/// One manually sampled or phase-synchronized layer. Events stay on the base clip.
#[derive(Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Overlay {
    pub clip: String,
    #[serde(default)]
    pub pins: Vec<usize>,
    #[serde(default)]
    pub layers: Vec<usize>,
    #[serde(default = "super::one")]
    pub weight: f32,
    pub frame: Option<f32>,
    #[serde(default)]
    pub additive: bool,
    #[serde(default)]
    pub reference: f32,
}

/// A project with one active timeline and an optional frozen outgoing pose.
/// Explicit clock updates keep the player independent of a rendering engine.
pub struct Mixer {
    targets: std::collections::BTreeMap<usize, (V, f32)>,
    textures: std::collections::HashMap<String, image::RgbaImage>,
    project: Project,
    source: Option<Pose>,
    via: Option<Pose>,
    pending: Option<Pose>,
    entry_frame: f32,
    duration: f64,
    elapsed: f64,
    frame: f64,
    playing: bool,
    overlays: Vec<(usize, Overlay)>,
    pub smooth_fade: bool,
    pub speed: f64,
    pub looping: bool,
}

impl Mixer {
    pub fn new(project: Project) -> Self {
        Self {
            project,
            source: None,
            via: None,
            pending: None,
            entry_frame: 0.,
            targets: Default::default(),
            textures: Default::default(),
            duration: 0.,
            elapsed: 0.,
            frame: 0.,
            playing: false,
            overlays: Vec::new(),
            smooth_fade: false,
            speed: 1.,
            looping: true,
        }
    }
    pub(super) fn project_ref(&self) -> &Project {
        &self.project
    }
    pub(super) fn evaluate(
        &mut self,
        clip: &str,
        t: f64,
        fade: f64,
        start: bool,
    ) -> Result<Pose, String> {
        if start {
            self.source = Some(self.animated());
            self.via = self.pending.take();
        }
        if start || fade == 0. {
            self.entry_frame = t as f32;
        }
        if fade >= 1. {
            self.source = None;
        }
        self.duration = 1.;
        self.elapsed = fade;
        self.project.select_clip(clip)?;
        self.frame = t;
        Ok(self.pose())
    }
    /// Stage a corrective pose for the next nonzero fade. No events are emitted.
    pub fn queue_waypoint(&mut self, clip: &str, frame: f32) -> bool {
        self.pending = None;
        if clip.is_empty() {
            return true;
        }
        let Some(c) = self.project.doc.clips.iter().find(|c| c.title == clip) else {
            return false;
        };
        if !frame.is_finite() || frame < 0. || frame >= c.length as f32 {
            return false;
        }
        self.pending = Some(self.project.clip_pose(c, frame));
        true
    }
    pub fn playing(&self) -> bool {
        self.playing
    }
    pub fn position(&self) -> f64 {
        self.frame
    }
    pub fn pause(&mut self) {
        self.playing = false;
    }
    pub fn resume(&mut self) {
        self.playing = true;
    }
    pub fn seek(&mut self, frame: f64) {
        let mut clock = Playback::new(&self.project);
        clock.looping = self.looping;
        if frame.is_finite() {
            clock.seek(frame);
            self.frame = clock.position();
        }
    }
    pub fn seek_phase(&mut self, phase: f64) {
        self.seek(phase * self.project.len() as f64);
    }
    pub fn normalized_phase(&self) -> f64 {
        self.frame / self.project.len() as f64
    }
    /// Switch cycles without replaying frame-zero markers.
    pub fn play_synced(&mut self, name: &str, seconds: f64) -> Result<Tick<'_>, String> {
        self.switch(name, seconds, true)
    }
    pub fn play_clip(&mut self, name: &str, seconds: f64) -> Result<Tick<'_>, String> {
        self.switch(name, seconds, false)
    }
    /// Use the closest common contact when possible, otherwise preserve phase.
    pub fn play_contact_synced(&mut self, name: &str, seconds: f64) -> Result<Tick<'_>, String> {
        let entry = self
            .project
            .support_frame(name, self.frame as f32, &self.pose().positions);
        self.switch_at(name, seconds, true, entry)
    }
    fn switch(&mut self, name: &str, seconds: f64, sync: bool) -> Result<Tick<'_>, String> {
        self.switch_at(name, seconds, sync, None)
    }
    fn switch_at(
        &mut self,
        name: &str,
        seconds: f64,
        sync: bool,
        entry: Option<f32>,
    ) -> Result<Tick<'_>, String> {
        let phase = self.normalized_phase();
        if !seconds.is_finite() {
            return Err("invalid fade duration".into());
        }
        let source = (seconds > 0.).then(|| self.animated());
        self.project.select_clip(name)?;
        self.source = source;
        self.via = self.pending.take();
        self.elapsed = 0.;
        self.duration = seconds.max(0.);
        let mut clock = Playback::new(&self.project);
        clock.speed = self.speed;
        clock.looping = self.looping;
        if sync {
            clock.seek(
                entry
                    .map(f64::from)
                    .unwrap_or(phase * self.project.len() as f64),
            );
        }
        let entry = clock.play(!sync);
        self.frame = clock.position();
        self.entry_frame = self.frame as f32;
        self.playing = true;
        Ok(entry)
    }
    pub fn tick(&mut self, seconds: f64) -> Result<Tick<'_>, String> {
        let mut clock = Playback {
            animation: &self.project,
            frame: self.frame,
            playing: self.playing,
            speed: self.speed,
            looping: self.looping,
        };
        let tick = clock.tick(seconds)?;
        if self.playing && self.speed != 0. {
            self.elapsed += seconds.abs();
            if tick.finished || self.elapsed >= self.duration {
                self.source = None;
            }
        }
        self.frame = clock.position();
        self.playing = clock.playing();
        Ok(tick)
    }
    fn animated(&self) -> Pose {
        let mut result = self.project.pose_at(self.frame as f32);
        if let Some(from) = &self.source {
            let mut u = (self.elapsed / self.duration) as f32;
            if self.smooth_fade {
                u = u * u * (3. - 2. * u)
            }
            result.offset = from.offset.lerp(result.offset, u);
            // Interpolate the root direction and signed articulation separately.
            // Linear world-space blends can pass through a fully folded strip.
            let mut swings = Vec::new();
            if self.via.is_none() && u > 0. && u < 1. {
                let solver = self.solver();
                for s in self
                    .project
                    .doc
                    .layers
                    .iter()
                    .filter_map(|l| l.strip.as_ref())
                    .filter(|s| s.swing)
                {
                    let [a, b, c] = s.pins;
                    if solver.anchored(b)
                        || solver.anchored(c)
                        || swings.iter().any(|(ids, _, _)| *ids == s.pins)
                    {
                        continue;
                    }
                    let segments = |p: &[V]| (p[b] - p[a], p[c] - p[b]);
                    let (x, y) = segments(&from.positions);
                    let (z, w) = segments(&result.positions);
                    if x.length().min(y.length()).min(z.length()).min(w.length()) < 0.001 {
                        continue;
                    }
                    let angle = |v: V, q: V| v.cross(q).atan2(v.dot(q));
                    let t = x.normal().rotate(angle(x, z) * u);
                    let d = t * (x.length() * (1. - u) + z.length() * u);
                    let e = t.rotate(angle(x, y) * (1. - u) + angle(z, w) * u)
                        * (y.length() * (1. - u) + w.length() * u);
                    swings.push((s.pins, d, e));
                }
            }
            for (v, origin) in result.positions.iter_mut().zip(&from.positions) {
                *v = origin.lerp(*v, u);
            }
            for ([a, b, c], d, e) in swings {
                result.positions[b] = result.positions[a] + d;
                result.positions[c] = result.positions[b] + e;
            }
            if let Some(via) = &self.via {
                let blend = 16. * u * u * (1. - u) * (1. - u);
                result.offset = result.offset.lerp(via.offset, blend);
                for (v, m) in result.positions.iter_mut().zip(&via.positions) {
                    *v = v.lerp(*m, blend);
                }
            }
            for (b, a) in result.properties.iter_mut().zip(&from.properties) {
                if u < 0.5 {
                    b.variant = a.variant;
                }
                b.turn = a.turn + ((b.turn - a.turn + 180.).rem_euclid(360.) - 180.) * u;
                b.opacity = a.opacity + (b.opacity - a.opacity) * u;
                b.magnify = a.magnify + (b.magnify - a.magnify) * u;
            }
            if u > 0. {
                let mut held = self.project.preserve_support(
                    &mut result.positions,
                    self.entry_frame,
                    self.frame as f32,
                    u,
                );
                if self.smooth_fade || self.via.is_some() {
                    self.project
                        .handoff(&mut result.positions, self.frame as f32, u);
                    for (i, v) in &mut held {
                        *v = result.positions[*i];
                    }
                }
                self.solver().project(&mut result.positions, 48, &held);
            }
        }
        result
    }
    fn solver(&self) -> super::solver::Solver<'_> {
        self.project.solver(self.project.clip(), self.frame as f32)
    }
    fn rigid_selection(&self, id: usize) -> Vec<usize> {
        let mut ids = vec![id];
        let solver = self.solver();
        loop {
            let size = ids.len();
            for layer in &self.project.doc.layers {
                if layer.soft
                    || !layer
                        .ids
                        .iter()
                        .any(|i| ids.contains(i) && solver.anchored(*i))
                    || layer.ids.iter().filter(|i| solver.anchored(**i)).count() < 2
                {
                    continue;
                }
                for &i in &layer.ids {
                    if !ids.contains(&i) {
                        ids.push(i);
                    }
                }
            }
            if size == ids.len() {
                return ids;
            }
        }
    }
    pub fn set_overlays(&mut self, items: Vec<Overlay>) -> Result<(), String> {
        let mut next = Vec::new();
        for item in items {
            let doc = &self.project.doc;
            let index = doc
                .clips
                .iter()
                .position(|c| c.title == item.clip)
                .ok_or("unknown overlay")?;
            let bounds = 0.0..=doc.clips[index].length as f32;
            let valid = |ids: &[usize], len| {
                ids.iter()
                    .enumerate()
                    .all(|(i, n)| *n < len && !ids[..i].contains(n))
            };
            if !bounds.contains(&item.reference)
                || !bounds.contains(&item.frame.unwrap_or(0.))
                || !(0.0..=1.).contains(&item.weight)
                || !valid(&item.pins, doc.points.len())
                || !valid(&item.layers, doc.layers.len())
            {
                return Err("invalid overlay mask, weight or frame".into());
            }
            next.push((index, item));
        }
        self.overlays = next;
        Ok(())
    }
    pub(super) fn pose(&self) -> Pose {
        let mut pose = self.animated();
        for (index, item) in &self.overlays {
            let w = item.weight;
            if w == 0. {
                continue;
            }
            let clip = &self.project.doc.clips[*index];
            let t = item
                .frame
                .unwrap_or(self.normalized_phase() as f32 * clip.length as f32);
            let b = self.project.clip_pose(clip, t);
            let reference = item
                .additive
                .then(|| self.project.clip_pose(clip, item.reference));
            if !item.pins.is_empty() {
                let mut held = Vec::new();
                for (i, a) in pose.positions.iter_mut().enumerate() {
                    if !item.pins.contains(&i) || self.solver().control(i).locked {
                        held.push((i, *a));
                    } else {
                        *a += (b.positions[i] + b.offset
                            - reference
                                .as_ref()
                                .map_or(*a + pose.offset, |r| r.positions[i] + r.offset))
                            * w;
                    }
                }
                self.solver().project(&mut pose.positions, 48, &held);
                for (i, p) in held {
                    pose.positions[i] = p;
                }
            }
            for &i in &item.layers {
                let a = &mut pose.properties[i];
                let dest = b.properties[i];
                let base = reference.as_ref().map_or(*a, |r| r.properties[i]);
                if !item.additive && w >= 0.5 {
                    a.variant = dest.variant;
                }
                a.turn += ((dest.turn - base.turn + 180.).rem_euclid(360.) - 180.) * w;
                a.opacity = (a.opacity + (dest.opacity - base.opacity) * w).clamp(0., 1.);
                a.magnify = (a.magnify + (dest.magnify - base.magnify) * w).clamp(0.01, 100.);
            }
        }
        let mut requested = std::collections::BTreeMap::new();
        for (&id, &(v, w)) in &self.targets {
            if self.solver().control(id).locked {
                continue;
            }
            let delta = (v - pose.offset - pose.positions[id]) * w;
            let group = self.rigid_selection(id);
            if group.iter().any(|i| {
                self.targets.get(i).is_some_and(|&(p, k)| {
                    let diff = (p - pose.offset - pose.positions[*i]) * k - delta;
                    diff.x.abs() > 0.00001 * delta.x.abs().max(1.)
                        || diff.y.abs() > 0.00001 * delta.y.abs().max(1.)
                })
            }) {
                continue;
            }
            for i in group {
                requested.insert(i, pose.positions[i] + delta);
            }
        }
        let targets: Vec<_> = requested.into_iter().collect();
        self.solver().apply_targets(&mut pose.positions, &targets);
        self.project
            .attach(self.project.clip(), self.frame as f32, &mut pose.positions);
        pose
    }
    fn pin(&self, name: &str) -> Result<usize, String> {
        let mut ids = self
            .project
            .doc
            .points
            .iter()
            .enumerate()
            .filter(|(_, p)| !name.is_empty() && p.title == name);
        match (ids.next(), ids.next()) {
            (Some((i, _)), None) => Ok(i),
            _ => Err(format!("missing or ambiguous pin {name}")),
        }
    }
    pub fn set_target(&mut self, name: &str, pos: Point, weight: f32) -> Result<(), String> {
        let i = self.pin(name)?;
        if self.rigid_selection(i).iter().any(|&j| {
            let a = &self.project.doc.points[j];
            self.solver().control(j).locked || a.fixed
        }) || !pos.iter().all(|x| x.is_finite())
            || !(0.0..=1.).contains(&weight)
        {
            return Err(format!("locked pin or invalid target {name}"));
        }
        if weight == 0. {
            self.targets.remove(&i);
        } else {
            self.targets.insert(
                i,
                (
                    V {
                        x: pos[0],
                        y: pos[1],
                    },
                    weight,
                ),
            );
        }
        Ok(())
    }
    pub fn release_target(&mut self, name: &str) -> Result<(), String> {
        let i = self.pin(name)?;
        self.targets.remove(&i);
        Ok(())
    }
    pub fn marker(
        &self,
        name: &str,
        toward: Option<&str>,
        offset: Point,
    ) -> Result<[f32; 3], String> {
        let pose = self.pose();
        let p = pose.positions;
        let a = p[self.pin(name)?];
        let angle = if let Some(other) = toward {
            let d = p[self.pin(other)?] - a;
            d.y.atan2(d.x)
        } else {
            0.
        };
        let (s, c) = angle.sin_cos();
        Ok([
            a.x + pose.offset.x + c * offset[0] - s * offset[1],
            a.y + pose.offset.y + s * offset[0] + c * offset[1],
            angle,
        ])
    }
    pub fn set_texture(
        &mut self,
        name: &str,
        image: Option<image::RgbaImage>,
    ) -> Result<(), String> {
        if self
            .project
            .doc
            .layers
            .iter()
            .filter(|l| l.title == name)
            .count()
            != 1
        {
            return Err(format!("missing or ambiguous layer {name}"));
        }
        if let Some(img) = image {
            if img.width() == 0 || img.height() == 0 {
                return Err(format!("empty texture {name}"));
            }
            self.textures.insert(name.to_owned(), img);
        } else {
            self.textures.remove(name);
        }
        Ok(())
    }
    pub fn anchors(&self) -> Vec<Point> {
        {
            let pose = self.pose();
            pose.positions
                .into_iter()
                .map(|p| (p + pose.offset).into())
                .collect()
        }
    }
    pub fn sample(&self, skin: Option<&str>) -> Vec<Draw<'_>> {
        let mut draws = self
            .project
            .draw_pose(self.frame as f32, skin, &self.pose());
        for d in &mut draws {
            if let Some(tex) = self.textures.get(d.name) {
                d.texture = tex;
            }
        }
        draws
    }
}
