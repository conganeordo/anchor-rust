//! Anchor project and baked motion players.
mod project;
mod transport;
use base64::{engine::general_purpose::STANDARD, Engine};
use image::{GenericImageView, Pixel, Rgba, RgbaImage};
pub use project::{EngineRig, Mixer, Overlay, Project};
use serde::Deserialize;
use std::collections::HashMap;
pub use transport::{advance_clock, crossed_events, Animation, Playback, Tick};
pub type Point = [f32; 2];

#[derive(Deserialize)]
enum OrderCurve {
    #[serde(rename = "step")]
    Step,
}
#[derive(Deserialize)]
pub(crate) struct OrderKey {
    #[serde(rename = "curve")]
    _curve: Option<OrderCurve>,
    t: usize,
    value: Vec<usize>,
}
fn check_order(keys: &[OrderKey], layers: usize, end: usize) -> Result<(), String> {
    let mut prev = None;
    for k in keys {
        let mut ids = k.value.clone();
        ids.sort_unstable();
        if k.t > end || prev.is_some_and(|p| p >= k.t) || ids.into_iter().ne(0..layers) {
            return Err("invalid draw order".into());
        }
        prev = Some(k.t);
    }
    Ok(())
}
fn order(keys: &[OrderKey], layers: usize, frame: usize) -> impl Iterator<Item = usize> + '_ {
    let key = keys.iter().rev().find(|k| k.t <= frame);
    (0..layers).map(move |i| key.map_or(i, |k| k.value[i]))
}
#[derive(Deserialize)]
struct Pack {
    #[serde(default)]
    order: Vec<OrderKey>,
    #[serde(default)]
    markers: Vec<HashMap<String, [f32; 3]>>,
    anchor_motion: u32,
    name: String,
    fps: u32,
    layers: Vec<Layer>,
    frames: Vec<Vec<State>>,
    events: Vec<Event>,
}
#[derive(Deserialize, Debug, PartialEq)]
pub struct Event {
    pub name: String,
    pub t: usize,
}
#[derive(Deserialize)]
struct Layer {
    name: String,
    uv: Vec<Point>,
    triangles: Vec<usize>,
    cut: Option<[usize; 2]>,
    images: Vec<String>,
    skins: HashMap<String, usize>,
    #[serde(skip)]
    pixels: Vec<RgbaImage>,
}
#[derive(Deserialize)]
struct State {
    xy: String,
    variant: usize,
    opacity: f32,
    #[serde(skip)]
    points: Vec<Point>,
}

pub struct Player(Pack);
pub struct Draw<'a> {
    pub name: &'a str,
    pub vertices: Vec<Point>,
    pub uv: &'a [Point],
    pub indices: &'a [usize],
    pub cut: Option<[usize; 2]>,
    pub texture: &'a RgbaImage,
    pub opacity: f32,
}

/// Linear interpolation of matching AVM1 streams, shared by engine hosts.
pub fn interpolate(a: &[Point], b: &[Point], t: f32) -> Vec<Point> {
    a.iter()
        .zip(b)
        .map(|(p, q)| [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t])
        .collect()
}

impl Player {
    pub fn load(bytes: &[u8]) -> Result<Self, String> {
        let mut p: Pack = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if p.anchor_motion != 1
            || !(1..=240).contains(&p.fps)
            || p.frames.is_empty()
            || p.events.iter().any(|e| e.t > p.frames.len())
        {
            return Err("invalid motion header".into());
        }
        check_order(&p.order, p.layers.len(), p.frames.len())?;
        if !p.markers.is_empty() && p.markers.len() != p.frames.len() {
            return Err("invalid marker count".into());
        }
        for layer in &mut p.layers {
            if layer.uv.len() < 3
                || layer
                    .cut
                    .is_some_and(|[a, b]| a == b || a.max(b) >= layer.uv.len())
                || layer.triangles.is_empty()
                || !layer.triangles.len().is_multiple_of(3)
                || layer.triangles.iter().any(|i| *i >= layer.uv.len())
                || layer.skins.values().any(|i| *i >= layer.images.len())
            {
                return Err("bad topology or skin".into());
            }
            for src in layer.images.drain(..) {
                layer.pixels.push(decode_png(src)?);
            }
        }
        for frame in &mut p.frames {
            if frame.len() != p.layers.len() {
                return Err("wrong layer count".into());
            }
            for (state, layer) in frame.iter_mut().zip(&p.layers) {
                let b = STANDARD
                    .decode(std::mem::take(&mut state.xy))
                    .map_err(|e| e.to_string())?;
                if b.len() != 8 * layer.uv.len()
                    || state.variant >= layer.pixels.len()
                    || !(0.0..=1.0).contains(&state.opacity)
                {
                    return Err("bad frame".into());
                }
                for xy in b.as_chunks::<8>().0 {
                    let x = f32::from_le_bytes(xy[0..4].try_into().unwrap());
                    let y = f32::from_le_bytes(xy[4..8].try_into().unwrap());
                    if !x.is_finite() || !y.is_finite() {
                        return Err("invalid position".into());
                    }
                    state.points.push([x, y]);
                }
            }
        }
        Ok(Self(p))
    }
    pub fn marker_names(&self) -> impl Iterator<Item = &str> {
        self.0
            .markers
            .first()
            .into_iter()
            .flat_map(|row| row.keys().map(String::as_str))
    }
    /// Project-space x, y and rotation in radians at a baked frame.
    pub fn marker(&self, frame: usize, name: &str) -> Option<[f32; 3]> {
        self.0.markers.get(frame)?.get(name).copied()
    }
    pub fn name(&self) -> &str {
        &self.0.name
    }
    pub fn len(&self) -> usize {
        self.0.frames.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.frames.is_empty()
    }
    pub fn fps(&self) -> u32 {
        self.0.fps
    }
    pub fn events(&self) -> &[Event] {
        &self.0.events
    }
    /// Sample fractional frames with looping, linear vertex motion and stepped textures.
    pub fn sample(&self, time: f32, skin: Option<&str>) -> Vec<Draw<'_>> {
        self.draw(wrap(time, self.len()), true, skin)
    }
    fn sample_once(&self, time: f32, skin: Option<&str>) -> Vec<Draw<'_>> {
        self.draw(time.max(0.).min((self.len() - 1) as f32), false, skin)
    }
    fn draw(&self, f: f32, looping: bool, skin: Option<&str>) -> Vec<Draw<'_>> {
        let i = f as usize % self.len();
        let a = &self.0.frames[i];
        let b = &self.0.frames[if looping {
            (i + 1) % self.len()
        } else {
            (i + 1).min(self.len() - 1)
        }];
        let t = f.fract();
        order(&self.0.order, self.0.layers.len(), i)
            .map(|j| (j, &self.0.layers[j]))
            .map(|(j, l)| {
                let (x, y) = (&a[j], &b[j]);
                let variant = skin
                    .and_then(|s| l.skins.get(s))
                    .copied()
                    .unwrap_or(x.variant);
                Draw {
                    name: &l.name,
                    vertices: interpolate(&x.points, &y.points, t),
                    uv: &l.uv,
                    indices: &l.triangles,
                    cut: l.cut,
                    texture: &l.pixels[variant],
                    opacity: x.opacity + (y.opacity - x.opacity) * t,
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
fn wrap(t: f32, count: usize) -> f32 {
    if !t.is_finite() {
        return 0.;
    }
    let f = t.rem_euclid(count as f32);
    if f >= count as f32 {
        0.
    } else {
        f
    }
}
fn decode_png(src: String) -> Result<RgbaImage, String> {
    let bytes = STANDARD.decode(src).map_err(|e| e.to_string())?;
    let tex = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    if tex.dimensions().0 == 0 || tex.dimensions().1 == 0 {
        return Err("empty texture".into());
    }
    Ok(tex.into_rgba8())
}
/// Render a sampled scene around the specified center in project coordinates.
pub fn render_draws(
    draws: Vec<Draw<'_>>,
    width: u32,
    height: u32,
    scale: f32,
    center: Point,
) -> Result<RgbaImage, String> {
    if !(1..=8192).contains(&width)
        || !(1..=8192).contains(&height)
        || !scale.is_finite()
        || scale <= 0.
        || !center.iter().all(|x| x.is_finite())
    {
        return Err("invalid viewport".into());
    }
    let mut img = RgbaImage::new(width, height);
    // One byte per pixel instead of a machine word. A fresh epoch is
    // required before layer marks wrap back to 1.
    let mut seen = vec![0u8; width as usize * height as usize];
    for (index, mut draw) in draws.into_iter().enumerate() {
        if draw.vertices.len() != draw.uv.len()
            || draw.indices.iter().any(|i| *i >= draw.vertices.len())
            || draw.texture.width() == 0
            || draw.texture.height() == 0
        {
            return Err("bad draw".into());
        }
        for p in &mut draw.vertices {
            p[0] = (p[0] - center[0]) * scale + 0.5 * width as f32;
            p[1] = (p[1] - center[1]) * scale + 0.5 * height as f32;
        }
        let mark = (index % 255 + 1) as u8;
        if mark == 1 && index != 0 {
            seen.fill(0);
        }
        for tri in draw.indices.as_chunks::<3>().0 {
            triangle(&mut img, &draw, tri, &mut seen, mark);
        }
    }
    Ok(img)
}
fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}
fn cross(a: Point, b: Point) -> f32 {
    a[0] * b[1] - a[1] * b[0]
}
fn triangle(img: &mut RgbaImage, d: &Draw<'_>, ids: &[usize], seen: &mut [u8], mark: u8) {
    let (i, j, k) = (ids[0], ids[1], ids[2]);
    let (a, b, c) = (d.vertices[i], d.vertices[j], d.vertices[k]);
    let (ab, ac) = (sub(b, a), sub(c, a));
    let det = cross(ab, ac);
    if det.abs() < 1e-7 {
        return;
    }
    let bounds = |n: usize| {
        (a[n].min(b[n]).min(c[n]).floor() as u32)
            ..(a[n].max(b[n]).max(c[n]).ceil() as u32).min(if n == 0 {
                img.width()
            } else {
                img.height()
            })
    };
    let xr = bounds(0);
    let yr = bounds(1);
    let (tw, th) = d.texture.dimensions();
    for y in yr {
        for x in xr.clone() {
            let idx = (y * img.width() + x) as usize;
            if seen[idx] == mark {
                continue;
            }
            let pixel = [x as f32 + 0.5, y as f32 + 0.5];
            if let Some([s, e]) = d.cut {
                let origin = d.vertices[s];
                if cross(sub(d.vertices[e], origin), sub(pixel, origin)) < 0. {
                    continue;
                }
            }
            let ap = sub(pixel, a);
            let u = cross(ap, ac) / det;
            let v = cross(ab, ap) / det;
            if u < -1e-5 || v < -1e-5 || u + v > 1.00001 {
                continue;
            }
            seen[idx] = mark;
            let uv = |n: usize, w: u32| {
                ((d.uv[i][n] * (1. - u - v) + d.uv[j][n] * u + d.uv[k][n] * v) * w as f32) as u32
            };
            let &Rgba([r, g, b, a]) = d
                .texture
                .get_pixel(uv(0, tw).min(tw - 1), uv(1, th).min(th - 1));
            img.get_pixel_mut(x, y)
                .blend(&Rgba([r, g, b, (a as f32 * d.opacity).round() as u8]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coverage_marks_wrap_without_dropping_pixels() {
        let red = RgbaImage::from_pixel(1, 1, Rgba([255, 0, 0, 255]));
        let blue = RgbaImage::from_pixel(1, 1, Rgba([0, 0, 255, 255]));
        // Layer 256 reuses layer 1's mark. Intermediate layers are offscreen.
        let draws = (0..256)
            .map(|i| {
                let x = if i == 0 || i == 255 { 0. } else { 20. };
                Draw {
                    name: "patch",
                    vertices: vec![[x, 0.], [x + 4., 0.], [x, 4.]],
                    uv: &[[0., 0.]; 3],
                    indices: &[0, 1, 2],
                    cut: None,
                    texture: if i == 255 { &blue } else { &red },
                    opacity: 1.,
                }
            })
            .collect();
        let img = render_draws(draws, 8, 8, 1., [0.; 2]).unwrap();
        assert_eq!(img.get_pixel(4, 4), blue.get_pixel(0, 0));
    }
    #[test]
    fn invalid_input() {
        assert!(Player::load(b"{}").is_err());
    }
    #[test]
    fn playback() {
        let mut img = RgbaImage::new(1, 1);
        img.put_pixel(0, 0, Rgba([255, 30, 0, 255]));
        let mut buf = std::io::Cursor::new(Vec::new());
        img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
        let coords = |x: f32| {
            STANDARD.encode(
                [x, 0.0, x + 8., 0., x, 8.]
                    .iter()
                    .flat_map(|n| n.to_le_bytes())
                    .collect::<Vec<_>>(),
            )
        };
        let mut pack = serde_json::json!({"anchor_motion":1,"name":"Test","fps":24,"events":[],"layers":[{"name":"L","images":[STANDARD.encode(buf.into_inner())],"skins":{},"uv":[[0,0],[1,0],[0,1]],"triangles":[0,1,2]}],"frames":[[{"variant":0,"xy":coords(0.0),"opacity":1}],[{"variant":0,"xy":coords(4.0),"opacity":0}]]});
        let p = Player::load(pack.to_string().as_bytes()).unwrap();
        assert_eq!(p.sample(0.5, None)[0].vertices[0][0], 2.);
        assert_eq!(
            p.render(2., 32, 1., None).unwrap().get_pixel(17, 17)[0],
            255
        );
        pack["layers"][0]["triangles"][0] = 99.into();
        assert!(Player::load(pack.to_string().as_bytes()).is_err());
    }
}
