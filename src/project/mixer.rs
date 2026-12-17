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
    pub fn play_clip(&mut self, name: &str, seconds: f64) -> Result<Tick<'_>, String> {
        if !seconds.is_finite() {
            return Err("invalid fade duration".into());
        }
        let source = (seconds > 0.).then(|| self.pose());
        self.project.select_clip(name)?;
        self.source = source;
        self.elapsed = 0.;
        self.duration = seconds.max(0.);
        let mut clock = Playback::new(&self.project);
        clock.speed = self.speed;
        let entry = clock.play(true);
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
    fn pose(&self) -> Pose {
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
    pub fn anchors(&self) -> Vec<Point> {
        self.pose().positions.into_iter().map(Into::into).collect()
    }
    pub fn sample(&self, skin: Option<&str>) -> Vec<Draw<'_>> {
        self.project
            .draw_pose(self.frame as f32, skin, &self.pose())
    }
}
