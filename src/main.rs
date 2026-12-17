mod automation;
use anchor_runtime::{render_draws, Animation, Player, Project};
use image::{
    codecs::gif::{GifEncoder, Repeat},
    Delay, Frame,
};
use serde::Deserialize;
use std::{env, error::Error, fs};

const USAGE:&str="anchor-runtime input.anchor.json|input.motion.json output.png|output.gif [frame] [skin] [--clip NAME] [--size WxH] [--center X,Y] [--height UNITS]\nanchor-runtime input.anchor.json --list";
#[derive(Deserialize)]
struct Header {
    anchor: Option<u32>,
    anchor_motion: Option<u32>,
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args().skip(1);
    let Some(input) = args.next() else {
        return Err(USAGE.into());
    };
    if matches!(
        input.as_str(),
        "inspect" | "validate" | "preview" | "apply" | "export" | "session"
    ) && !std::path::Path::new(&input).is_file()
    {
        automation::run(&input, args);
        return Ok(());
    }
    if input == "--help" || input == "-h" {
        println!("{USAGE}\n{}", automation::HELP);
        return Ok(());
    }
    let output = args.next().ok_or(USAGE)?;
    let gif = output.to_ascii_lowercase().ends_with(".gif");
    let mut size = if gif { (512, 512) } else { (1024, 1024) };
    let mut center = [0.; 2];
    let mut height = 512f32;
    let mut clip = None;
    let mut pos = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--clip" => clip = Some(args.next().ok_or(USAGE)?),
            "--size" => {
                let val = args.next().ok_or(USAGE)?;
                let (w, h) = val.split_once('x').ok_or("expected WIDTHxHEIGHT")?;
                size = (w.parse::<u32>()?, h.parse::<u32>()?);
            }
            "--center" => {
                let val = args.next().ok_or(USAGE)?;
                let (x, y) = val.split_once(',').ok_or("expected X,Y")?;
                center = [x.parse()?, y.parse()?];
            }
            "--height" => height = args.next().ok_or(USAGE)?.parse()?,
            _ if !arg.starts_with("--") && pos.len() < 2 => pos.push(arg),
            _ => return Err(USAGE.into()),
        }
    }
    let bytes = fs::read(&input)?;
    let header: Header = serde_json::from_slice(&bytes)?;
    let animation: Box<dyn Animation> = match (header.anchor, header.anchor_motion) {
        (Some(2), None) => {
            let mut doc = Project::load(&bytes)?;
            if output == "--list" {
                for title in doc.clips() {
                    println!("{title}")
                }
                return Ok(());
            }
            if let Some(name) = clip {
                doc.select_clip(&name)?
            }
            Box::new(doc)
        }
        (None, Some(1)) => {
            let motion = Player::load(&bytes)?;
            if output == "--list" {
                println!("{}", motion.name());
                return Ok(());
            }
            if clip.is_some_and(|name| name != motion.name()) {
                return Err("motion contains a different clip".into());
            }
            Box::new(motion)
        }
        _ => return Err("expected an Anchor 2 project or AVM1 motion".into()),
    };
    drop(bytes);
    let frame = pos
        .first()
        .map(|s| s.parse::<f32>())
        .transpose()?
        .unwrap_or(0.);
    if !frame.is_finite() {
        return Err("invalid frame".into());
    }
    let skin = pos.get(1).map(String::as_str);
    let scale = size.1 as f32 / height;
    let render = |t| {
        render_draws(
            animation.sample_at(t, skin, true),
            size.0,
            size.1,
            scale,
            center,
        )
    };
    if gif {
        if animation.fps() > 100 {
            return Err("GIF cannot represent more than 100 fps".into());
        }
        let first = render(frame)?;
        let mut encoder = GifEncoder::new_with_speed(fs::File::create(&output)?, 18);
        encoder.set_repeat(Repeat::Infinite)?;
        for t in 0..animation.frames() {
            let img = if t == 0 {
                first.clone()
            } else {
                render(frame + t as f32)?
            };
            let delay = gif_delay(t as u64, animation.fps());
            encoder.encode_frame(Frame::from_parts(
                img,
                0,
                0,
                Delay::from_numer_denom_ms(delay, 1),
            ))?;
        }
    } else if output.to_ascii_lowercase().ends_with(".png") {
        render(frame)?.save(&output)?;
    } else {
        return Err(USAGE.into());
    }
    println!(
        "{}: {} frames @ {} fps, {}x{}",
        animation.name(),
        animation.frames(),
        animation.fps(),
        size.0,
        size.1
    );
    Ok(())
}

/// Round cumulative time to GIF centiseconds so rounding does not accumulate.
fn gif_delay(frame: u64, fps: u32) -> u32 {
    let fps = fps as u64;
    let end = |i: u64| (i * 100 + fps / 2) / fps;
    ((end(frame + 1) - end(frame)) * 10) as u32
}
#[test]
fn gif_duration() {
    for fps in [12, 24, 25, 30, 60, 100] {
        assert_eq!(
            (0..(fps * 2) as u64)
                .map(|i| gif_delay(i, fps))
                .sum::<u32>(),
            2000
        );
    }
}
