use super::{cards::Switch, *};
use std::collections::HashMap;
use toolbox_native::fps::menu::{class_hidden, Action, Game, Names};

pub(super) const SEARCH: &str = "fps.search";
const PLAYER: &str = "fps.player";
const EFFECT: &str = "fps.effect";
const PROJECTILE: &str = "fps.projectile";
pub(super) const BOXES: [&str; 4] = [SEARCH, PLAYER, EFFECT, PROJECTILE];
const EFFECTS: &str = "AbnormalitiesBlacklist";
const PROJECTILES: &str = "ProjectilesBlacklist";
/// How many search results are drawn before "Show more".
const PAGE: usize = 60;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum Tab {
    #[default]
    Main,
    Players,
    Skills,
    Monsters,
    Effects,
    Links,
    Chat,
}
impl Tab {
    const ALL: [(Self, &'static str); 7] = [
        (Self::Main, "Main"),
        (Self::Players, "Players"),
        (Self::Skills, "Skills"),
        (Self::Monsters, "Monsters & NPCs"),
        (Self::Effects, "Buffs & Projectiles"),
        (Self::Links, "Quick Links"),
        (Self::Chat, "Chat Commands"),
    ];
}

const MODES: [&str; 4] = [
    "Show everything.",
    "Hide other players' hits and projectiles.",
    "Also hide their skills, buffs and debuffs.",
    "Hide every other player.",
];

const HITS: &[Switch] = &[
    ("Hit_Other", "Hide Other Players' Hits", "Hit effects from other players."),
    ("Hit_Me", "Hide My Hits", "Hit effects from your own skills."),
    ("Hit_Damage", "Hide My Damage Numbers", "The damage and healing numbers you do or take."),
    ("Hit_All", "Hide All Hits", "Every hit and number. Replaces the other three."),
];
const CHARACTER: &[Switch] = &[
    ("HideHpNumbers", "Hide HP Numbers", "The numbers that pop up when your HP changes."),
    ("HideMpNumbers", "Hide MP Numbers", "The numbers that pop up when your MP changes."),
    ("HideMySummons", "Hide My Summons", "The creatures you summon."),
    ("HideMyServants", "Hide My Pet", "Your pet still works. You just don't see it."),
    ("HideOwnBlacklistedAbns", "Hide Blur & Dizzy Effects", "Effects that blur or shake your screen."),
];
const AUTOMATIC: &[Switch] = &[
    ("RaidAutoChange", "Mode 2 in Raids", "Switches to mode 2 in a raid, then back when you leave."),
    ("GuardianAutoChange", "Mode 2 in Guardian Missions", "Switches to mode 2 during the mission, then back."),
];
const MORE: &[Switch] = &[
    ("HideFireworks", "Hide Fireworks", "Fireworks near you."),
    ("HideBlacklistedDrop", "Hide Motes & Listed Drops", "Only the ones dropped by other players."),
    ("PvpTraps", "Always Show Traps", "Traps stay visible even when projectiles are hidden."),
    ("StreamMode", "Stream Mode", "Fps Utils stops writing messages in your game chat."),
];
const PLAYERS: &[Switch] = &[
    ("OnlyParty", "Show Only My Party", "Hides everyone who is not in your party."),
    ("ShowStyle", "Hide Outfits & Mounts", "Other players wear plain gear and ride a plain mount."),
    ("Hideguildlogos", "Hide Guild Logos", "The logos on other players."),
    ("MuteOthersVoice", "Mute Their Voices", "The shouts other players make."),
    ("HideOthersSummons", "Hide Their Summons", "The creatures other players summon."),
    ("HideOthersServants", "Hide Their Pets", "Your own pet stays visible."),
    ("HideServantBalloons", "Hide Pet Pop-ups", "The speech bubbles over pets."),
];
const SKILLS: &[Switch] = &[(
    "HideBlacklistedSkills",
    "Hide Chosen Skills",
    "Hides the skills you pick below when other players use them.",
)];
const MONSTERS: &[Switch] = &[
    ("HideMonsterDeathAnimation", "Skip Death Animations", "Monsters disappear as soon as they die."),
    ("ActionScripts", "Skip Camera Zoom-ins", "The camera no longer zooms in on a boss or NPC."),
    ("HideBlacklistedNpcs", "Hide Chosen Monsters & NPCs", "Hides the ones you pick below."),
];
const BUFFS: &[Switch] = &[
    ("HideAllAbnormalities", "Hide All", "Every buff and debuff effect on other players."),
    ("HideBlacklistedAbnormalities", "Hide Chosen", "Your list below, plus a ready-made list of heavy effects."),
];
const SHOTS: &[Switch] = &[
    ("HideAllProjectiles", "Hide All", "Every projectile from other players."),
    ("HideBlacklistedProjectiles", "Hide Chosen", "The ones on your list below, from anyone."),
];
pub(super) const SWITCHES: [&[Switch]; 9] =
    [HITS, CHARACTER, AUTOMATIC, MORE, PLAYERS, SKILLS, MONSTERS, BUFFS, SHOTS];

const ROLES: [(&str, &str); 4] =
    [("tank", "Tanks"), ("healer", "Healers"), ("dps", "All DPS"), ("ranged", "Ranged DPS")];
/// The order of the in-game menu.
const CLASSES: [&str; 13] = [
    "lancer", "brawler", "priest", "mystic", "warrior", "slayer", "berserker", "ninja", "valkyrie",
    "reaper", "sorcerer", "archer", "gunner",
];

type Link = (&'static str, &'static str);
const LINKS: [(&str, &str, &[Link]); 3] = [
    (
        "Open a Window",
        "Opens it anywhere, without looking for the NPC.",
        &[
            ("parcel", "Mail"),
            ("broker", "Broker"),
            ("talents", "Talents"),
            ("dressingroom", "Dressing Room"),
            ("hatrestyle", "Hat Style"),
        ],
    ),
    (
        "Party",
        "These work right away.",
        &[("reset", "Reset Dungeons"), ("drop", "Leave Party"), ("disband", "Disband Party")],
    ),
    (
        "Leave the Game",
        "Instant Exit closes the game right away.",
        &[("lobby", "Character Selection"), ("instantexit", "Instant Exit")],
    ),
];

const COMMANDS: &[(&str, &str)] = &[
    ("fps", "Open this menu over the game"),
    ("fps old", "Open the old menu that TERA draws"),
    ("fps mode 2", "Change the mode: 0, 1, 2 or 3"),
    ("fps hide Name", "Hide a player, class or role"),
    ("fps show Name", "Show them again"),
    ("fps list", "See who is hidden"),
    ("fps party", "Show only my party"),
    ("fps raid", "Mode 2 in raids"),
    ("fps guardian", "Mode 2 in guardian missions"),
    ("fps hit me", "Hide hits: me, other, damage or all"),
    ("fps sums me", "Hide summons: me or other"),
    ("fps pet me", "Hide pets: me or other"),
    ("fps petspopup", "Hide pet pop-ups"),
    ("fps style", "Hide outfits & mounts"),
    ("fps guildlogo", "Hide guild logos"),
    ("fps muteothers", "Mute other players' voices"),
    ("fps skill blacklist", "Hide chosen skills"),
    ("fps npc", "Hide chosen monsters & NPCs"),
    ("fps npc hide 9 1000", "Choose a monster or NPC by its numbers"),
    ("fps gui npcsearch Name", "Find a monster or NPC in the game menu"),
    ("fps npczoom", "Skip camera zoom-ins"),
    ("fps monsterdeathani", "Skip death animations"),
    ("fps abn all", "Hide buffs & debuffs: all, or blacklist for your list"),
    ("fps proj all", "Hide projectiles: all, or blacklist for your list"),
    ("fps pvptraps", "Always show traps"),
    ("fps dropitem", "Hide motes & listed drops"),
    ("fps dropitem hide 8000", "Add or remove a drop by its item number"),
    ("fps screenabns", "Hide blur & dizzy effects"),
    ("fps screenabns hide 4850", "Add or remove one of those effects"),
    ("fps hpnumbers", "Hide HP numbers"),
    ("fps mpnumbers", "Hide MP numbers"),
    ("fps firework", "Hide fireworks"),
    ("fps stream", "Stream mode"),
    ("fps quicklink broker", "Use a quick link from chat"),
];

/// What a button on the page does.
#[derive(Clone)]
enum Press {
    Save(Action),
    Tab(Tab),
    /// A place in `CLASSES`.
    Class(usize),
    Letter(char),
    More,
    Game(u64),
    /// Runs in the chosen game.
    Run(&'static str, &'static str),
}

#[derive(Default)]
pub(super) struct Page {
    tab: Tab,
    class: usize,
    names: Names,
    names_error: Option<String>,
    /// (zone, number) to its place in `names.npcs`.
    npc_index: HashMap<(u32, u32), usize>,
    search: String,
    letter: Option<char>,
    found: Vec<usize>,
    shown: usize,
    games: Vec<Game>,
    game: Option<u64>,
    /// The preview shows made-up games.
    #[cfg(feature = "ui-verify")]
    preview: bool,
}
impl Page {
    pub(super) fn load(names: anyhow::Result<Names>) -> Self {
        let (names, names_error) = match names {
            Ok(names) => (names, None),
            Err(error) => (Names::default(), Some(format!("{error:#}"))),
        };
        let npc_index = names
            .npcs
            .iter()
            .enumerate()
            .filter_map(|(at, (zone, id, _))| Some((npc_key(zone, id)?, at)))
            .collect();
        Self { names, names_error, npc_index, ..Self::default() }
    }
    fn find(&mut self) {
        let search = self.search.trim().to_lowercase();
        self.shown = PAGE;
        self.found = self
            .names
            .npcs
            .iter()
            .enumerate()
            .filter(|(_, (_, _, name))| match self.letter {
                Some(letter) => name.starts_with(letter),
                None => !search.is_empty() && name.to_lowercase().contains(&search),
            })
            .map(|(at, _)| at)
            .collect();
    }
    fn npc_name(&self, zone: &str, template: &str) -> &str {
        npc_key(zone, template)
            .and_then(|key| self.npc_index.get(&key))
            .map_or("Unknown", |at| &self.names.npcs[*at].2)
    }
    /// The game that live buttons use: the chosen one, or else the first.
    fn game(&self) -> Option<&Game> {
        let mut playing = self.games.iter().filter(|game| game.in_game);
        playing.clone().find(|game| Some(game.id) == self.game).or_else(|| playing.next())
    }
}

pub(super) fn title(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map(|first| first.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default()
}
fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        // 9.0 is the same number as 9.
        _ => value.as_f64().map_or_else(|| value.to_string(), |number| number.to_string()),
    }
}
fn npc_key(zone: &str, id: &str) -> Option<(u32, u32)> {
    Some((zone.parse().ok()?, id.parse().ok()?))
}
/// A saved number. Ones added in chat are stored with decimals.
fn number(value: &Value) -> Option<u32> {
    value.as_f64().filter(|n| (0.0..=f64::from(u32::MAX)).contains(n)).map(|n| n as u32)
}
fn list<'a>(data: &'a Value, key: &str) -> &'a [Value] {
    data[key].as_array().map(Vec::as_slice).unwrap_or(&[])
}

pub(super) fn is_box(module: &str, key: &str) -> bool {
    module == "fps-utils" && BOXES.contains(&key)
}
pub(super) fn switch(key: &str) -> Option<Action> {
    SWITCHES.into_iter().flatten().find(|(name, ..)| *name == key).map(|(name, ..)| Action::Toggle(name))
}
fn locked(data: &Value, key: &str) -> bool {
    match key {
        "Hit_Other" | "Hit_Me" | "Hit_Damage" => data["Hit_All"] == true,
        "OnlyParty" => mode(data) == 3,
        _ => false,
    }
}
fn mode(data: &Value) -> u64 {
    data["Mode"].as_f64().unwrap_or(0.) as u64
}
/// What typing into a box saves. Searching saves nothing.
pub(super) fn validate(key: &str, raw: &str) -> Result<Option<Action>, String> {
    let raw = raw.trim();
    let number = |list| {
        raw.parse()
            .ok()
            .filter(|id| *id != 0)
            .map(|id| Some(Action::Listed { list, id, add: true }))
            .ok_or_else(|| "Type only the number, like 47660800.".to_owned())
    };
    match key {
        PLAYER if raw.contains(char::is_whitespace) => Err("Type one player name.".into()),
        PLAYER => Ok(Some(Action::Player { name: raw.into(), hide: true })),
        EFFECT => number(EFFECTS),
        PROJECTILE => number(PROJECTILES),
        _ => Ok(None),
    }
}

impl SettingsWindow {
    #[cfg(feature = "ui-verify")]
    pub(crate) fn preview_fps(&mut self, page: &str, cx: &mut Context<Self>) {
        let (tab, state) = page.split_once('+').unwrap_or((page, ""));
        self.fps.tab = Tab::ALL
            .into_iter()
            .map(|(tab, _)| tab)
            .find(|entry| format!("{entry:?}").eq_ignore_ascii_case(tab))
            .expect("Unknown Fps Utils tab");
        if state.contains("game") {
            let game = |id, character: &str| Game {
                id,
                in_game: true,
                character: character.into(),
                players: ["Ann", "Bob", "Tankyboi"].map(String::from).to_vec(),
                effect_log: true,
                projectile_log: false,
            };
            self.fps.games = vec![game(1, "Mie"), game(2, "Second")];
            self.fps.preview = true;
        }
        if state.contains("search") {
            self.fps.search = "goblin".into();
            self.fps.find();
        }
        if state.contains("error") {
            self.error = Some((EFFECT.into(), validate(EFFECT, "stun").unwrap_err()));
            self.input.update(cx, |input, cx| input.set_text("stun".into(), cx));
            self.editing = Some(EFFECT.into());
        }
        cx.notify();
    }
    pub(super) fn fps_refresh(&mut self, cx: &mut Context<Self>) {
        if self.id != "fps-utils" {
            return;
        }
        #[cfg(feature = "ui-verify")]
        if self.fps.preview {
            return;
        }
        let games = self.controller.lock().map(|c| c.fps_games()).unwrap_or_default();
        if games != self.fps.games {
            self.fps.games = games;
            cx.notify();
        }
    }
    /// Quick links and the player list follow this game.
    pub(crate) fn use_fps_game(&mut self, game: u64, cx: &mut Context<Self>) {
        self.fps.game = Some(game);
        cx.notify();
    }
    pub(super) fn fps_search(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.fps.search != text {
            self.fps.search = text.into();
            self.fps.letter = None;
            self.fps.find();
            cx.notify();
        }
    }
    fn fps_save(&mut self, key: &str, action: &Action, label: &str, cx: &mut Context<Self>) -> bool {
        let Some(data) = self.save(key, label, |c| c.fps_action(action), cx) else {
            return false;
        };
        self.data = data;
        true
    }
    pub(super) fn fps_commit(&mut self, key: &str, raw: &str, cx: &mut Context<Self>) -> bool {
        if raw.trim().is_empty() {
            return true;
        }
        match validate(key, raw) {
            Ok(None) => true,
            Ok(Some(action)) => self.fps_save(key, &action, raw.trim(), cx),
            Err(message) => self.refuse(key, message, cx),
        }
    }
    fn fps_press(&mut self, key: &str, label: &str, press: &Press, cx: &mut Context<Self>) {
        match press {
            Press::Save(action) => {
                self.fps_save(key, action, label, cx);
            }
            Press::Tab(tab) => {
                self.fps.tab = *tab;
                self.scroll.set_offset(gpui::point(px(0.), px(0.)));
            }
            Press::Class(class) => self.fps.class = *class,
            Press::Letter(letter) => {
                self.fps.letter = Some(*letter);
                self.fps.search.clear();
                self.fps.find();
            }
            Press::More => self.fps.shown += PAGE,
            Press::Game(id) => self.fps.game = Some(*id),
            Press::Run(command, arg) => {
                let Some(game) = self.fps.game().map(|game| game.id) else { return };
                let result = self.controller.lock().unwrap().fps_command(game, &[*command, *arg]);
                match result {
                    Ok(()) => self.error = None,
                    Err(error) => self.error = Some((key.into(), format!("{error:#}."))),
                }
            }
        }
    }

    /// A button that stays lit while what it hides or shows is on.
    fn fps_button(
        &self,
        key: String,
        label: impl Into<String>,
        on: bool,
        locked: bool,
        press: Press,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let label = label.into();
        let (at, name) = (key.clone(), label.clone());
        self.push_button(
            key,
            label,
            on,
            locked,
            move |view, cx| view.fps_press(&at, &name, &press, cx),
            cx,
        )
    }
    pub(super) fn fps_small(&self, text: impl Into<SharedString>) -> gpui::Div {
        div().small(self.colors).text_color(rgb(self.colors.muted)).child(text.into())
    }
    pub(super) fn fps_card(&self, title: &'static str, tip: &'static str) -> gpui::Div {
        self.pot_card(false).gap(px(10.)).py(px(12.)).child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().text_size(px(self.colors.pick(16., 17.))).font_weight(FontWeight::SEMIBOLD).child(title))
                .when(!tip.is_empty(), |head| head.child(self.fps_small(tip))),
        )
    }
    pub(super) fn fps_switches(&self, switches: &'static [Switch], cx: &mut Context<Self>) -> gpui::Div {
        let mut rows = div().flex().flex_col().gap(px(10.));
        for pair in switches.chunks(2) {
            let mut row = div().flex().gap(px(28.));
            for &(key, title, tip) in pair {
                let locked = locked(&self.data, key);
                row = row.child(
                    div()
                        .flex_1()
                        .flex_basis(px(0.))
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(1.))
                                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
                                .child(self.fps_small(tip)),
                        )
                        .children(self.switch(key, self.data[key] == true, locked, cx)),
                );
            }
            if pair.len() == 1 && switches.len() > 1 {
                row = row.child(div().flex_1().flex_basis(px(0.)));
            }
            rows = rows.child(row);
        }
        rows
    }
    fn fps_box(&self, key: &'static str, hint: &'static str, cx: &mut Context<Self>) -> gpui::AnyElement {
        let text = if key == SEARCH { self.fps.search.clone() } else { String::new() };
        self.pot_box(key.into(), text, hint, 240., false, cx)
    }
    pub(super) fn fps_wrap(&self) -> gpui::Div {
        div().flex().flex_wrap().gap(px(7.))
    }
    /// Saved entries. Clicking one takes it off the list.
    fn fps_saved(&self, empty: &'static str, entries: Vec<(String, Action)>, cx: &mut Context<Self>) -> gpui::AnyElement {
        if entries.is_empty() {
            return self.fps_small(empty).into_any_element();
        }
        let p = self.colors;
        let mut wrap = self.fps_wrap();
        for (at, (label, action)) in entries.into_iter().enumerate() {
            wrap = wrap.child(
                self.fps_button(format!("fps.saved.{at}"), label, true, false, Press::Save(action), cx)
                    .child(div().small(p).text_color(rgb(p.muted)).child("✕")),
            );
        }
        wrap.into_any_element()
    }

    fn fps_main(&self, cx: &mut Context<Self>) -> Vec<gpui::Div> {
        let p = self.colors;
        let current = mode(&self.data) as usize;
        let mut modes = div().flex().gap(px(9.));
        for (number, tip) in MODES.into_iter().enumerate() {
            let on = number == current;
            modes = modes.child(
                self.fps_button(
                    format!("fps.mode.{number}"),
                    format!("Mode {number}"),
                    on,
                    false,
                    Press::Save(Action::Mode(number as u8)),
                    cx,
                )
                .flex_1()
                .flex_basis(px(0.))
                .min_w_0()
                .h_auto()
                .min_h(px(74.))
                .py(px(9.))
                .flex_shrink(1.)
                .rounded(px(p.pick(8., 13.)))
                .flex_col()
                .items_start()
                .gap(px(3.))
                .child(
                    div()
                        .small(p)
                        .font_weight(FontWeight::NORMAL)
                        .text_color(rgb(if on { p.ink } else { p.muted }))
                        .child(tip),
                ),
            );
        }
        vec![
            self.fps_card("How Much to Hide", "A higher mode hides more, so the game runs smoother.").child(modes),
            self.fps_card("Hit Effects", "").child(self.fps_switches(HITS, cx)),
            self.fps_card("My Character", "").child(self.fps_switches(CHARACTER, cx)),
            self.fps_card("Change Mode for Me", "").child(self.fps_switches(AUTOMATIC, cx)),
            self.fps_card("More", "").child(self.fps_switches(MORE, cx)),
        ]
    }
    fn fps_players(&self, cx: &mut Context<Self>) -> Vec<gpui::Div> {
        let mut roles = self.fps_wrap();
        for (role, label) in ROLES {
            let hidden = class_hidden(&self.data, role);
            let press = Press::Save(Action::Role(role.into()));
            roles = roles.child(self.fps_button(format!("fps.role.{role}"), label, hidden, false, press, cx));
        }
        let mut classes = self.fps_wrap();
        for class in CLASSES {
            let hidden = class_hidden(&self.data, class);
            let press = Press::Save(Action::Class(class.into()));
            classes = classes.child(self.fps_button(format!("fps.class.{class}"), title(class), hidden, false, press, cx));
        }
        let hidden: Vec<_> = list(&self.data, "PlayersBlacklist").iter().map(text).collect();
        let saved = hidden
            .iter()
            .map(|name| (title(name), Action::Player { name: name.clone(), hide: false }))
            .collect();
        let near = match self.fps.game() {
            None => self.fps_small("Join the game to see who is near you.").into_any_element(),
            Some(game) if game.players.is_empty() => {
                self.fps_small("Nobody is near you right now.").into_any_element()
            }
            Some(game) => {
                let mut names = self.fps_wrap();
                for name in &game.players {
                    let is_hidden = hidden.contains(&name.to_lowercase());
                    let press = Press::Save(Action::Player { name: name.clone(), hide: !is_hidden });
                    names = names.child(self.fps_button(format!("fps.near.{name}"), name.clone(), is_hidden, false, press, cx));
                }
                names.into_any_element()
            }
        };
        vec![
            self.fps_card("Other Players", "").child(self.fps_switches(PLAYERS, cx)),
            self.fps_card("Hide by Class", "Click a role or class to hide its players. The lit ones are hidden.")
                .child(roles)
                .child(classes),
            self.fps_card("Hidden Players", "Click a name to show that player again.")
                .child(self.fps_saved("Nobody is hidden by name.", saved, cx))
                .child(self.fps_box(PLAYER, "Type a name to hide", cx))
                .children(self.pot_note(PLAYER, cx)),
            self.fps_card("Players Near You", "Click a name to hide or show that player. The lit ones are hidden.")
                .children(self.fps_games(cx))
                .child(near),
        ]
    }
    fn fps_skills(&self, cx: &mut Context<Self>) -> Vec<gpui::Div> {
        let class = CLASSES[self.fps.class];
        let mut classes = self.fps_wrap();
        for (at, name) in CLASSES.into_iter().enumerate() {
            classes = classes.child(self.fps_button(
                format!("fps.skills.{name}"),
                title(name),
                name == class,
                false,
                Press::Class(at),
                cx,
            ));
        }
        let chosen = self.data["ClassesData"]
            .as_object()
            .into_iter()
            .flatten()
            .find(|(_, data)| data["name"] == class)
            .map(|(_, data)| list(data, "CD_SkillsBlacklist"))
            .unwrap_or(&[]);
        let mut skills = self.fps_wrap();
        for (name, id) in self.fps.names.skills.iter().filter(|(name, _)| name == class).flat_map(|(_, list)| list) {
            let press = Press::Save(Action::Skill { class: class.into(), id: id.clone() });
            let on = chosen.iter().any(|entry| entry == id);
            skills = skills.child(self.fps_button(format!("fps.skill.{class}.{name}"), name.clone(), on, false, press, cx));
        }
        vec![
            self.fps_card("Other Players' Skills", "")
                .child(self.fps_switches(SKILLS, cx))
                .when(mode(&self.data) >= 2, |card| {
                    card.child(self.fps_small("You are in mode 2 or 3, which already hides all of their skills."))
                }),
            self.fps_card("Pick a Class", "").child(classes),
            self.fps_card("Pick the Skills to Hide", "Click a skill to choose it. The lit ones are chosen.")
                .children(self.fps_names_error())
                .child(skills),
        ]
    }
    fn fps_names_error(&self) -> Option<gpui::Div> {
        self.fps.names_error.as_ref().map(|error| {
            div()
                .text_sm()
                .text_color(rgb(self.colors.error()))
                .child(format!("The list of names could not be read: {error}"))
        })
    }
    fn fps_monsters(&self, cx: &mut Context<Self>) -> Vec<gpui::Div> {
        let page = &self.fps;
        let saved: Vec<_> = list(&self.data, "NpcsBlacklist")
            .iter()
            .map(|entry| (text(&entry["zone"]), text(&entry["templateId"])))
            .collect();
        let hidden = saved
            .iter()
            .map(|(zone, template)| {
                (
                    format!("{} ({zone}-{template})", page.npc_name(zone, template)),
                    Action::Npc { zone: zone.clone(), template: template.clone() },
                )
            })
            .collect();
        let mut letters = div().flex().flex_wrap().gap(px(5.));
        for letter in 'A'..='Z' {
            letters = letters.child(
                self.fps_button(
                    format!("fps.letter.{letter}"),
                    letter,
                    page.letter == Some(letter),
                    false,
                    Press::Letter(letter),
                    cx,
                )
                .w(px(self.colors.pick(32., 34.)))
                .px_0()
                .justify_center(),
            );
        }
        let p = self.colors;
        let mut results = self.fps_wrap();
        for (zone, template, name) in page.found.iter().take(page.shown).map(|at| &page.names.npcs[*at]) {
            let on = saved.iter().any(|(z, t)| z == zone && t == template);
            let press = Press::Save(Action::Npc { zone: zone.clone(), template: template.clone() });
            results = results.child(
                self.fps_button(format!("fps.npc.{zone}.{template}"), name.clone(), on, false, press, cx)
                    .child(div().small(p).text_color(rgb(p.muted)).child(format!("{zone}-{template}"))),
            );
        }
        let left = page.found.len().saturating_sub(page.shown);
        let asked = page.letter.is_some() || !page.search.trim().is_empty();
        vec![
            self.fps_card("Monsters & NPCs", "").child(self.fps_switches(MONSTERS, cx)),
            self.fps_card("Chosen Monsters & NPCs", "Click one to take it off the list.")
                .child(self.fps_saved("None chosen yet. Find one below and click it.", hidden, cx)),
            self.fps_card(
                "Find a Monster or NPC",
                "Search by name or pick its first letter, then click it. The numbers tell apart the ones with the same name.",
            )
            .children(self.fps_names_error())
            .child(self.fps_box(SEARCH, "Search by name", cx))
            .child(letters)
            .when(asked && page.found.is_empty() && page.names_error.is_none(), |card| {
                card.child(self.fps_small("Nothing found. Try part of the name."))
            })
            .child(results)
            .when(left > 0, |card| {
                card.child(div().flex().child(self.fps_button(
                    "fps.more".into(),
                    format!("Show more ({left} left)"),
                    false,
                    false,
                    Press::More,
                    cx,
                )))
            }),
        ]
    }
    fn fps_effects(&self, cx: &mut Context<Self>) -> Vec<gpui::Div> {
        let game = self.fps.game();
        let mut cards = Vec::new();
        for (name, switches, saved, input, hint, command, log) in [
            ("Buffs & Debuffs", BUFFS, EFFECTS, EFFECT, "Add a buff number", "abn", game.map(|g| g.effect_log)),
            ("Projectiles", SHOTS, PROJECTILES, PROJECTILE, "Add a projectile number", "proj", game.map(|g| g.projectile_log)),
        ] {
            let entries: Vec<_> = list(&self.data, saved)
                .iter()
                .filter_map(number)
                .map(|id| (id.to_string(), Action::Listed { list: saved, id, add: false }))
                .collect();
            let on = log == Some(true);
            cards.push(
                self.fps_card(name, "")
                    .child(self.fps_switches(switches, cx))
                    .when(!entries.is_empty(), |card| {
                        card.child(self.fps_small("Your list. Click a number to take it off."))
                    })
                    .child(self.fps_saved("Your list is empty.", entries, cx))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(9.))
                            .child(self.fps_box(input, hint, cx))
                            .child(self.fps_button(
                                format!("fps.log.{command}"),
                                if on { "Stop Finding Numbers" } else { "Find Numbers" },
                                on,
                                game.is_none(),
                                Press::Run(command, "log"),
                                cx,
                            ))
                            .child(self.fps_small(if game.is_none() {
                                "Join the game to find numbers."
                            } else {
                                "Numbers you see in game appear on the Log page."
                            }).min_w_0().flex_1()),
                    )
                    .children(self.pot_note(input, cx)),
            );
        }
        if let Some(games) = self.fps_games(cx) {
            cards.insert(0, self.fps_card("Find Numbers In", "").child(games));
        }
        cards
    }
    /// Lets the person choose a game when more than one is open.
    fn fps_games(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let playing: Vec<_> = self.fps.games.iter().filter(|game| game.in_game).collect();
        let chosen = self.fps.game()?.id;
        (playing.len() > 1).then(|| {
            let mut games = self.fps_wrap().items_center().child(self.fps_small("Character:"));
            for game in playing {
                games = games.child(self.fps_button(
                    format!("fps.game.{}", game.id),
                    game.character.clone(),
                    game.id == chosen,
                    false,
                    Press::Game(game.id),
                    cx,
                ));
            }
            games
        })
    }
    fn fps_links(&self, cx: &mut Context<Self>) -> Vec<gpui::Div> {
        let ready = self.fps.game().is_some();
        let mut cards = Vec::new();
        if !ready {
            cards.push(self.pot_card(false).child(
                div().text_sm().text_color(rgb(self.colors.muted)).child("To use these buttons, turn on Fps Utils and join the game."),
            ));
        } else if let Some(games) = self.fps_games(cx) {
            cards.push(self.fps_card("Use These On", "").child(games));
        }
        for (title, tip, links) in LINKS {
            let mut row = self.fps_wrap();
            for &(command, label) in links {
                let press = Press::Run("quicklink", command);
                row = row.child(self.fps_button(format!("fps.link.{command}"), label, false, !ready, press, cx));
            }
            cards.push(self.fps_card(title, tip).child(row));
        }
        cards
    }
    fn fps_chat(&self) -> Vec<gpui::Div> {
        let half = COMMANDS.len().div_ceil(2);
        let wraps = self.colors.slate;
        let mut columns = div().flex().gap(px(28.)).when(wraps, |columns| columns.flex_wrap().gap_y(px(8.)));
        for part in COMMANDS.chunks(half) {
            let mut column = div().flex_1().flex_basis(px(0.)).min_w_0().flex().flex_col().gap(px(8.));
            if wraps {
                // Below each other where the window is narrow.
                column = column.min_w(px(400.));
            }
            for &(command, tip) in part {
                column = column.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(
                            div()
                                .w(px(190.))
                                .flex_shrink_0()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .child(command),
                        )
                        .child(self.fps_small(tip).flex_1().min_w_0()),
                );
            }
            columns = columns.child(column);
        }
        vec![self
            .fps_card(
                "Chat Commands",
                "Everything on this page also works in game. Type these in the Toolbox chat channel. Most switch between on and off.",
            )
            .child(columns)]
    }

    pub(super) fn fps_tabs(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut tabs = self.tab_row();
        for (tab, label) in Tab::ALL {
            let key = format!("fps.tab.{tab:?}");
            let open = {
                let key = key.clone();
                move |view: &mut Self, cx: &mut Context<Self>| view.fps_press(&key, label, &Press::Tab(tab), cx)
            };
            tabs = tabs.child(self.tab_button(key, label, tab == self.fps.tab, open, cx));
        }
        tabs
    }
    pub(super) fn fps_section(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let failed = self.error.as_ref().is_some_and(|(key, _)| !is_box(&self.id, key));
        let cards = match self.fps.tab {
            Tab::Main => self.fps_main(cx),
            Tab::Players => self.fps_players(cx),
            Tab::Skills => self.fps_skills(cx),
            Tab::Monsters => self.fps_monsters(cx),
            Tab::Effects => self.fps_effects(cx),
            Tab::Links => self.fps_links(cx),
            Tab::Chat => self.fps_chat(),
        };
        failed
            .then(|| self.pot_card(false).children(self.pot_note("", cx)))
            .into_iter()
            .chain(cards)
            .map(IntoElement::into_any_element)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use toolbox_native::fps::{render, settings::defaults, ui::View};

    #[test]
    fn every_button_of_the_in_game_menu_is_on_the_page() {
        let mut cfg = defaults();
        cfg["PlayersBlacklist"] = json!(["ann"]);
        cfg["AbnormalitiesBlacklist"] = json!([77]);
        cfg["NpcsBlacklist"] = json!([{"zone":"9","templateId":"1000"}]);
        let skills = CLASSES
            .into_iter()
            .map(|class| (class.to_owned(), [("Skill".to_owned(), json!("3"))].into_iter().collect()))
            .collect();
        let npcs = [json!({"Hz":"9","Ti":"1000","Nm":"Goblin"})];
        let users = [("5".to_owned(), json!({"name":"Bob"}))].into_iter().collect();
        let view = View {
            cfg: &cfg,
            misc: &json!({"Alphabet": ('A'..='Z').map(String::from).collect::<Vec<_>>()}),
            users: &users,
            skills: &skills,
            npcs: &npcs,
            abn_debug: false,
            proj_debug: false,
        };
        let mut pages = vec![("main".to_owned(), String::new())];
        let mut seen = 0;
        let mut at = 0;
        while at < pages.len() {
            let (page, arg) = pages[at].clone();
            at += 1;
            for row in render(&view, &page, &arg).unwrap().rows {
                let Some(commands) = row["command"].as_str() else { continue };
                for command in commands.split(';') {
                    let words: Vec<_> = command.split(' ').collect();
                    if let ["fps", "gui", rest @ ..] = words.as_slice() {
                        let next = (
                            rest.first().copied().unwrap_or("main").to_owned(),
                            rest.get(1).copied().unwrap_or("").to_owned(),
                        );
                        if !pages.contains(&next) {
                            pages.push(next);
                        }
                        continue;
                    }
                    seen += 1;
                    let known = match words.as_slice() {
                        ["fps", "quicklink", link] => {
                            LINKS.iter().flat_map(|(.., links)| *links).any(|(name, _)| name == link)
                        }
                        ["fps", "abn" | "proj", "log"] => true,
                        _ => match Action::from_command(command) {
                            Some(Action::Toggle(key)) => switch(key).is_some(),
                            Some(Action::Mode(mode)) => usize::from(mode) < MODES.len(),
                            Some(Action::Class(class)) => CLASSES.contains(&class.as_str()),
                            Some(Action::Role(role)) => ROLES.iter().any(|(name, _)| *name == role),
                            other => other.is_some(),
                        },
                    };
                    assert!(known, "The page has no button for \"{command}\"");
                }
            }
        }
        // 26 letters, 13 classes and every sub-page were opened.
        assert!(pages.len() >= 26 + 13 + 7, "{pages:?}");
        assert!(seen > 80, "{seen}");
        // Every switch exists in the settings, once.
        let mut keys: Vec<_> = SWITCHES.into_iter().flatten().map(|(key, ..)| *key).collect();
        assert!(keys.iter().all(|key| cfg[*key].is_boolean()));
        let count = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), count);
    }

    #[test]
    fn typed_names_and_numbers_are_checked() {
        assert_eq!(
            validate(PLAYER, " Mie "),
            Ok(Some(Action::Player { name: "Mie".into(), hide: true }))
        );
        assert!(validate(PLAYER, "two names").is_err());
        assert_eq!(
            validate(EFFECT, "4850"),
            Ok(Some(Action::Listed { list: EFFECTS, id: 4850, add: true }))
        );
        for bad in ["stun", "-1", "0", "99999999999"] {
            assert!(validate(PROJECTILE, bad).is_err(), "{bad}");
        }
        assert_eq!(validate(SEARCH, "a b"), Ok(None));
        assert!(is_box("fps-utils", SEARCH) && !is_box("auto-pot", SEARCH));
    }

    #[test]
    fn switches_lock_where_the_game_menu_refuses() {
        let data = json!({"Mode":3,"Hit_All":true});
        for key in ["Hit_Me", "Hit_Other", "Hit_Damage", "OnlyParty"] {
            assert!(locked(&data, key) && !locked(&json!({"Mode":2,"Hit_All":false}), key), "{key}");
        }
        assert!(!locked(&data, "Hit_All"));
    }

    #[test]
    fn numbers_added_in_chat_are_listed_too() {
        let saved = [json!(4850), json!(4850.0), json!("x")];
        assert_eq!(saved.iter().map(number).collect::<Vec<_>>(), [Some(4850), Some(4850), None]);
    }

    #[test]
    fn search_ignores_capitals_and_letters_match_the_start() {
        let npc = |id: &str, name: &str| ("9".to_owned(), id.to_owned(), name.to_owned());
        let mut page = Page::load(Ok(Names {
            npcs: vec![npc("1", "Goblin"), npc("2", "Angry Goblin"), npc("3", "Gate")],
            ..Names::default()
        }));
        page.search = " goblin ".into();
        page.find();
        assert_eq!(page.found, [0, 1]);
        page.search.clear();
        page.find();
        assert!(page.found.is_empty());
        page.letter = Some('G');
        page.find();
        assert_eq!(page.found, [0, 2]);
        assert_eq!(page.npc_name("9", "2"), "Angry Goblin");
        assert_eq!(page.npc_name(&text(&json!(9.0)), &text(&json!(3))), "Gate");
        for (zone, id) in [("9", "77"), ("boss", "2")] {
            assert_eq!(page.npc_name(zone, id), "Unknown");
        }
    }

    #[cfg(feature = "ui-verify")]
    #[test]
    fn clicking_the_page_saves_like_the_game_menu() -> anyhow::Result<()> {
        use std::fs;
        use toolbox_native::fps::menu::apply;
        let mut page = page_test::Page::open_with("fps-utils", "config.json", 1095., |file| {
            fs::write(file, json!({"version":19,"data":defaults()}).to_string())?;
            let data = file.with_file_name("lib").join("data");
            fs::create_dir_all(&data)?;
            fs::write(data.join("skillString.json"), r#"{"lancer":{"Leash":"15"},"archer":{"Trap":"9"}}"#)?;
            fs::write(
                data.join("npcData.json"),
                r#"[{"Hz":"9","Ti":"1000","Nm":"Goblin"},{"Hz":"9","Ti":"2","Nm":"Wolf"}]"#,
            )?;
            Ok(())
        })?;
        let press = |page: &mut page_test::Page, key: &str, action: Action| {
            page.click_changes(key, |saved| apply(saved, &action).unwrap());
        };
        let mut saw = 0;
        for (tab, groups) in [
            (Tab::Main, &[HITS, CHARACTER, AUTOMATIC, MORE][..]),
            (Tab::Players, &[PLAYERS][..]),
            (Tab::Skills, &[SKILLS][..]),
            (Tab::Monsters, &[MONSTERS][..]),
            (Tab::Effects, &[BUFFS, SHOTS][..]),
        ] {
            page.click_saves_nothing(&format!("fps.tab.{tab:?}"));
            for (key, ..) in groups.iter().flat_map(|group| *group) {
                for _ in 0..2 {
                    press(&mut page, key, switch(key).unwrap());
                }
                saw += 1;
            }
        }
        assert_eq!(saw, SWITCHES.into_iter().flatten().count(), "Every switch is on a tab");

        page.click_saves_nothing("fps.tab.Main");
        for mode in [2, 3, 0, 1] {
            press(&mut page, &format!("fps.mode.{mode}"), Action::Mode(mode));
        }
        // A dimmed switch does nothing.
        press(&mut page, "Hit_All", Action::Toggle("Hit_All"));
        page.click_saves_nothing("Hit_Me");
        press(&mut page, "Hit_All", Action::Toggle("Hit_All"));

        page.click_saves_nothing("fps.tab.Players");
        for (role, _) in ROLES {
            for _ in 0..2 {
                press(&mut page, &format!("fps.role.{role}"), Action::Role(role.into()));
            }
        }
        for class in CLASSES {
            for _ in 0..2 {
                press(&mut page, &format!("fps.class.{class}"), Action::Class(class.into()));
            }
        }
        page.enter(PLAYER, "Mie");
        assert_eq!(page.saved()["PlayersBlacklist"], json!(["mie"]));
        press(&mut page, "fps.saved.0", Action::Player { name: "mie".into(), hide: false });

        page.click_saves_nothing("fps.tab.Skills");
        page.click_saves_nothing("fps.skills.archer");
        press(&mut page, "fps.skill.archer.Trap", Action::Skill { class: "archer".into(), id: "9".into() });
        // The keyboard presses it exactly once too.
        page.press_key("space");
        let off = page.saved();
        let archer = off["ClassesData"].as_object().unwrap().values().find(|c| c["name"] == "archer").unwrap();
        assert_eq!(archer["CD_SkillsBlacklist"], json!([]));

        page.click_saves_nothing("fps.tab.Monsters");
        let npc = |id: &str| Action::Npc { zone: "9".into(), template: id.into() };
        page.click_saves_nothing(SEARCH);
        page.type_text("gob");
        press(&mut page, "fps.npc.9.1000", npc("1000"));
        page.click_saves_nothing("fps.letter.W");
        press(&mut page, "fps.npc.9.2", npc("2"));
        press(&mut page, "fps.saved.0", npc("1000"));
        press(&mut page, "fps.saved.0", npc("2"));

        page.click_saves_nothing("fps.tab.Effects");
        for (field, list) in [(EFFECT, EFFECTS), (PROJECTILE, PROJECTILES)] {
            let before = page.saved()[list].clone();
            page.enter(field, "stun");
            assert_eq!(page.saved()[list], before, "Words are refused");
            page.press_key("escape");
            page.enter(field, "4850");
            assert!(page.saved()[list].as_array().unwrap().contains(&json!(4850)));
        }
        // Nothing is sent while no game is running.
        page.click_saves_nothing("fps.log.abn");
        page.click_saves_nothing("fps.tab.Links");
        page.click_saves_nothing("fps.link.disband");
        assert_eq!(page.error(), None);
        page.close()
    }
}
