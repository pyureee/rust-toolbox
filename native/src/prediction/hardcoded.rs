//! The source hardcoded class policies, separate from generic cast legality.
pub struct Context {
    pub job: u32,
    pub active_skill: u32,
    pub stamina: f64,
    pub warrior_buff: bool,
    pub notimeline: bool,
}
fn gunner_variant(id: u32) -> bool {
    id / 10000 == 5 && [1, 11, 21].contains(&(id % 100))
}
impl Context {
    pub fn animation_length(&self, skill: u32) -> Option<f64> {
        (self.job == 9 && skill / 10000 == 21).then_some(1950.0)
    }
    pub fn skill_delay(&self, skill: u32) -> u64 {
        if self.job == 9
            && skill / 10000 == 9
            && gunner_variant(self.active_skill)
            && self.stamina >= 230.0
        {
            120
        } else {
            0
        }
    }
    pub fn supported(&self, skill: u32) -> Option<bool> {
        match (self.job, skill / 10000) {
            (10, 17) | (8, 15) => Some(false),
            _ => None,
        }
    }
    pub fn retry_count(&self, skill: u32) -> i32 {
        let base = skill / 10000;
        let sub = skill % 100;
        match self.job {
            1 if [2, 29].contains(&base) => return 0,
            3 if base == 36 => return 0,
            0 if [29, 37].contains(&base) && self.warrior_buff => return 0,
            0 if base == 40 => return 20,
            11 if (base == 21 && [50, 51].contains(&sub)) || (base == 9 && sub == 31) => return 0,
            9 if gunner_variant(skill) => return 9,
            8 if base == 4 && sub == 61 => return 0,
            _ => {}
        }
        if self.notimeline {
            0
        } else {
            -1
        }
    }
    pub fn retry_delay(&self, skill: u32) -> u64 {
        if self.job == 9 && gunner_variant(skill) && self.stamina >= 230.0 {
            5
        } else {
            20
        }
    }
    pub fn allow_future_retry(&self, skill: u32) -> bool {
        self.job == 9 && gunner_variant(skill) && self.stamina >= 230.0
    }
    pub fn cast_override(&self) -> i32 {
        -1
    }
}
