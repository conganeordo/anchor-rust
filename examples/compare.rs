//! Compare every visible draw against an independently baked Godot reference.
use anchor_runtime::{Player, Project};
use std::{env, error::Error, fs};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    if args.len() != 2 {
        return Err("expected project.anchor.json reference.motion.json".into());
    }
    let mut project = Project::load(&fs::read(&args[0])?)?;
    let reference = Player::load(&fs::read(&args[1])?)?;
    project.select_clip(reference.name())?;
    assert_eq!(project.fps(), reference.fps());
    assert_eq!(project.len(), reference.len());
    assert_eq!(project.events(), reference.events());
    let mut worst = 0f32;
    let mut at = String::new();
    let mut count = 0;
    for t in 0..project.len() {
        for name in reference.marker_names() {
            let m = reference.marker(t, name).ok_or("missing baked marker")?;
            let p = project
                .marker(t as f32, name)
                .ok_or("missing live marker")?;
            assert!(
                (m[0] - p[0]).hypot(m[1] - p[1]) < 0.01,
                "marker {name} frame {t}"
            );
            assert!((m[2] - p[2]).cos() > 0.99999);
        }
        let a = project.sample(t as f32, None);
        let b = reference.sample(t as f32, None);
        assert_eq!(a.len(), b.len());
        for (l, r) in a.iter().zip(b.iter()) {
            assert_eq!(l.name, r.name);
            assert_eq!(l.indices, r.indices);
            assert_eq!(l.uv.len(), r.uv.len());
            for (u, v) in l.uv.iter().zip(r.uv) {
                assert!((u[0] - v[0]).abs() < 0.000001 && (u[1] - v[1]).abs() < 0.000001);
            }
            assert!(
                l.texture == r.texture,
                "texture mismatch, {} frame {}",
                l.name,
                t
            );
            assert!(
                (l.opacity - r.opacity).abs() < 0.00001,
                "opacity mismatch, {} frame {}",
                l.name,
                t
            );
            assert_eq!(l.vertices.len(), r.vertices.len());
            for (i, (x, y)) in l.vertices.iter().zip(&r.vertices).enumerate() {
                let d = (x[0] - y[0]).hypot(x[1] - y[1]);
                assert!(d.is_finite());
                count += 1;
                if d > worst {
                    worst = d;
                    at = format!("{} frame {}, vertex {} {:?} vs {:?}", l.name, t, i, x, y)
                }
            }
        }
    }
    println!(
        "{} / {}: {} frames, {} vertices, max error {:.7} px {}",
        args[0],
        project.name(),
        project.len(),
        count,
        worst,
        at
    );
    if count == 0 || worst > 0.01 {
        return Err("no geometry or deviation exceeds 0.01 px".into());
    }
    Ok(())
}
