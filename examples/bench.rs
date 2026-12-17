use anchor_runtime::Project;
use std::{hint::black_box, time::Instant};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("provide an Anchor project")?;
    let mut project = Project::load(&std::fs::read(path)?)?;
    for name in project.clips().map(str::to_owned).collect::<Vec<_>>() {
        project.select_clip(&name)?;
        let mut times = Vec::new();
        for block in 0..105 {
            let start = Instant::now();
            for i in 0..64 {
                black_box(project.sample((block * 64 + i) as f32 * 0.5, None));
            }
            if block >= 5 {
                times.push(start.elapsed().as_nanos() / 64);
            }
        }
        times.sort();
        println!("{name} ns/sample median={} p95={}", times[50], times[95]);
    }
    Ok(())
}
