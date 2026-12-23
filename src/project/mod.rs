//! Evaluation of editable version 2 Anchor documents. No Godot process or
//! pre-baked animation is needed. All sample state is local to the call.
mod attachment;
mod contact;
mod engine;
mod mixer;
pub use engine::EngineRig;
pub use mixer::{Mixer, Overlay};
mod deform;
mod material;
mod math;
mod mesh;
mod seam;
mod secondary;
mod solver;
mod tracks;
use super::{decode_png, render_draws, Draw, Event, Point};
use image::RgbaImage;
use math::V;
use serde::Deserialize;
use std::collections::HashMap;
use tracks::{sample, scalar, valid_tracks, Curve, LayerTracks, PinTracks};

fn one() -> f32 {
    1.0
}

#[derive(Deserialize)]
struct Document {
    anchor: u32,
    mode: u8,
    current: String,
    points: Vec<Pin>,
    layers: Vec<Layer>,
    clips: Vec<Clip>,
}
#[derive(Deserialize)]
struct Pin {
    #[serde(default)]
    title: String,
    p: V,
    fixed: bool,
    #[serde(default)]
    locked: bool,
    #[serde(default)]
    block: bool,
    parent: Option<usize>,
    attachment: Option<attachment::Attachment>,
    follow: Option<bool>,
    rail: Option<V>,
    axis: Option<f32>,
    hinge: Option<(usize, usize, f32, f32)>,
    #[serde(default = "one")]
    mass: f32,
    #[serde(default = "one")]
    influence: f32,
    #[serde(default)]
    tracks: HashMap<String, PinTracks>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InPlace {
    pin: usize,
    x: bool,
    y: bool,
}
#[derive(Deserialize)]
struct Clip {
    in_place: Option<InPlace>,
    #[serde(skip)]
    motion_origin: std::sync::OnceLock<V>,
    #[serde(default)]
    contacts: Vec<contact::Contact>,
    #[serde(default)]
    order: Vec<crate::OrderKey>,
    title: String,
    length: usize,
    fps: u32,
    events: Vec<Event>,
    rest: Option<Pose>,
    frames: Vec<Frame>,
}
#[derive(Deserialize)]
struct Frame {
    frame: usize,
    pose: Pose,
}
#[derive(Deserialize)]
struct Pose {
    p: Vec<V>,
    v: Vec<usize>,
    #[serde(default)]
    curve: Curve,
}
#[derive(Deserialize)]
struct Layer {
    title: String,
    origin: V,
    size: V,
    ids: Vec<usize>,
    local: Vec<V>,
    soft: bool,
    visible: bool,
    variant: usize,
    assets: Vec<String>,
    #[serde(default)]
    skins: HashMap<String, usize>,
    #[serde(default)]
    angle: f32,
    #[serde(default)]
    turn: f32,
    #[serde(default = "one")]
    magnify: f32,
    #[serde(default = "one")]
    opacity: f32,
    base_turn: Option<f32>,
    base_magnify: Option<f32>,
    base_opacity: Option<f32>,
    #[serde(default)]
    tracks: HashMap<String, LayerTracks>,
    #[serde(default)]
    wind: bool,
    #[serde(default)]
    effects: Vec<mesh::Effect>,
    #[serde(default)]
    protect: bool,
    coords: Option<Vec<V>>,
    weights: Option<Vec<f32>>,
    material: Option<material::Material>,
    #[serde(default)]
    seams: Vec<seam::Seam>,
    #[serde(default)]
    fields: Vec<deform::Field>,
    strip: Option<deform::Strip>,
    cut: Option<[usize; 2]>,
    #[serde(skip)]
    constraints: material::Constraints,
    tris: Option<Vec<usize>>,
    #[serde(skip)]
    uv: Vec<Point>,
    #[serde(skip)]
    indices: Vec<usize>,
    #[serde(skip)]
    pixels: Vec<RgbaImage>,
    #[serde(skip)]
    fits: Vec<mesh::Fit>,
    #[serde(skip)]
    rigid: Vec<mesh::Fit>,
    #[serde(skip)]
    distances: Vec<f32>,
}
struct State {
    positions: Vec<V>,
    variants: Vec<usize>,
}

pub struct Project {
    doc: Document,
    active: usize,
    edges: Vec<solver::Edge>,
    attachments: Vec<usize>,
    joins: Vec<seam::Join>,
    guards: Vec<seam::Guard>,
    history: secondary::History,
}
impl Project {
    /// Load and validate all clips and texture references before sampling.
    pub fn load(bytes: &[u8]) -> Result<Self, String> {
        Self::load_with_images(bytes, true)
    }
    fn load_with_images(bytes: &[u8], images: bool) -> Result<Self, String> {
        let mut doc: Document = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if doc.anchor != 2 || doc.mode > 2 {
            return Err("expected an Anchor 2 project".into());
        }
        let active = doc
            .clips
            .iter()
            .position(|c| c.title == doc.current)
            .ok_or("no active clip")?;
        let n = doc.points.len();
        let mut names = std::collections::HashSet::new();
        let valid_pose = |p: &Pose| {
            p.p.len() == n
                && p.v.len() == doc.layers.len()
                && p.v
                    .iter()
                    .zip(&doc.layers)
                    .all(|(v, l)| *v < l.assets.len())
                && p.curve.valid()
        };
        for clip in &mut doc.clips {
            clip.validate_contacts(n)?;
            crate::check_order(&clip.order, doc.layers.len(), clip.length)?;
            if clip
                .in_place
                .as_ref()
                .is_some_and(|motion| motion.pin >= doc.points.len() || !(motion.x || motion.y))
            {
                return Err("invalid in-place reference".into());
            }
            clip.frames.sort_by_key(|k| k.frame);
            if clip.title.is_empty()
                || !names.insert(clip.title.clone())
                || !(1..=240).contains(&clip.fps)
                || !(1..=1_000_000).contains(&clip.length)
                || clip.events.iter().any(|e| e.t > clip.length)
                || clip.frames.windows(2).any(|p| p[0].frame == p[1].frame)
                || clip
                    .frames
                    .iter()
                    .any(|k| k.frame > clip.length || !valid_pose(&k.pose))
                || clip.rest.as_ref().is_some_and(|p| !valid_pose(p))
            {
                return Err(format!("invalid clip: {}", clip.title));
            }
        }
        for (i, p) in doc.points.iter().enumerate() {
            if p.rail.is_some() && p.axis.is_none()
                || p.hinge.is_some_and(|(a, b, lo, hi)| {
                    a >= n || b >= n || lo > hi || lo < -180. || hi > 180.
                })
                || !(0.01..=100.).contains(&p.mass)
                || !(0.01..=100.).contains(&p.influence)
                || (p.parent.is_none() && p.tracks.values().any(|v| !v.relative.is_empty()))
                || !valid_tracks(&p.tracks, &doc.clips, PinTracks::valid)
            {
                return Err(format!("invalid anchor {i}"));
            }
        }
        let mut marks = vec![None; n];
        for i in 0..n {
            let mut current = Some(i);
            while let Some(k) = current {
                if k >= n || marks[k] == Some(i) {
                    return Err(format!("invalid anchor parent at {i}"));
                }
                if marks[k].is_some() {
                    break;
                }
                marks[k] = Some(i);
                current = doc.points[k].parent;
            }
        }
        let mut edges = Vec::new();
        for l in &mut doc.layers {
            if l.effects.iter().any(|fx| !fx.valid_animation(&doc.clips))
                || l.ids.len() != l.local.len()
                || l.ids.iter().any(|i| *i >= n)
                || l.size.x <= 0.
                || l.size.y <= 0.
                || l.variant >= l.assets.len()
                || l.skins.values().any(|i| *i >= l.assets.len())
                || ![l.opacity, l.base_opacity.unwrap_or(1.)]
                    .iter()
                    .all(|x| (0.0..=1.).contains(x))
                || ![l.magnify, l.base_magnify.unwrap_or(1.)]
                    .iter()
                    .all(|x| (0.01..=100.).contains(x))
                || !valid_tracks(&l.tracks, &doc.clips, |t, n| t.valid(n, l.assets.len()))
            {
                return Err(format!("invalid layer: {}", l.title));
            }
            for src in l.assets.drain(..) {
                if images {
                    l.pixels.push(decode_png(src)?);
                }
            }
            l.prepare(&doc.points, !images)?;
            for (a, &i) in l.ids.iter().enumerate() {
                for (b, &j) in l.ids.iter().enumerate().skip(a + 1) {
                    if l.soft && b != a + 1 {
                        break;
                    }
                    edges.push(solver::Edge(i, j, (l.local[a] - l.local[b]).length()))
                }
            }
        }
        let attachments = attachment::order(&doc.points)?;
        let joins = seam::compile(&doc.layers)?;
        Ok(Self {
            history: secondary::History::default(),
            guards: seam::guards(&doc.layers, &joins),
            joins,
            doc,
            active,
            edges,
            attachments,
        })
    }
    fn clip(&self) -> &Clip {
        &self.doc.clips[self.active]
    }
    pub fn clips(&self) -> impl Iterator<Item = &str> {
        self.doc.clips.iter().map(|c| c.title.as_str())
    }
    pub fn select_clip(&mut self, name: &str) -> Result<(), String> {
        self.active = self
            .doc
            .clips
            .iter()
            .position(|c| c.title == name)
            .ok_or_else(|| format!("unknown clip: {name}"))?;
        Ok(())
    }
    pub fn name(&self) -> &str {
        &self.clip().title
    }
    pub fn len(&self) -> usize {
        self.clip().length
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn fps(&self) -> u32 {
        self.clip().fps
    }
    pub fn events(&self) -> &[Event] {
        &self.clip().events
    }

    fn state(&self, t: f32) -> State {
        self.clip_state(self.clip(), t)
    }
    fn clip_state(&self, clip: &Clip, t: f32) -> State {
        let solver = self.solver(clip, t);
        let keys = &clip.frames;
        let index = keys.partition_point(|k| k.frame as f32 <= t);
        let left = keys.get(index.saturating_sub(1));
        let base = left.map(|k| &k.pose).or(clip.rest.as_ref());
        let mut state = if let Some(pose) = base {
            State {
                positions: pose.p.clone(),
                variants: pose.v.clone(),
            }
        } else {
            State {
                positions: self.doc.points.iter().map(|p| p.p).collect(),
                variants: self.doc.layers.iter().map(|l| l.variant).collect(),
            }
        };
        let p = &mut state.positions;
        for (i, v) in p.iter_mut().enumerate() {
            let pin = solver.control(i);
            if pin.locked {
                *v = pin.world;
            }
        }
        if let (Some(a), Some(b)) = (left, keys.get(index)) {
            if t > a.frame as f32 {
                let u = a
                    .pose
                    .curve
                    .factor((t - a.frame as f32) / (b.frame - a.frame) as f32);
                for (i, (x, y)) in p.iter_mut().zip(&b.pose.p).enumerate() {
                    if solver.control(i).locked {
                        continue;
                    }
                    *x = x.lerp(*y, u);
                }
                solver.project(p, 48, &[]);
            }
        }
        let targets: Vec<_> = self
            .doc
            .points
            .iter()
            .enumerate()
            .filter(|(i, _)| !solver.control(*i).locked)
            .filter_map(|(i, p)| sample(&p.tracks.get(&clip.title)?.p, t, V::lerp).map(|v| (i, v)))
            .collect();
        solver.apply_targets(p, &targets);
        let relative: Vec<_> = self
            .doc
            .points
            .iter()
            .enumerate()
            .filter_map(|(i, pin)| {
                let ctrl = solver.control(i);
                if ctrl.locked || !ctrl.follow {
                    return None;
                }
                let offset = sample(&pin.tracks.get(&clip.title)?.relative, t, V::lerp)?;
                Some((i, p[pin.parent?] + offset))
            })
            .collect();
        solver.apply_targets(p, &relative);
        self.plant(clip, t, p);
        self.attach(clip, t, p);
        state
    }
    /// Named project-space pose in the same orientation as a baked marker.
    pub fn marker(&self, time: f32, name: &str) -> Option<[f32; 3]> {
        let mut ids = self
            .doc
            .points
            .iter()
            .enumerate()
            .filter(|(_, p)| !name.is_empty() && p.title == name);
        let (i, pin) = ids.next()?;
        if ids.next().is_some() {
            return None;
        }
        let points = self.state(super::wrap(time, self.len())).positions;
        let p = points[i];
        let a = pin.parent.map_or(0., |j| {
            let d = p - points[j];
            d.y.atan2(d.x)
        });
        let t = super::wrap(time, self.len());
        let p = p + self.presentation_offset(self.clip(), &points, t);
        Some([p.x, p.y, a])
    }
    /// Return the anchor positions in project space, in document order.
    pub fn anchors(&self, time: f32) -> Vec<Point> {
        let t = super::wrap(time, self.len());
        let points = self.state(t).positions;
        let offset = self.presentation_offset(self.clip(), &points, t);
        points
            .into_iter()
            .map(|point| (point + offset).into())
            .collect()
    }

    /// Evaluate the active clip at a fractional frame, looping at length.
    pub fn sample(&self, time: f32, skin: Option<&str>) -> Vec<Draw<'_>> {
        self.sample_once(super::wrap(time, self.len()), skin)
    }
    pub(super) fn sample_once(&self, time: f32, skin: Option<&str>) -> Vec<Draw<'_>> {
        let t = time.max(0.).min(self.len() as f32);
        let pose = self.pose_at(t);
        self.draw_pose(t, skin, &pose)
    }

    fn pose_at(&self, t: f32) -> mixer::Pose {
        self.clip_pose(self.clip(), t)
    }
    fn presentation_offset(&self, clip: &Clip, points: &[V], t: f32) -> V {
        let Some(motion) = &clip.in_place else {
            return V::default();
        };
        if t == 0. {
            return V::default();
        }
        let origin = *clip
            .motion_origin
            .get_or_init(|| self.clip_state(clip, 0.).positions[motion.pin]);
        let correction = origin - points[motion.pin];
        math::v(
            if motion.x { correction.x } else { 0. },
            if motion.y { correction.y } else { 0. },
        )
    }

    fn clip_pose(&self, clip: &Clip, t: f32) -> mixer::Pose {
        let state = self.clip_state(clip, t);
        let properties = self
            .doc
            .layers
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let mut variant = state.variants[i];
                let mut opacity = l.base_opacity.unwrap_or(l.opacity);
                let mut turn = l.base_turn.unwrap_or(l.turn);
                let mut magnify = l.base_magnify.unwrap_or(l.magnify);
                if let Some(keys) = l.tracks.get(&clip.title) {
                    variant = sample(&keys.variant, t, |a, _, _| a).unwrap_or(variant);
                    opacity = scalar(&keys.opacity, t, opacity);
                    turn = scalar(&keys.turn, t, turn);
                    magnify = scalar(&keys.magnify, t, magnify);
                }
                mixer::Properties {
                    variant,
                    opacity,
                    turn,
                    magnify,
                }
            })
            .collect();
        let offset = self.presentation_offset(clip, &state.positions, t);
        mixer::Pose {
            offset,
            positions: state.positions,
            properties,
        }
    }

    fn draw_pose(&self, t: f32, skin: Option<&str>, state: &mixer::Pose) -> Vec<Draw<'_>> {
        let mut meshes = Vec::new();
        if !self.joins.is_empty() {
            let mut flat = vec![];
            for (i, l) in self.doc.layers.iter().enumerate() {
                let prop = state.properties[i];
                let start = flat.len();
                flat.extend(l.geometry(self, &state.positions, t, prop.turn, prop.magnify));
                meshes.push(start..flat.len());
            }
            self.stitch(&mut flat);
            return self.draw_layers(t, skin, state, Some((&flat, &meshes)));
        }
        self.draw_layers(t, skin, state, None)
    }
    fn draw_layers(
        &self,
        t: f32,
        skin: Option<&str>,
        state: &mixer::Pose,
        stitched: Option<(&[Point], &[std::ops::Range<usize>])>,
    ) -> Vec<Draw<'_>> {
        crate::order(&self.clip().order, self.doc.layers.len(), t as usize)
            .map(|i| (i, &self.doc.layers[i]))
            .filter(|(_, l)| l.visible)
            .map(|(i, l)| {
                let mixer::Properties {
                    mut variant,
                    opacity,
                    turn,
                    magnify,
                } = state.properties[i];
                if let Some(&index) = skin.and_then(|s| l.skins.get(s)) {
                    variant = index
                }
                let mut vertices = match stitched {
                    Some((flat, ranges)) => flat[ranges[i].clone()].to_vec(),
                    None => l.geometry(self, &state.positions, t, turn, magnify),
                };
                if state.offset != V::default() {
                    for [x, y] in &mut vertices {
                        *x += state.offset.x;
                        *y += state.offset.y;
                    }
                }
                Draw {
                    name: &l.title,
                    vertices,
                    uv: &l.uv,
                    indices: &l.indices,
                    cut: l.cut,
                    texture: &l.pixels[variant],
                    opacity,
                }
            })
            .collect()
    }
    pub fn render(
        &self,
        time: f32,
        size: u32,
        scale: f32,
        skin: Option<&str>,
    ) -> Result<RgbaImage, String> {
        render_draws(self.sample(time, skin), size, size, scale, [0.; 2])
    }
}
