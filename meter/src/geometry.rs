use serde::{Deserialize, Serialize};

pub const BACK: u8 = 1;
pub const LEFT: u8 = 2;
pub const RIGHT: u8 = 4;
pub const SIDE: u8 = 8;
pub const FRONT: u8 = 16;
pub const DOT: u8 = 32;
pub const PET: u8 = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Position {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}
impl Position {
    pub fn distance(self, target: Self) -> f32 {
        let x = f64::from(target.x - self.x);
        let y = f64::from(target.y - self.y);
        let z = f64::from(target.z - self.z);
        (x * x + y * y + z * z).sqrt() as f32
    }
    pub fn advance(self, target: Self, speed: i32, ticks: i64) -> Self {
        if ticks == 0 || speed == 0 {
            return self;
        }
        let traveled = speed as f32 * ticks as f32 / 10_000_000.0_f32;
        let distance = self.distance(target);
        if traveled >= distance || distance == 0.0 {
            return target;
        }
        Self {
            x: self.x + (target.x - self.x) * traveled / distance,
            y: self.y + (target.y - self.y) * traveled / distance,
            z: self.z + (target.z - self.z) * traveled / distance,
        }
    }
    pub fn heading(self, target: Self) -> Angle {
        let raw = f64::from(target.y - self.y).atan2(f64::from(target.x - self.x)) * 32768.0
            / std::f64::consts::PI;
        // C# unchecked short conversion wraps at +pi, rather than saturating.
        Angle((raw as i32 as i16) as i32)
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Angle(pub i32);
impl Angle {
    pub fn normalized(self) -> Self {
        Self(self.0.wrapping_add(32768) % 65536 - 32768)
    }
    pub fn offset(self, value: i32) -> Self {
        Self(self.0.wrapping_add(value))
    }
    pub fn radians(self) -> f64 {
        f64::from(self.0) * 9.587379924285257E-05
    }
    pub fn from_radians(value: f64) -> Self {
        Self((value * 32768.0 / std::f64::consts::PI).round() as i32)
    }
    pub fn projectile_direction(self, target: Self) -> u8 {
        let own_degrees = self.0.wrapping_mul(360) / 65536;
        let target_degrees = target.0.wrapping_mul(360) / 65536;
        let mut difference = (target_degrees - own_degrees + 720) % 360;
        let side = if difference > 180 { LEFT } else { RIGHT };
        if difference > 180 {
            difference = 360 - difference;
        }
        if difference <= 55 {
            BACK
        } else if difference >= 125 {
            FRONT
        } else {
            SIDE | side
        }
    }
}
fn check_side(position: Angle, attack: Angle) -> bool {
    let mut position = position.normalized();
    let mut attack = attack.normalized();
    if position.0 < 0 {
        position.0 = position.0.wrapping_neg();
        attack.0 = attack.0.wrapping_neg();
    }
    position.0 <= 16384
        && ((attack.0 <= -24576 && attack.0 > position.0 - 40960)
            || (position.0 < 8192 && attack.0 >= position.offset(-40960).normalized().0))
}
pub fn direction(source: Position, heading: Angle, target: Position, facing: Angle) -> u8 {
    let position = source_heading(target, source, facing);
    let attack = Angle(heading.0.wrapping_sub(facing.0));
    if check_side(position.offset(-32768), attack.offset(-32768)) {
        BACK
    } else if check_side(position.offset(-16384), attack.offset(-16384)) {
        SIDE | RIGHT
    } else if check_side(position.offset(16384), attack.offset(16384)) {
        SIDE | LEFT
    } else {
        FRONT
    }
}
fn source_heading(target: Position, source: Position, facing: Angle) -> Angle {
    Angle(target.heading(source).0.wrapping_sub(facing.0))
}
