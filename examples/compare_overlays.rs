use anchor_runtime::{Mixer, Overlay, Project};
use std::{env, fs};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = env::args().collect::<Vec<_>>();
    let mut player = Mixer::new(Project::load(&fs::read(&args[1])?)?);
    let rows: Vec<(String, f64, Overlay, Vec<[f32; 2]>)> =
        serde_json::from_slice(&fs::read(&args[2])?)?;
    let mut max = 0f32;
    assert!(!rows.is_empty());
    player.looping = false;
    for (name, t, item, expected) in rows {
        player.play_clip(&name, 0.)?;
        player.seek(t);
        player.set_overlays(vec![item])?;
        let actual = player.anchors();
        assert_eq!(actual.len(), expected.len());
        for (a, b) in actual.iter().zip(expected) {
            max = max.max((a[0] - b[0]).hypot(a[1] - b[1]));
        }
    }
    println!("maximum mask error {max} px");
    assert!(max < 0.05);
    Ok(())
}
