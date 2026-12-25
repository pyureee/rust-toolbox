//! Original event-rule XML and deterministic notification evaluation.
use crate::{
    catalog::Catalog,
    combat::Meter,
    entity::{EntityId, Kind},
    presentation,
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Trigger {
    Added,
    Removed,
    MissingDuringFight,
    Ending,
    Cooldown,
    Afk,
}
impl Trigger {
    /// Warns because time passed, not because something just happened.
    pub fn is_timed(&self) -> bool {
        matches!(self, Self::MissingDuringFight | Self::Ending)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Target {
    SelfPlayer,
    Party,
    Boss,
    PartySelfExcluded,
    MyBoss,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Sound {
    Speech {
        text: String,
        gender: String,
        age: String,
        culture: String,
        position: usize,
        volume: u16,
        rate: i32,
    },
    Music {
        file: String,
        volume: u16,
        duration: u64,
    },
    Beeps(Vec<(u32, u32)>),
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Notify {
    pub title: String,
    pub body: String,
    pub duration: u64,
    pub sound: Option<Sound>,
    pub icon: String,
    pub priority: i32,
    /// What a whisper says. Not part of the alert file.
    #[serde(skip)]
    pub whisper: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Rule {
    pub active: bool,
    pub ingame: bool,
    pub priority: i32,
    pub out_of_combat: bool,
    pub ignore_classes: Vec<String>,
    pub blacklist: Vec<(u32, i64)>,
    pub ids: BTreeMap<u32, i32>,
    pub types: Vec<String>,
    pub target: Target,
    pub trigger: Trigger,
    pub remaining: u64,
    pub rewarn: u64,
    pub skill: u32,
    pub only_reset: bool,
    pub actions: Vec<Notify>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Rules {
    pub rules: Vec<Rule>,
}
fn attr<'a, 'b>(node: roxmltree::Node<'a, 'b>, key: &str, default: &'a str) -> String {
    node.attribute(key).unwrap_or(default).to_owned()
}
fn boolean(node: roxmltree::Node<'_, '_>, key: &str, default: bool) -> bool {
    node.attribute(key)
        .map(|text| text.eq_ignore_ascii_case("true"))
        .unwrap_or(default)
}
fn blacklist(node: roxmltree::Node<'_, '_>) -> Vec<(u32, i64)> {
    node.children()
        .find(|node| node.has_tag_name("area_boss_blacklist"))
        .into_iter()
        .flat_map(|node| {
            node.children()
                .filter(|node| node.has_tag_name("blacklist"))
        })
        .filter_map(|node| {
            Some((
                node.attribute("area_id")?.parse().ok()?,
                node.attribute("boss_id").unwrap_or("-1").parse().ok()?,
            ))
        })
        .collect()
}
impl Rules {
    pub fn to_xml(&self) -> String {
        let escape = |text: &str| {
            text.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;")
        };
        let mut xml = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<events>\n");
        for rule in &self.rules {
            let tag = match rule.trigger {
                Trigger::Afk => "common_afk",
                Trigger::Cooldown => "cooldown",
                _ => "abnormality",
            };
            let target = match rule.target {
                Target::SelfPlayer => "Self",
                Target::Party => "Party",
                Target::Boss => "Boss",
                Target::PartySelfExcluded => "PartySelfExcluded",
                Target::MyBoss => "MyBoss",
            };
            xml.push_str(&format!("<{tag} active=\"{}\" ingame=\"{}\" priority=\"{}\" out_of_combat=\"{}\" ignore_classes=\"{}\" target=\"{target}\" trigger=\"{:?}\" remaining_seconds_before_trigger=\"{}\" rewarn_timeout_seconds=\"{}\" skill_id=\"{}\" only_resetted=\"{}\">\n",rule.active,rule.ingame,rule.priority,rule.out_of_combat,escape(&rule.ignore_classes.join(",")),rule.trigger,rule.remaining,rule.rewarn,rule.skill,rule.only_reset));
            if !rule.blacklist.is_empty() {
                xml.push_str("<area_boss_blacklist>");
                for (area, boss) in &rule.blacklist {
                    xml.push_str(&format!(
                        "<blacklist area_id=\"{area}\" boss_id=\"{boss}\"/>"
                    ));
                }
                xml.push_str("</area_boss_blacklist>\n");
            }
            xml.push_str("<abnormalities>");
            for (id, stack) in &rule.ids {
                xml.push_str(&format!(
                    "<abnormality stack=\"{stack}\">{id}</abnormality>"
                ));
            }
            for name in &rule.types {
                xml.push_str(&format!("<abnormality>{}</abnormality>", escape(name)));
            }
            xml.push_str("</abnormalities>\n<actions>\n");
            for action in &rule.actions {
                xml.push_str("<notify>");
                if !action.title.is_empty() || !action.body.is_empty() {
                    xml.push_str(&format!(
                        "<balloon title_text=\"{}\" body_text=\"{}\" display_time=\"{}\"/>",
                        escape(&action.title),
                        escape(&action.body),
                        action.duration
                    ));
                }
                if let Some(sound) = &action.sound {
                    match sound{Sound::Speech{text,gender,age,culture,position,volume,rate}=>xml.push_str(&format!("<text_to_speech text=\"{}\" voice_gender=\"{}\" voice_age=\"{}\" culture=\"{}\" voice_position=\"{position}\" volume=\"{volume}\" rate=\"{rate}\"/>",escape(text),escape(gender),escape(age),escape(culture))),Sound::Music{file,volume,duration}=>xml.push_str(&format!("<music file=\"{}\" volume=\"{volume}\" duration=\"{duration}\"/>",escape(file))),Sound::Beeps(beeps)=>{xml.push_str("<beeps>");for(frequency,duration)in beeps{xml.push_str(&format!("<beep frequency=\"{frequency}\" duration=\"{duration}\"/>"));}xml.push_str("</beeps>");}}
                }
                xml.push_str("</notify>\n");
            }
            xml.push_str(&format!("</actions>\n</{tag}>\n"));
        }
        xml.push_str("</events>\n");
        xml
    }
    pub fn parse(text: &str) -> Result<Self> {
        let text = without_comments(text.trim_start_matches('\u{feff}'));
        let xml = roxmltree::Document::parse(&text).context("Invalid event-rule XML")?;
        let root = xml.root_element();
        anyhow::ensure!(root.has_tag_name("events"), "Expected events document");
        let mut rules = Vec::new();
        for node in root.children().filter(|node| {
            node.is_element()
                && matches!(
                    node.tag_name().name(),
                    "abnormality" | "cooldown" | "common_afk"
                )
        }) {
            let trigger = match node.tag_name().name() {
                "common_afk" => Trigger::Afk,
                "cooldown" => Trigger::Cooldown,
                _ => match attr(node, "trigger", "Added").to_ascii_lowercase().as_str() {
                    "removed" => Trigger::Removed,
                    "missingduringfight" => Trigger::MissingDuringFight,
                    "ending" => Trigger::Ending,
                    _ => Trigger::Added,
                },
            };
            let target = match attr(node, "target", "Self").to_ascii_lowercase().as_str() {
                "party" => Target::Party,
                "boss" => Target::Boss,
                "partyselfexcluded" => Target::PartySelfExcluded,
                "myboss" => Target::MyBoss,
                _ => Target::SelfPlayer,
            };
            let mut ids = BTreeMap::new();
            let mut types = Vec::new();
            if let Some(abnormalities) = node
                .children()
                .find(|node| node.has_tag_name("abnormalities"))
            {
                for item in abnormalities
                    .children()
                    .filter(|node| node.has_tag_name("abnormality"))
                {
                    let text = item.text().unwrap_or("").trim();
                    if let Ok(id) = text.parse() {
                        ids.insert(id, attr(item, "stack", "0").parse()?);
                    } else {
                        types.push(text.into());
                    }
                }
            }
            let mut actions = Vec::new();
            if let Some(container) = node.children().find(|node| node.has_tag_name("actions")) {
                for notify in container
                    .children()
                    .filter(|node| node.has_tag_name("notify"))
                {
                    let balloon = notify.children().find(|node| node.has_tag_name("balloon"));
                    let mut sound = None;
                    for item in notify.children().filter(|node| node.is_element()) {
                        let next = match item.tag_name().name() {
                            "text_to_speech" => Some(Sound::Speech {
                                text: attr(item, "text", ""),
                                gender: attr(item, "voice_gender", "Female"),
                                age: attr(item, "voice_age", "Adult"),
                                culture: attr(item, "culture", "en-US"),
                                position: attr(item, "voice_position", "0").parse()?,
                                volume: attr(item, "volume", "30").parse()?,
                                rate: attr(item, "rate", "0").parse()?,
                            }),
                            "music" => Some(Sound::Music {
                                file: attr(item, "file", ""),
                                volume: attr(item, "volume", "100").parse()?,
                                duration: attr(item, "duration", "0").parse()?,
                            }),
                            "beeps" => Some(Sound::Beeps(
                                item.children()
                                    .filter(|node| node.is_element())
                                    .map(|node| {
                                        Ok((
                                            attr(node, "frequency", "440").parse()?,
                                            attr(node, "duration", "100").parse()?,
                                        ))
                                    })
                                    .collect::<Result<_>>()?,
                            )),
                            _ => None,
                        };
                        if let Some(next) = next {
                            anyhow::ensure!(
                                sound.is_none(),
                                "Only one sound type is allowed per notification"
                            );
                            sound = Some(next);
                        }
                    }
                    actions.push(Notify {
                        title: balloon
                            .map(|node| attr(node, "title_text", ""))
                            .unwrap_or_default(),
                        body: balloon
                            .map(|node| attr(node, "body_text", ""))
                            .unwrap_or_default(),
                        duration: balloon
                            .map(|node| attr(node, "display_time", "3000").parse())
                            .transpose()?
                            .unwrap_or(3000),
                        sound,
                        whisper: String::new(),
                        icon: String::new(),
                        priority: attr(node, "priority", root.attribute("priority").unwrap_or("5"))
                            .parse()?,
                    });
                }
            }
            let own_blacklist = blacklist(node);
            rules.push(Rule {
                active: boolean(node, "active", boolean(root, "active", true)),
                ingame: boolean(node, "ingame", true),
                priority: attr(node, "priority", root.attribute("priority").unwrap_or("5"))
                    .parse()?,
                out_of_combat: boolean(node, "out_of_combat", false),
                ignore_classes: attr(node, "ignore_classes", "")
                    .split(',')
                    .filter(|value| !value.trim().is_empty())
                    .map(|value| value.trim().into())
                    .collect(),
                blacklist: if own_blacklist.is_empty() {
                    blacklist(root)
                } else {
                    own_blacklist
                },
                ids,
                types,
                target,
                trigger,
                remaining: attr(node, "remaining_seconds_before_trigger", "0").parse()?,
                rewarn: attr(node, "rewarn_timeout_seconds", "0").parse()?,
                skill: attr(node, "skill_id", "0").parse()?,
                only_reset: boolean(node, "only_resetted", true),
                actions,
            });
        }
        Ok(Self { rules })
    }
}
/// How the title of a whisper starts. The sender's name follows.
pub const WHISPER: &str = "Whisper: ";
#[derive(Clone, Debug)]
pub enum Signal {
    Abnormal {
        target: EntityId,
        id: u32,
        stack: i32,
        added: bool,
    },
    Cooldown {
        skill: u32,
        reset: bool,
    },
    Afk {
        title: String,
        body: String,
    },
    SpawnUser {
        id: EntityId,
    },
    ResetChecks,
}
pub struct Evaluator {
    pub rules: Rules,
    next: BTreeMap<(usize, u64), i64>,
}
impl Evaluator {
    pub fn new(rules: Rules) -> Self {
        Self {
            rules,
            next: BTreeMap::new(),
        }
    }
    pub fn evaluate(
        &mut self,
        meter: &Meter,
        catalog: &Catalog,
        signals: &[Signal],
        now: i64,
        focused: bool,
        disable_party: bool,
    ) -> Vec<Notify> {
        self.evaluate_with_options(meter, catalog, signals, now, focused, disable_party, false)
    }
    pub fn evaluate_with_options(
        &mut self,
        meter: &Meter,
        catalog: &Catalog,
        signals: &[Signal],
        now: i64,
        focused: bool,
        disable_party: bool,
        show_afk_events_ingame: bool,
    ) -> Vec<Notify> {
        let Some(me) = meter.me.and_then(|id| meter.entities.get(id)) else {
            return Vec::new();
        };
        if signals
            .iter()
            .any(|signal| matches!(signal, Signal::ResetChecks))
        {
            self.next.clear();
        }
        let class = match me.kind {
            Kind::Player { class, .. } => class,
            _ => 0,
        };
        if meter.deaths.get(&me.id).is_some_and(|timeline| {
            !timeline.ended()
                || timeline
                    .last_end()
                    .is_some_and(|end| end >= now - 40_000_000)
        }) {
            return Vec::new();
        }
        let bosses: Vec<_> = meter
            .entities
            .all()
            .filter(|entity| {
                entity.is_boss() && entity.alive && entity.hp > 0 && entity.hp < entity.max_hp
            })
            .collect();
        if bosses.is_empty() {
            self.next.clear();
        } else {
            for signal in signals {
                if let Signal::SpawnUser { id } = signal {
                    for index in 0..self.rules.rules.len() {
                        self.next.insert((index, *id), now + 5 * 10_000_000);
                    }
                }
            }
        }
        let mut result = Vec::new();
        for (index, rule) in self.rules.rules.iter().enumerate() {
            if !rule.active
                || rule
                    .ignore_classes
                    .iter()
                    .any(|value| value == presentation::class_name(class))
            {
                continue;
            }
            if rule.trigger != Trigger::Afk && rule.ingame != focused {
                continue;
            }
            // These would nag in town, so they never run outside a fight, whatever the rule says.
            if rule.trigger.is_timed() && (bosses.is_empty() || meter.in_combat == Some(false)) {
                self.next.retain(|(rule, _), _| *rule != index);
                continue;
            }
            if !rule.out_of_combat
                && rule.trigger != Trigger::Afk
                && rule.trigger != Trigger::Cooldown
                && bosses.is_empty()
            {
                continue;
            }
            if bosses.iter().any(|entity| match entity.kind {
                Kind::Npc { zone, template, .. } => rule
                    .blacklist
                    .iter()
                    .any(|(area, boss)| *area == zone && (*boss < 0 || *boss as u32 == template)),
                _ => false,
            }) {
                continue;
            }
            let target_matches = |target: u64| match rule.target {
                Target::SelfPlayer => target == me.id,
                Target::Boss => bosses.iter().any(|entity| entity.id == target),
                Target::MyBoss => {
                    bosses.iter().any(|entity| entity.id == target)
                        && meter
                            .hits
                            .iter()
                            .any(|hit| hit.source == me.id && hit.target == target)
                }
                Target::Party => {
                    !disable_party
                        && meter
                            .entities
                            .get(target)
                            .is_some_and(|entity| entity.is_party())
                }
                Target::PartySelfExcluded => {
                    !disable_party
                        && target != me.id
                        && meter
                            .entities
                            .get(target)
                            .is_some_and(|entity| entity.is_party())
                }
            };
            let mut emit = |target: u64,
                            id: u32,
                            stack: i32,
                            title: &str,
                            body: &str,
                            time_left: Option<i64>| {
                let data = catalog.hotdots.get(id);
                let use_type_fallback = id == 0 && !rule.types.is_empty();
                let ab_name = if use_type_fallback {
                    if rule
                        .types
                        .iter()
                        .any(|kind| matches!(kind.as_str(), "CrystalBind" | "CCrystalBind"))
                    {
                        "CrystalBind missing".to_owned()
                    } else {
                        rule.types.join(", ")
                    }
                } else {
                    data.name.to_string()
                };
                let player = if matches!(rule.target, Target::Party | Target::PartySelfExcluded) {
                    meter.entities.get(target).unwrap_or(me)
                } else {
                    me
                };
                let hp = meter
                    .entities
                    .get(target)
                    .filter(|entity| entity.max_hp > 0)
                    .map_or(0, |entity| entity.hp * 100 / entity.max_hp);
                let next_hp = if hp <= 10 { 0 } else { hp - 10 };
                let balloon_time_left = match time_left {
                    Some(ticks) if ticks > 0 && ticks < i64::MAX => {
                        let total = ticks / 10_000_000;
                        format!(
                            "{:02}:{:02}:{:02}",
                            total / 3600,
                            (total / 60) % 60,
                            total % 60
                        )
                    }
                    _ => "0".to_owned(),
                };
                let speech_time_left = match time_left {
                    Some(ticks) if ticks > 0 && ticks < i64::MAX => {
                        (ticks / 10_000_000).to_string()
                    }
                    _ => "0".to_owned(),
                };
                let skill_info = catalog.skill_for_template(me.template, id);
                let icon = if rule.trigger == Trigger::Cooldown {
                    skill_info
                        .as_ref()
                        .map(|skill| skill.icon.to_string())
                        .unwrap_or_default()
                } else if use_type_fallback {
                    "icon_items.q_closedspace_stone_05_tex".to_owned()
                } else {
                    data.effect_icon.to_string()
                };
                for action in &rule.actions {
                    let mut action = action.clone();
                    action.priority = rule.priority;
                    action.icon = icon.clone();
                    if rule.trigger == Trigger::Afk && title.starts_with(WHISPER) {
                        action.whisper = body.to_owned();
                    }
                    let replace = |mut text: String, time_text: &str| {
                        for (key, value) in [
                            ("abnormality_name", ab_name.clone()),
                            ("player_name", player.name.clone()),
                            ("stack", stack.to_string()),
                            ("boss_hp", hp.to_string()),
                            ("next_hp", next_hp.to_string()),
                            ("time_left", time_text.to_owned()),
                            ("skill_id", id.to_string()),
                            (
                                "skill_name",
                                skill_info
                                    .as_ref()
                                    .map(|skill| skill.name.to_string())
                                    .unwrap_or_else(|| id.to_string()),
                            ),
                            ("afk_title", title.into()),
                            ("afk_body", body.into()),
                        ] {
                            text = text.replace(&format!("{{{key}}}"), &value);
                        }
                        text
                    };
                    action.title = replace(action.title, &balloon_time_left);
                    action.body = replace(action.body, &balloon_time_left);
                    if let Some(Sound::Speech { text, .. }) = &mut action.sound {
                        *text = replace(text.clone(), &speech_time_left);
                    }
                    result.push(action);
                }
            };
            match rule.trigger {
                Trigger::Added | Trigger::Removed => {
                    for signal in signals {
                        if let Signal::Abnormal {
                            target,
                            id,
                            stack,
                            added,
                        } = signal
                        {
                            if (*added == (rule.trigger == Trigger::Added))
                                && target_matches(*target)
                                && rule.ids.get(id).is_some_and(|minimum| *minimum <= *stack)
                            {
                                emit(*target, *id, *stack, "", "", None);
                            }
                        }
                    }
                }
                Trigger::Cooldown => {
                    for signal in signals {
                        if let Signal::Cooldown { skill, reset } = signal {
                            if (rule.skill == 0 || rule.skill == *skill)
                                && (!rule.only_reset || *reset)
                            {
                                emit(me.id, *skill, 0, "", "", None);
                            }
                        }
                    }
                }
                Trigger::Afk => {
                    for signal in signals {
                        if let Signal::Afk { title, body } = signal {
                            if show_afk_events_ingame || !focused {
                                emit(me.id, 0, 0, title, body, None);
                            }
                        }
                    }
                }
                Trigger::MissingDuringFight | Trigger::Ending => {
                    let threshold = (rule.remaining as i64).saturating_mul(10_000_000);
                    for target in meter
                        .entities
                        .all()
                        .filter(|entity| target_matches(entity.id))
                    {
                        let is_party = matches!(rule.target, Target::Party | Target::PartySelfExcluded);
                        // Out of sight, or an id from before: nobody knows which buffs they have.
                        if is_party && target.id != me.id && !target.alive {
                            continue;
                        }
                        if is_party && meter
                            .deaths
                            .get(&target.id)
                            .is_some_and(|timeline| {
                                !timeline.ended()
                                    || timeline
                                        .last_end()
                                        .is_some_and(|end| end >= now - 40_000_000)
                            })
                        {
                            continue;
                        }
                        let mut satisfied = false;
                        let mut max_rem: Option<i64> = None;
                        let mut max_stack = 0i32;
                        for (id, minimum) in &rule.ids {
                            if let Some(buff) = meter
                                .active_buff(target.id, *id)
                                .filter(|buff| buff.stack >= *minimum)
                            {
                                let rem = buff.expires.map_or(i64::MAX, |end| end - now);
                                if rem >= threshold {
                                    satisfied = true;
                                    break;
                                }
                                max_rem = Some(max_rem.map_or(rem, |prev| prev.max(rem)));
                                if *minimum > 0 {
                                    max_stack = max_stack.max(buff.stack);
                                }
                            }
                        }
                        if !satisfied {
                            // The same buff under an id that the rule does not know.
                            let others = rule.ids.keys().flat_map(|id| crate::same_buff::others(*id));
                            for id in others.filter(|id| !rule.ids.contains_key(id)) {
                                let Some(buff) = meter.active_buff(target.id, id) else {
                                    continue;
                                };
                                let rem = buff.expires.map_or(i64::MAX, |end| end - now);
                                if rem >= threshold {
                                    satisfied = true;
                                    break;
                                }
                                max_rem = Some(max_rem.map_or(rem, |prev| prev.max(rem)));
                            }
                        }
                        if !satisfied {
                            for type_name in &rule.types {
                                let effect_kind = crate::effect_types::effect_type(type_name);
                                if effect_kind == 0 {
                                    continue;
                                }
                                let type_max = meter
                                    .active_buffs(target.id)
                                    .filter(|(ab_id, _)| {
                                        catalog
                                            .hotdots
                                            .get(*ab_id)
                                            .effects
                                            .iter()
                                            .any(|effect| effect.kind == effect_kind)
                                    })
                                    .map(|(_, buff)| buff.expires.map_or(i64::MAX, |end| end - now))
                                    .max();
                                if let Some(rem) = type_max {
                                    if rem >= threshold {
                                        satisfied = true;
                                        break;
                                    }
                                    max_rem = Some(max_rem.map_or(rem, |prev| prev.max(rem)));
                                }
                            }
                        }
                        if satisfied
                            || (rule.trigger == Trigger::Ending
                                && !max_rem.is_some_and(|rem| rem > 0))
                        {
                            continue;
                        }
                        let key = (index, target.id);
                        let due = self.next.entry(key).or_insert_with(|| {
                            now + if rule.rewarn <= 20 {
                                (rule.rewarn as i64) * 10_000_000
                            } else {
                                0
                            }
                        });
                        if now >= *due {
                            *due = now + (rule.rewarn.max(1) as i64) * 10_000_000;
                            let id = rule.ids.keys().next().copied().unwrap_or(0);
                            emit(target.id, id, max_stack, "", "", max_rem);
                            break;
                        }
                    }
                }
            }
        }
        result.sort_by_key(|action| std::cmp::Reverse(action.priority));
        result
    }
}
/// Rule files are edited by hand, and a "--" inside a comment is not valid XML.
/// Only the line breaks of comments are kept, so that errors name the right line.
fn without_comments(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<!--") {
        let Some(length) = rest[start + 4..].find("-->") else {
            break;
        };
        let end = start + 4 + length + 3;
        kept.push_str(&rest[..start]);
        kept.extend(rest[start..end].chars().filter(|c| *c == '\n'));
        rest = &rest[end..];
    }
    kept + rest
}
pub fn bounded_push(queue: &mut VecDeque<Signal>, signal: Signal) {
    if queue.len() >= 4096 {
        queue.pop_front();
    }
    queue.push_back(signal);
}
