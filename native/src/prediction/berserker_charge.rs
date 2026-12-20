//! One moving charge per character. The press, release and granted attack are
//! different protocol events, even when they share a skill family.
#[derive(Debug)]
pub(super) struct Charge {
    pub skill: u32,
    pub local: u32,
    previous_server: u32,
    pub server: Option<u32>,
    pub released: bool,
    predicted: Option<u32>,
    granted: Option<u32>,
    pub attack: Option<u32>,
    pub accepted: bool,
}

impl Charge {
    pub fn new(skill: u32, local: u32, previous_server: u32) -> Self {
        Self {
            skill,
            local,
            previous_server,
            server: None,
            released: false,
            predicted: None,
            granted: None,
            attack: None,
            accepted: false,
        }
    }

    pub fn owns(&self, action: u32) -> bool {
        self.attack.unwrap_or(self.local) == action
    }

    pub fn stage(&mut self, skill: u32, server: u32) {
        if server == self.previous_server {
            return;
        }
        if skill == self.skill {
            self.server.get_or_insert(server);
        } else if self.released
            && self.attack.is_some()
            && self.granted.or(self.predicted) == Some(skill)
        {
            self.accepted = true;
        }
    }

    pub fn matches(&self, skill: u32) -> bool {
        self.skill / 10000 == skill / 10000
    }

    // Only predict a release for an opening the server has already observed.
    // An ordinary full charge gets that evidence while the key is held.
    pub fn release(&mut self, variant: u32) -> bool {
        if self.released {
            return false;
        }
        self.released = true;
        if self.server.is_none() || self.granted.is_some() {
            return false;
        }
        self.predicted = Some(variant);
        true
    }

    pub fn grant(&mut self, skill: u32) -> bool {
        if self.accepted {
            return true;
        }
        let duplicate = self.predicted == Some(skill) || self.granted == Some(skill);
        self.granted = Some(skill);
        self.released = true;
        duplicate
    }

    pub fn allows(&self, skill: u32) -> bool {
        self.attack.is_none() && self.granted.or(self.predicted) == Some(skill)
    }

    pub fn unanswered(&self) -> bool {
        !self.accepted && !(self.granted.is_some() && self.attack.is_some())
    }

    pub fn rejected(&self) -> bool {
        !self.accepted && self.granted.is_none() && (self.server.is_none() || self.released)
    }
}
