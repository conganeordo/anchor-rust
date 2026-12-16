//! Playback core for baked Anchor motion.
use base64::{engine::general_purpose::STANDARD, Engine};
use image::{GenericImageView, Pixel, Rgba, RgbaImage};
use serde::Deserialize;
use std::collections::HashMap;
type Point = [f32; 2];

#[derive(Deserialize)]
struct Pack {
    anchor_motion: u32,
    name: String,
    fps: u32,
    layers: Vec<Layer>,
    frames: Vec<Vec<State>>,
    events: Vec<Event>,
}
#[derive(Deserialize)]
pub struct Event {
    pub name: String,
    pub t: usize,
}
#[derive(Deserialize)]
struct Layer {
    name: String,
    uv: Vec<Point>,
    triangles: Vec<usize>,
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
    pub texture: &'a RgbaImage,
    pub opacity: f32,
}

impl Player {
    pub fn load(bytes: &[u8]) -> Result<Self, String> {
        let mut p: Pack = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if p.anchor_motion != 1 || !(1..=240).contains(&p.fps) || p.frames.is_empty() {
            return Err("invalid motion header".into());
        }
        for layer in &mut p.layers {
            if layer.triangles.len() % 3 != 0
                || layer.triangles.iter().any(|i| *i >= layer.uv.len())
                || layer.skins.values().any(|i| *i >= layer.images.len())
            {
                return Err("bad topology or skin".into());
            }
            for src in layer.images.drain(..) {
                let bytes = STANDARD.decode(src).map_err(|e| e.to_string())?;
                let tex = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
                    .map_err(|e| e.to_string())?;
                if tex.dimensions().0 == 0 || tex.dimensions().1 == 0 {
                    return Err("empty texture".into());
                }
                layer.pixels.push(tex.into_rgba8());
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
                for xy in b.chunks_exact(8) {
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
        let f = if time.is_finite() {
            time.rem_euclid(self.len() as f32)
        } else {
            0.0
        };
        let i = f as usize % self.len();
        let a = &self.0.frames[i];
        let b = &self.0.frames[(i + 1) % self.len()];
        let t = f.fract();
        self.0
            .layers
            .iter()
            .enumerate()
            .map(|(j, l)| {
                let (x, y) = (&a[j], &b[j]);
                let variant = skin
                    .and_then(|s| l.skins.get(s))
                    .copied()
                    .unwrap_or(x.variant);
                Draw {
                    name: &l.name,
                    vertices: x
                        .points
                        .iter()
                        .zip(&y.points)
                        .map(|(p, q)| [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t])
                        .collect(),
                    uv: &l.uv,
                    indices: &l.triangles,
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
        if !(1..=8192).contains(&size) || !scale.is_finite() || scale <= 0.0 {
            return Err("invalid viewport".into());
        }
        let mut img = RgbaImage::new(size, size);
        let mut seen = vec![0usize; size as usize * size as usize];
        for (index, mut draw) in self.sample(time, skin).into_iter().enumerate() {
            for p in &mut draw.vertices {
                for x in p {
                    *x = *x * scale + 0.5 * size as f32;
                }
            }
            for tri in draw.indices.chunks_exact(3) {
                triangle(&mut img, &draw, tri, &mut seen, index + 1);
            }
        }
        Ok(img)
    }
}
fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}
fn cross(a: Point, b: Point) -> f32 {
    a[0] * b[1] - a[1] * b[0]
}
fn triangle(img: &mut RgbaImage, d: &Draw<'_>, ids: &[usize], seen: &mut [usize], mark: usize) {
    let (i, j, k) = (ids[0], ids[1], ids[2]);
    let (a, b, c) = (d.vertices[i], d.vertices[j], d.vertices[k]);
    let (ab, ac) = (sub(b, a), sub(c, a));
    let det = cross(ab, ac);
    if det.abs() < 1e-7 {
        return;
    }
    let bounds = |n: usize| {
        (a[n].min(b[n]).min(c[n]).floor() as u32)
            ..(a[n].max(b[n]).max(c[n]).ceil() as u32).min(img.width())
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
            let ap = sub([x as f32 + 0.5, y as f32 + 0.5], a);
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
