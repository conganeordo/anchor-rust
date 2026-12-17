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
    pub properties: Vec<Properties>,
}

/// A project with one active timeline and an optional frozen outgoing pose.
/// Explicit clock updates keep the player independent of a rendering engine.
pub struct Mixer {
    targets: std::collections::BTreeMap<usize, (V, f32)>,
    textures: std::collections::HashMap<String, image::RgbaImage>,
    project: Project,
    source: Option<Pose>,
    duration: f64,
    elapsed: f64,
    frame: f64,
    playing: bool,
    pub speed: f64,
    pub looping: bool,
}

impl Mixer {
    pub fn new(project: Project) -> Self {
        Self {
            project,
            source: None,
            targets: Default::default(),
            textures: Default::default(),
            duration: 0.,
            elapsed: 0.,
            frame: 0.,
            playing: false,
            speed: 1.,
            looping: true,
        }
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
    fn switch(&mut self, name: &str, seconds: f64, sync: bool) -> Result<Tick<'_>, String> {
        let phase = self.normalized_phase();
        if !seconds.is_finite() {
            return Err("invalid fade duration".into());
        }
        let source = (seconds > 0.).then(|| self.animated());
        self.project.select_clip(name)?;
        self.source = source;
        self.elapsed = 0.;
        self.duration = seconds.max(0.);
        let mut clock = Playback::new(&self.project);
        clock.speed = self.speed;
        clock.looping = self.looping;
        if sync {
            clock.seek(phase * self.project.len() as f64);
        }
        let entry = clock.play(!sync);
        self.frame = clock.position();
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
            let u = (self.elapsed / self.duration) as f32;
            for (v, origin) in result.positions.iter_mut().zip(&from.positions) {
                *v = origin.lerp(*v, u);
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
                self.project.project(&mut result.positions, 48, &[]);
            }
        }
        result
    }
    fn rigid_selection(&self, id: usize) -> Vec<usize> {
        let mut ids = vec![id];
        let pins = &self.project.doc.points;
        loop {
            let size = ids.len();
            for layer in &self.project.doc.layers {
                if layer.soft
                    || !layer
                        .ids
                        .iter()
                        .any(|i| ids.contains(i) && pins[*i].anchored())
                    || layer.ids.iter().filter(|i| pins[**i].anchored()).count() < 2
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
    fn pose(&self) -> Pose {
        let mut pose = self.animated();
        let mut requested = std::collections::BTreeMap::new();
        for (&id, &(v, w)) in &self.targets {
            let delta = (v - pose.positions[id]) * w;
            let group = self.rigid_selection(id);
            if group.iter().any(|i| {
                self.targets.get(i).is_some_and(|&(p, k)| {
                    let diff = (p - pose.positions[*i]) * k - delta;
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
        self.project.apply_targets(&mut pose.positions, &targets);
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
            a.locked || a.fixed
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
        let p = self.pose().positions;
        let a = p[self.pin(name)?];
        let angle = if let Some(other) = toward {
            let d = p[self.pin(other)?] - a;
            d.y.atan2(d.x)
        } else {
            0.
        };
        let (s, c) = angle.sin_cos();
        Ok([
            a.x + c * offset[0] - s * offset[1],
            a.y + s * offset[0] + c * offset[1],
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
        self.pose().positions.into_iter().map(Into::into).collect()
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
