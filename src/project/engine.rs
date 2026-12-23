//! Host-owned textures. Keep the same validated solver and mixer as Project.
use super::{
    math::{v, V},
    Mixer, Overlay, Point, Project,
};

pub struct EngineRig(Mixer, V);
fn vec2(p: Point) -> V {
    v(p[0], p[1])
}

impl EngineRig {
    /// Input is an Anchor project with one placeholder string per texture.
    /// No raster images are decoded or returned by this interface.
    pub fn load(json: &[u8]) -> Result<Self, String> {
        Ok(Self(
            Mixer::new(Project::load_with_images(json, false)?),
            V::default(),
        ))
    }
    pub fn overlays(&mut self, items: Vec<Overlay>) -> Result<(), String> {
        self.0.set_overlays(items)
    }
    /// Position pairs followed by (turn,scale) and (opacity,variant) per layer.
    pub fn sample(
        &mut self,
        clip: &str,
        t: f64,
        fade: f64,
        start: bool,
        smooth: bool,
    ) -> Result<Vec<Point>, String> {
        if !t.is_finite() || !(0.0..=1.).contains(&fade) {
            return Err("invalid time".into());
        }
        self.0.smooth_fade = smooth;
        let pose = self.0.evaluate(clip, t, fade, start)?;
        self.1 = pose.offset;
        let mut output: Vec<Point> = pose.positions.into_iter().map(Into::into).collect();
        for prop in pose.properties {
            output.push([prop.turn, prop.magnify]);
            output.push([prop.opacity, prop.variant as f32]);
        }
        Ok(output)
    }
    pub fn presentation_offset(&self) -> Point {
        self.1.into()
    }
    pub fn queue_waypoint(&mut self, clip: &str, t: f32) -> bool {
        self.0.queue_waypoint(clip, t)
    }
    pub fn support_frame(&self, name: &str, time: f32, positions: &[Point]) -> Option<f32> {
        let points = positions.iter().copied().map(vec2).collect::<Vec<_>>();
        self.0.project_ref().support_frame(name, time, &points)
    }
    pub fn warp(
        &self,
        layer: usize,
        positions: &[Point],
        x: Point,
        soft: bool,
        transform: Point,
    ) -> Option<Point> {
        let project = self.0.project_ref();
        if positions.len() != project.doc.points.len() {
            return None;
        }
        let p: Vec<V> = positions.iter().copied().map(vec2).collect();
        Some(
            project
                .doc
                .layers
                .get(layer)?
                .warp(project, &p, vec2(x), soft, transform)
                .into(),
        )
    }
    /// Flattened vertices in layer order, including hidden layers.
    pub fn stitch(&self, mut points: Vec<Point>) -> Result<Vec<Point>, String> {
        let project = self.0.project_ref();
        if points.len() != project.doc.layers.iter().map(|l| l.uv.len()).sum::<usize>() {
            return Err("invalid stitch buffer".into());
        }
        project.stitch(&mut points);
        Ok(points)
    }
    pub fn mesh(
        &self,
        layer: usize,
        t: f32,
        positions: &[Point],
        transform: Point,
        mut callback: impl FnMut(usize, &mut [Point]),
    ) -> Result<Vec<Point>, String> {
        let project = self.0.project_ref();
        if positions.len() != project.doc.points.len() {
            return Err("invalid pose size".into());
        }
        let l = project.doc.layers.get(layer).ok_or("invalid layer")?;
        let p: Vec<V> = positions.iter().copied().map(vec2).collect();
        Ok(l.geometry_with(project, &p, t, transform, |index, verts| {
            let mut points: Vec<Point> = verts.iter().copied().map(Into::into).collect();
            callback(index, &mut points);
            for (out, p) in verts.iter_mut().zip(points) {
                *out = vec2(p);
            }
        }))
    }
    pub fn solve(
        &self,
        t: f32,
        positions: &[Point],
        targets: &[(usize, Point)],
        mode: &str,
    ) -> Result<Vec<Point>, String> {
        let project = self.0.project_ref();
        let mut p: Vec<V> = positions.iter().copied().map(vec2).collect();
        if p.len() != project.doc.points.len() || targets.iter().any(|(i, _)| *i >= p.len()) {
            return Err("invalid target".into());
        }
        let solver = project.solver(project.clip(), t);
        let requested: Vec<_> = targets
            .iter()
            .filter(|(i, _)| !solver.control(*i).locked)
            .map(|(i, v)| (*i, vec2(*v)))
            .collect();
        match mode {
            "place" => solver.place(&mut p, &requested),
            "targets" => solver.apply_targets(&mut p, &requested),
            "project" => solver.project(&mut p, 48, &requested),
            _ => return Err("unknown solve mode".into()),
        }
        project.attach(project.clip(), t, &mut p);
        Ok(p.into_iter().map(Into::into).collect())
    }
}
