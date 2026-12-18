use super::{Draw, Event, Player, Project};

/// Common interface for a selected project clip or a baked motion.
pub trait Animation {
    fn name(&self) -> &str;
    fn frames(&self) -> usize;
    fn fps(&self) -> u32;
    fn events(&self) -> &[Event];
    fn sample_at(&self, time: f32, skin: Option<&str>, looping: bool) -> Vec<Draw<'_>>;
}
macro_rules! animation {
    ($kind:ty) => {
        impl Animation for $kind {
            fn name(&self) -> &str {
                self.name()
            }
            fn frames(&self) -> usize {
                self.len()
            }
            fn fps(&self) -> u32 {
                self.fps()
            }
            fn events(&self) -> &[Event] {
                self.events()
            }
            fn sample_at(&self, time: f32, skin: Option<&str>, looping: bool) -> Vec<Draw<'_>> {
                if looping {
                    self.sample(time, skin)
                } else {
                    self.sample_once(time, skin)
                }
            }
        }
    };
}
animation!(Project);
animation!(Player);

/// Independent playhead. Share an immutable animation between many instances.
pub struct Playback<'a> {
    pub(crate) animation: &'a dyn Animation,
    pub(crate) frame: f64,
    pub(crate) playing: bool,
    pub looping: bool,
    pub speed: f64,
}
#[derive(Default, Debug, PartialEq)]
pub struct Tick<'a> {
    pub events: Vec<&'a str>,
    pub finished: bool,
}
impl<'a> Playback<'a> {
    pub fn new(animation: &'a dyn Animation) -> Self {
        Self {
            animation,
            frame: 0.,
            playing: false,
            looping: true,
            speed: 1.,
        }
    }
    pub fn position(&self) -> f64 {
        self.frame
    }
    pub fn playing(&self) -> bool {
        self.playing
    }
    pub fn seek(&mut self, frame: f64) {
        if !frame.is_finite() {
            return;
        }
        let n = self.animation.frames() as f64;
        self.frame = if self.looping {
            frame.rem_euclid(n)
        } else {
            frame.clamp(0., n)
        };
    }
    /// Returns entry markers immediately. Resuming never replays them.
    pub fn play(&mut self, restart: bool) -> Tick<'a> {
        if restart {
            self.frame = if self.speed < 0. {
                self.animation.frames().saturating_sub(1) as f64
            } else {
                0.
            }
        }
        self.playing = true;
        let mut tick = Tick::default();
        if restart && self.speed >= 0. {
            tick.events.extend(
                self.animation
                    .events()
                    .iter()
                    .filter(|e| e.t == 0)
                    .map(|e| e.name.as_str()),
            );
        }
        tick
    }
    pub fn pause(&mut self) {
        self.playing = false;
    }
    pub fn stop(&mut self) {
        self.pause();
        self.frame = 0.;
    }
    pub fn sample(&self, skin: Option<&str>) -> Vec<Draw<'a>> {
        self.animation
            .sample_at(self.frame as f32, skin, self.looping)
    }
    /// Advance by seconds. Seeking is silent. Events are returned in crossing
    /// order, including both markers at the boundary between adjacent loops.
    /// An excessive event burst is rejected without advancing the clock.
    pub fn tick(&mut self, seconds: f64) -> Result<Tick<'a>, String> {
        let mut tick = Tick::default();
        if !self.playing || self.speed == 0. || seconds == 0. {
            return Ok(tick);
        }
        let n = self.animation.frames() as f64;
        let old = self.frame;
        let end = old + seconds * self.animation.fps() as f64 * self.speed;
        (self.frame, tick) = advance_clock(self.animation.events(), old, end, n, self.looping)?;
        if tick.finished {
            self.pause()
        }
        Ok(tick)
    }
}

/// Advance to an unwrapped frame and collect events atomically.
pub fn advance_clock(
    events: &[Event],
    old: f64,
    mut end: f64,
    n: f64,
    looping: bool,
) -> Result<(f64, Tick<'_>), String> {
    if !old.is_finite() || !end.is_finite() || !n.is_finite() || n <= 0. {
        return Err("invalid time or clip length".into());
    }
    let finished = !looping && (end <= 0. || end >= n);
    if !looping {
        end = end.clamp(0., n);
    }
    let events = crossed_events(events, old, end, n, looping)?;
    Ok((
        if looping { end.rem_euclid(n) } else { end },
        Tick { events, finished },
    ))
}

pub fn crossed_events(
    events: &[Event],
    old: f64,
    end: f64,
    n: f64,
    looping: bool,
) -> Result<Vec<&str>, String> {
    if n <= 0. || !old.is_finite() || !end.is_finite() || old == end {
        return Ok(vec![]);
    }
    let forward = end > old;
    let mut hits = Vec::new();
    for event in events {
        let t = event.t as f64;
        if !looping {
            if (old < t && t <= end) || (end <= t && t < old) {
                hits.push((t, event))
            }
            continue;
        }
        let first = if forward {
            ((old - t) / n).floor() + 1.
        } else {
            ((old - t) / n).ceil() - 1.
        };
        let mut at = first * n + t;
        while if forward { at <= end } else { at >= end } {
            if hits.len() >= 65536 {
                return Err(
                    "more than 65536 markers in one tick, seek or subdivide the step".into(),
                );
            }
            hits.push((at, event));
            at += if forward { n } else { -n };
        }
    }
    hits.sort_by(|a, b| {
        let order = a.0.total_cmp(&b.0).then_with(|| b.1.t.cmp(&a.1.t));
        if forward {
            order
        } else {
            order.reverse()
        }
    });
    Ok(hits.into_iter().map(|(_, ev)| ev.name.as_str()).collect())
}
