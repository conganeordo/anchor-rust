use anchor_runtime::Player;
use image::{
    codecs::gif::{GifEncoder, Repeat},
    Delay, Frame,
};
use std::{env, error::Error, fs};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args().collect();
    if args.len() < 3 {
        return Err(
            "usage: anchor-runtime clip.motion.json output.gif|output.png [frame] [skin]".into(),
        );
    }
    let player = Player::load(&fs::read(&args[1])?)?;
    let skin = args.get(4).map(String::as_str);
    if args[2].ends_with(".gif") {
        let mut encoder = GifEncoder::new_with_speed(fs::File::create(&args[2])?, 18);
        encoder.set_repeat(Repeat::Infinite)?;
        for t in 0..player.len() {
            let img = player.render(t as f32, 512, 1.0, skin)?;
            encoder.encode_frame(Frame::from_parts(
                img,
                0,
                0,
                Delay::from_numer_denom_ms(1000, player.fps()),
            ))?;
        }
    } else {
        let t = args.get(3).map(|s| s.parse()).transpose()?.unwrap_or(0.);
        player.render(t, 1024, 2., skin)?.save(&args[2])?;
    }
    println!(
        "{}: {} frames @ {} fps",
        player.name(),
        player.len(),
        player.fps()
    );
    Ok(())
}
