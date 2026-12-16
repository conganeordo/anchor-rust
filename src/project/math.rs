use serde::Deserialize;
use std::ops::{Add, AddAssign, Div, Mul, Sub, SubAssign};

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
pub struct V {
    pub x: f32,
    pub y: f32,
}
pub fn v(x: f32, y: f32) -> V {
    V { x, y }
}
impl From<V> for [f32; 2] {
    fn from(a: V) -> Self {
        [a.x, a.y]
    }
}
impl Add for V {
    type Output = Self;
    fn add(self, b: Self) -> V {
        v(self.x + b.x, self.y + b.y)
    }
}
impl Sub for V {
    type Output = Self;
    fn sub(self, b: Self) -> V {
        v(self.x - b.x, self.y - b.y)
    }
}
impl Mul<f32> for V {
    type Output = Self;
    fn mul(self, s: f32) -> V {
        v(self.x * s, self.y * s)
    }
}
impl Div<f32> for V {
    type Output = Self;
    fn div(self, s: f32) -> V {
        v(self.x / s, self.y / s)
    }
}
impl AddAssign for V {
    fn add_assign(&mut self, a: Self) {
        *self = *self + a;
    }
}
impl SubAssign for V {
    fn sub_assign(&mut self, a: Self) {
        *self = *self - a;
    }
}
impl V {
    pub fn dot(self, b: V) -> f32 {
        self.x * b.x + self.y * b.y
    }
    pub fn cross(self, b: V) -> f32 {
        self.x * b.y - self.y * b.x
    }
    pub fn sq(self) -> f32 {
        self.dot(self)
    }
    pub fn length(self) -> f32 {
        self.sq().sqrt()
    }
    pub fn normal(self) -> V {
        let n = self.length();
        if n > 0. {
            self / n
        } else {
            self
        }
    }
    pub fn perp(self) -> V {
        v(self.y, -self.x)
    }
    pub fn rotate(self, a: f32) -> V {
        let (sin, cos) = a.sin_cos();
        v(self.x * cos - self.y * sin, self.x * sin + self.y * cos)
    }
    pub fn angle(self, b: V) -> f32 {
        self.cross(b).atan2(self.dot(b))
    }
    pub fn lerp(self, b: V, t: f32) -> V {
        self + (b - self) * t
    }
}
