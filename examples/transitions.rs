//! Replay the commands captured by the standalone Godot gallery, without Godot.
use anchor_runtime::{Mixer, Project};
use serde::Deserialize;
use std::{env, fs, path::PathBuf};

#[derive(Deserialize)]
struct Record {
    clip: String,
    fade: f64,
    events: Vec<String>,
    frame: f64,
    playing: bool,
    pins: Vec<[f32; 2]>,
    layers: Vec<(f32, usize, Vec<[f32; 2]>)>,
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(env::args_os().nth(1).ok_or("expected gallery directory")?);
    for name in ["spider", "chest", "flag"] {
        let project = Project::load(&fs::read(dir.join(format!("samples/{name}.anchor.json")))?)?;
        let mut player = Mixer::new(project);
        player.looping = name != "chest";
        let records: Vec<Record> =
            serde_json::from_slice(&fs::read(dir.join(format!("{name}.trace.json")))?)?;
        assert!(!records.is_empty());
        let mut worst = 0f32;
        for (n, r) in records.iter().enumerate() {
            let tick = if r.clip.is_empty() {
                player.tick(1. / 24.)?
            } else {
                player.play_clip(&r.clip, r.fade)?
            };
            assert_eq!(tick.events, r.events, "{name} events {n}");
            assert_eq!(player.playing(), r.playing);
            assert!((player.position() - r.frame).abs() < 1e-6);
            let pins = player.anchors();
            assert_eq!(pins.len(), r.pins.len());
            for (a, b) in pins.iter().zip(&r.pins) {
                let d = (a[0] - b[0]).hypot(a[1] - b[1]);
                assert!(d < 0.01, "{name} step {n} pin delta {d}");
                worst = worst.max(d);
            }
            let draws = player.sample(None);
            assert_eq!(draws.len(), r.layers.len());
            for (draw, (opacity, variant, xy)) in draws.iter().zip(&r.layers) {
                assert!((draw.opacity - opacity).abs() < 1e-5);
                assert_eq!(*variant, 0);
                assert_eq!(draw.vertices.len(), xy.len());
                for (a, b) in draw.vertices.iter().zip(xy) {
                    let d = (a[0] - b[0]).hypot(a[1] - b[1]);
                    assert!(
                        d.is_finite() && d < 0.01,
                        "{name} step {n}: {} delta {d}",
                        draw.name
                    );
                    worst = worst.max(d);
                }
            }
        }
        player.seek(10.);
        player.speed = -2.;
        player.resume();
        player.tick(1. / 24.)?;
        assert_eq!(player.position(), 8.);
        println!(
            "PASS {name}: {} samples, max error {worst} px",
            records.len()
        );
    }
    Ok(())
}
