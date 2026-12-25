//! The alerts window: what to watch for, and what to show or play when it happens.
use crate::meter::skill_image;
use crate::meter_events_names::{self as names, Entry, Names, Place};
use crate::meter_theme as theme;
use crate::text_field::{TextEvent, TextField};
use gpui::{
    div, prelude::*, px, rgb, size, Bounds, Context, Div, Entity, FontWeight, SharedString,
    Stateful, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowOptions,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    sync::{Arc, Mutex},
    time::Duration,
};
use toolbox_native::{
    frontend::Controller,
    shinra::{
        events::{Notify, Rule, Rules, Sound, Target, Trigger},
        presentation,
    },
};
/// Changes are saved this long after the last one.
const SAVE_AFTER: Duration = Duration::from_millis(500);
struct OpenEditor(WindowHandle<Editor>);
impl gpui::Global for OpenEditor {}
#[derive(Clone, Copy, PartialEq)]
enum Picker {
    Buff,
    Skill,
    Place,
}
#[derive(Clone, Copy, PartialEq)]
enum SoundKind {
    None,
    Speech,
    Beeps,
    Music,
}
pub struct Editor {
    controller: Arc<Mutex<Controller>>,
    class: u8,
    rules: Rules,
    selected: usize,
    names: Names,
    names_ready: bool,
    inputs: BTreeMap<String, Entity<TextField>>,
    picker: Option<Picker>,
    more: bool,
    /// Messages that are switched on, so that one with its text erased stays open.
    messages: BTreeSet<usize>,
    deleted: Option<(usize, Rule)>,
    status: Option<Result<String, String>>,
    unsaved: bool,
    saver: Option<gpui::Task<()>>,
    list: gpui::ScrollHandle,
}
impl Editor {
    /// Opens the window, or brings the one that is already open to the front.
    pub fn open(controller: Arc<Mutex<Controller>>, cx: &mut gpui::App) -> anyhow::Result<()> {
        if let Some(open) = cx.try_global::<OpenEditor>().map(|open| open.0) {
            if open.update(cx, |_, window, _| window.activate_window()).is_ok() {
                return Ok(());
            }
        }
        let handle = Self::open_at(controller, 0, 0, true, cx)?;
        cx.set_global(OpenEditor(handle));
        Ok(())
    }
    pub(super) fn open_at(
        controller: Arc<Mutex<Controller>>,
        class: u8,
        selected: usize,
        visible: bool,
        cx: &mut gpui::App,
    ) -> anyhow::Result<WindowHandle<Self>> {
        let (rules, data, language) = {
            let c = controller.lock().unwrap();
            let language = c.meter_preferences()?.language;
            (c.meter_rules(class)?, c.meter_resources().join("data"), language)
        };
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1000.), px(720.)),
                    cx,
                ))),
                titlebar: None,
                show: visible,
                focus: visible,
                window_min_size: Some(size(px(900.), px(560.))),
                window_background: WindowBackgroundAppearance::Opaque,
                ..Default::default()
            },
            move |window, cx| {
                window.set_window_title("Shinra Meter alerts");
                cx.new(|cx: &mut Context<Self>| {
                    cx.on_release(|view, _| view.save()).detach();
                    // The tables are large, so they are read beside the window.
                    let read = cx.background_spawn(async move { Names::load(&data, &language) });
                    cx.spawn(async move |view, cx| {
                        let read = read.await;
                        let _ = view.update(cx, |view, cx| {
                            view.names_ready = true;
                            match read {
                                Ok(names) => view.names = names,
                                Err(error) => {
                                    view.status =
                                        Some(Err(format!("The buff names could not be read: {error:#}")))
                                }
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                    Self {
                        controller,
                        class,
                        rules,
                        selected,
                        names: Names::default(),
                        names_ready: false,
                        inputs: BTreeMap::new(),
                        picker: None,
                        more: false,
                        messages: BTreeSet::new(),
                        deleted: None,
                        status: None,
                        unsaved: false,
                        saver: None,
                        list: gpui::ScrollHandle::new(),
                    }
                })
            },
        )
    }
    fn save(&mut self) {
        self.saver = None;
        if !self.unsaved {
            return;
        }
        let Ok(controller) = self.controller.lock() else { return };
        match controller.set_meter_rules(self.class, &self.rules) {
            Ok(()) => {
                self.unsaved = false;
                self.status = Some(Ok("Saved".into()));
            }
            Err(error) => self.status = Some(Err(format!("Could not save: {error:#}"))),
        }
    }
    fn save_soon(&mut self, cx: &mut Context<Self>) {
        self.unsaved = true;
        self.status = None;
        self.saver = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(SAVE_AFTER).await;
            let _ = view.update(cx, |view, cx| {
                view.save();
                cx.notify();
            });
        }));
        cx.notify();
    }
    /// Changes the selected alert, and saves it if that made a difference.
    fn change(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Rule)) {
        let selected = self.selected;
        self.change_at(selected, cx, change);
    }
    fn change_at(&mut self, index: usize, cx: &mut Context<Self>, change: impl FnOnce(&mut Rule)) {
        let Some(rule) = self.rules.rules.get_mut(index) else { return };
        let before = serde_json::to_string(rule).ok();
        change(rule);
        if serde_json::to_string(rule).ok() != before {
            self.save_soon(cx);
        }
    }
    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected = index;
        self.inputs.clear();
        self.messages.clear();
        self.picker = None;
        cx.notify();
    }
    fn show_class(&mut self, class: u8, cx: &mut Context<Self>) {
        self.save();
        if self.unsaved {
            // The message says why; the changes stay on screen.
            cx.notify();
            return;
        }
        let rules = self.controller.lock().unwrap().meter_rules(class);
        match rules {
            Ok(rules) => {
                self.rules = rules;
                self.class = class;
                self.deleted = None;
                self.status = None;
                self.list.set_offset(gpui::point(px(0.), px(0.)));
                self.select(0, cx);
            }
            Err(error) => {
                self.status = Some(Err(format!("These alerts could not be read: {error:#}")));
                cx.notify();
            }
        }
    }
    fn add(&mut self, rule: Rule, at: usize, cx: &mut Context<Self>) {
        self.rules.rules.insert(at, rule);
        self.select(at, cx);
        self.list.scroll_to_item(at);
        self.save_soon(cx);
    }
    fn delete(&mut self, cx: &mut Context<Self>) {
        if self.selected < self.rules.rules.len() {
            let rule = self.rules.rules.remove(self.selected);
            self.deleted = Some((self.selected, rule));
            let next = self.selected.min(self.rules.rules.len().saturating_sub(1));
            self.select(next, cx);
            self.save_soon(cx);
        }
    }
    fn undo_delete(&mut self, cx: &mut Context<Self>) {
        if let Some((at, rule)) = self.deleted.take() {
            self.add(rule, at.min(self.rules.rules.len()), cx);
        }
    }
    /// Shows and plays the alert now, with sample names in its blanks.
    fn try_it(&mut self, cx: &mut Context<Self>) {
        let Some(rule) = self.rules.rules.get(self.selected) else { return };
        let summary = names::summary(rule, &self.names, self.class_name());
        let thing = if summary.thing.is_empty() { "Buff name".to_owned() } else { summary.thing };
        let mut alerts = Vec::new();
        for action in &rule.actions {
            let mut action = action.clone();
            action.title = names::sample(&action.title, &thing);
            action.body = names::sample(&action.body, &thing);
            action.icon = summary.icon.clone();
            if rule.trigger == Trigger::Afk {
                action.whisper = "Hello!".into();
            }
            match &mut action.sound {
                Some(Sound::Speech { text, .. }) => *text = names::sample(text, &thing),
                // Some alerts beep only after a minute. A test does not wait that long.
                Some(Sound::Beeps(beeps)) => {
                    for (pitch, length) in beeps {
                        if *pitch == 0 {
                            *length = (*length).min(1000);
                        }
                    }
                }
                _ => {}
            }
            alerts.push(action);
        }
        let sounds: Vec<_> = alerts.iter().filter_map(|alert| alert.sound.clone()).collect();
        if sounds.is_empty() && !alerts.iter().any(names::shows_message) {
            self.status = Some(Err("Turn on a message or a sound first.".into()));
            return cx.notify();
        }
        let (preferences, resources) = {
            let controller = self.controller.lock().unwrap();
            let preferences = match controller.meter_preferences() {
                Ok(preferences) => preferences,
                Err(error) => {
                    self.status = Some(Err(format!("{error:#}")));
                    return cx.notify();
                }
            };
            (preferences, controller.meter_resources())
        };
        let shown =
            crate::meter_notify::Popup::show(self.controller.clone(), 0, &preferences, alerts, cx);
        self.status = match shown {
            Err(error) => Some(Err(format!("{error:#}"))),
            Ok(()) if !sounds.is_empty() && preferences.advanced.mute_sound => {
                Some(Err("Sound is off. Turn off Mute sound on the Events page.".into()))
            }
            Ok(()) => Some(Ok("Playing a sample…".into())),
        };
        cx.notify();
        if preferences.advanced.mute_sound {
            return;
        }
        for sound in sounds {
            let played = crate::meter_notify::play_in_background(
                sound,
                resources.clone(),
                preferences.clone(),
                self.controller.clone(),
            );
            cx.spawn(async move |view, cx| {
                if let Ok(Err(error)) = played.recv().await {
                    let _ = view.update(cx, |view, cx| {
                        view.status = Some(Err(format!("The sound could not play: {error}")));
                        cx.notify();
                    });
                }
            })
            .detach();
        }
    }
    fn class_name(&self) -> &'static str {
        presentation::class_name(self.class)
    }

    /// The text box for `key`. `changed` runs for every change typed into it.
    fn input(
        &mut self,
        key: &str,
        placeholder: &str,
        text: String,
        changed: impl Fn(&mut Self, &str, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let input = if let Some(input) = self.inputs.get(key) {
            input.clone()
        } else {
            let input = cx.new(|cx| {
                let mut input = TextField::new(placeholder, cx);
                input.set_text(text, cx);
                input
            });
            cx.subscribe(&input, move |view, _, event, cx| {
                if let TextEvent::Changed(text) = event {
                    changed(view, text, cx);
                    cx.notify();
                }
            })
            .detach();
            self.inputs.insert(key.to_owned(), input.clone());
            input
        };
        let name = key.to_owned();
        theme::field_box(1.)
            .id(SharedString::from(format!("box:{key}")))
            .debug_selector(move || name)
            .child(div().flex_1().min_w_0().overflow_hidden().child(input))
    }
    /// A number with buttons for one step less and one step more.
    fn number(
        &mut self,
        key: &str,
        value: f64,
        (min, max, step): (f64, f64, f64),
        unit: &'static str,
        set: impl Fn(&mut Rule, f64) + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        let set = Rc::new(set);
        let typed = set.clone();
        let text = format!("{}", (value * 1000.).round() / 1000.);
        let field = self.input(
            key,
            "",
            text,
            move |view, text, cx| {
                if let Ok(number) = text.trim().replace(',', ".").parse::<f64>() {
                    if number.is_finite() {
                        view.change(cx, |rule| typed(rule, number.clamp(min, max)));
                    }
                }
            },
            cx,
        );
        let nudge = |sign: &'static str, next: f64| {
            let set = set.clone();
            let input = key.to_owned();
            button(theme::icon_button, format!("{key}{sign}"))
                .size(px(28.))
                .border_1()
                .border_color(theme::alpha(0xffffff, 0.12))
                .text_size(px(15.))
                .text_color(rgb(theme::MUTED))
                .child(if sign == "-" { "−" } else { "+" })
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.inputs.remove(&input);
                    view.change(cx, |rule| set(rule, next.clamp(min, max)));
                    cx.notify();
                }))
        };
        let less = nudge("-", value - step);
        let more = nudge("+", value + step);
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(6.))
            .child(less)
            .child(field.w(px(62.)))
            .child(more)
            .when(!unit.is_empty(), |row| {
                row.child(div().text_size(px(12.5)).text_color(rgb(theme::MUTED)).child(unit))
            })
    }
    /// One choice out of a few, side by side.
    fn choice<T: Copy + PartialEq + 'static>(
        &self,
        key: &str,
        current: Option<T>,
        options: &[(T, &'static str)],
        pick: impl Fn(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Div {
        let pick = Rc::new(pick);
        let mut row = theme::segments(1.);
        for (value, label) in options.iter().copied() {
            let pick = pick.clone();
            row = row.child(
                button(|id, s| theme::segment(id, current == Some(value), s), format!("{key}={label}"))
                    .child(label)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if current != Some(value) {
                            pick(view, value, cx);
                            cx.notify();
                        }
                    })),
            );
        }
        row
    }
    fn toggle(
        &self,
        key: &str,
        on: bool,
        set: impl Fn(&mut Self, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let name = key.to_owned();
        div()
            .id(SharedString::from(key.to_owned()))
            .debug_selector(move || name)
            .flex_shrink_0()
            .cursor_pointer()
            .child(theme::switch(on, 1.))
            .on_click(cx.listener(move |view, _, _, cx| {
                cx.stop_propagation();
                set(view, !on, cx);
                cx.notify();
            }))
    }
    fn open_picker(&mut self, picker: Picker, window: &mut Window, cx: &mut Context<Self>) {
        self.inputs.remove("search");
        self.picker = if self.picker == Some(picker) { None } else { Some(picker) };
        if self.picker.is_some() {
            // Made here so that typing can start at once.
            self.search_box(cx);
            let input = self.inputs["search"].read(cx).focus.clone();
            input.focus(window, cx);
        }
        cx.notify();
    }
    #[cfg(feature = "ui-verify")]
    pub fn preview_search(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.more = true;
        if !text.is_empty() {
            self.open_picker(Picker::Buff, window, cx);
            self.inputs["search"].clone().update(cx, |input, cx| input.set_text(text, cx));
        }
    }
    fn search_box(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let hint = match self.picker {
            Some(Picker::Skill) => "Type a skill's name",
            Some(Picker::Place) => "Type a dungeon's or boss's name",
            _ => "Type a buff's or debuff's name",
        };
        self.input("search", hint, String::new(), |_, _, _| {}, cx)
    }
    /// The search box and what it found.
    fn picker_panel(&mut self, picker: Picker, timed: bool, cx: &mut Context<Self>) -> Div {
        let search = self.search_box(cx);
        let text = self.inputs["search"].read(cx).text.clone();
        let mut found: Vec<Stateful<Div>> = Vec::new();
        match picker {
            Picker::Buff => {
                let word = text.trim().to_lowercase();
                if timed && word.len() > 2 && "any crystal bind".contains(&word) {
                    let any = Entry::<u32> {
                        name: "Any crystal bind".into(),
                        about: "Every item that protects your crystals".into(),
                        icon: "icon_items.q_closedspace_stone_05_tex".into(),
                        keys: vec![],
                    };
                    found.push(result("crystal", &any).on_click(cx.listener(|view, _, _, cx| {
                        view.picker = None;
                        view.change(cx, |rule| {
                            for kind in ["CrystalBind", "CCrystalBind"] {
                                if !rule.types.iter().any(|known| known == kind) {
                                    rule.types.push(kind.into());
                                }
                            }
                        });
                    })));
                }
                for (index, entry) in self.names.find_buffs(&text).into_iter().enumerate() {
                    let ids = entry.keys.clone();
                    found.push(result(&format!("found:{index}"), &entry).on_click(cx.listener(
                        move |view, _, _, cx| {
                            view.picker = None;
                            view.change(cx, |rule| {
                                for id in &ids {
                                    rule.ids.entry(*id).or_insert(0);
                                }
                            });
                            cx.notify();
                        },
                    )));
                }
            }
            Picker::Skill => {
                let class = self.class_name();
                for (index, entry) in self.names.find_skills(class, &text).into_iter().enumerate() {
                    let id = entry.keys[0];
                    found.push(result(&format!("found:{index}"), &entry).on_click(cx.listener(
                        move |view, _, _, cx| {
                            view.picker = None;
                            view.change(cx, |rule| rule.skill = id);
                            cx.notify();
                        },
                    )));
                }
            }
            Picker::Place => {
                for (index, entry) in self.names.find_places(&text).into_iter().enumerate() {
                    let places = entry.keys.clone();
                    found.push(result(&format!("found:{index}"), &entry).on_click(cx.listener(
                        move |view, _, _, cx| {
                            view.picker = None;
                            view.change(cx, |rule| {
                                for place in &places {
                                    if !rule.blacklist.contains(place) {
                                        rule.blacklist.push(*place);
                                    }
                                }
                            });
                            cx.notify();
                        },
                    )));
                }
            }
        }
        let note = if !self.names_ready {
            Some("Loading the names…")
        } else if text.trim().is_empty() {
            Some("Start typing to see matches.")
        } else if found.is_empty() {
            Some("Nothing has that name. Try a shorter word.")
        } else {
            None
        };
        div()
            .p(px(8.))
            .rounded(px(9.))
            .bg(theme::alpha(0x000000, 0.25))
            .border_1()
            .border_color(theme::alpha(theme::ACCENT, 0.35))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(theme::glyph("search", 15., theme::FAINT))
                    .child(search.flex_1())
                    .child(
                        button(theme::icon_button, "close-search".into())
                            .child(theme::glyph("close", 13., theme::MUTED))
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.picker = None;
                                cx.notify();
                            })),
                    ),
            )
            .children(note.map(|note| hint(note).px(px(6.)).py(px(4.))))
            .when(!found.is_empty(), |panel| {
                panel.child(
                    div()
                        .id("found")
                        .max_h(px(236.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .children(found),
                )
            })
    }

    fn list_row(&self, index: usize, rule: &Rule, cx: &mut Context<Self>) -> Stateful<Div> {
        let selected = self.selected == index;
        let summary = names::summary(rule, &self.names, self.class_name());
        div()
            .id(("event-rule", index))
            .debug_selector(move || format!("rule:{index}"))
            .flex_shrink_0()
            .px(px(10.))
            .py(px(8.))
            .rounded(px(9.))
            .flex()
            .items_center()
            .gap(px(10.))
            .cursor_pointer()
            .when(selected, |row| row.bg(theme::alpha(theme::ACCENT, 0.16)))
            .when(!selected, |row| row.hover(|style| style.bg(theme::alpha(0xffffff, 0.05))))
            .child(tile(&summary.icon, &rule.trigger, 32.).when(!rule.active, |tile| tile.opacity(0.45)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(if rule.active { theme::INK } else { theme::FAINT }))
                            .child(summary.title),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(rgb(theme::FAINT))
                            .child(summary.short),
                    ),
            )
            .child(self.toggle(
                &format!("active:{index}"),
                rule.active,
                move |view, on, cx| view.change_at(index, cx, |rule| rule.active = on),
                cx,
            ))
            .on_click(cx.listener(move |view, _, _, cx| view.select(index, cx)))
    }
    /// The card with everything about when the alert goes off.
    fn when_card(&mut self, rule: &Rule, cx: &mut Context<Self>) -> Div {
        use Target::*;
        use Trigger::*;
        const HAPPENS: [(u8, &str); 6] = [
            (0, "Starts"),
            (1, "Ends"),
            (2, "Is missing"),
            (3, "Is running out"),
            (4, "Skill reset"),
            (5, "Game in background"),
        ];
        const ON: [(u8, &str); 5] = [
            (0, "Me"),
            (1, "Party"),
            (2, "Party, not me"),
            (3, "Any boss"),
            (4, "Boss I'm hitting"),
        ];
        let trigger = [Added, Removed, MissingDuringFight, Ending, Cooldown, Afk]
            .iter()
            .position(|trigger| *trigger == rule.trigger)
            .map(|index| index as u8);
        let mut card = card("When should it go off?").child(field(
            "When a buff or skill…",
            self.choice("when", trigger, &HAPPENS, |view, pick, cx| {
                view.inputs.clear();
                view.picker = None;
                view.change(cx, |rule| {
                    let trigger = match pick {
                        0 => Added,
                        1 => Removed,
                        2 => MissingDuringFight,
                        3 => Ending,
                        4 => Cooldown,
                        _ => Afk,
                    };
                    names::follow_trigger(rule, trigger);
                });
            }, cx),
        ));
        match rule.trigger {
            Afk => {
                return card.child(hint(
                    "Goes off for whispers, chat that names you, party requests, ready checks and trade offers.",
                ))
            }
            Cooldown => {
                let (name, icon) = self.names.skill(self.class_name(), rule.skill);
                let mut chosen = div().flex().items_center().gap(px(8.));
                chosen = if rule.skill == 0 {
                    chosen.child(div().text_color(rgb(theme::MUTED)).child("Any skill"))
                } else {
                    chosen.child(chip("skill", &name, &icon, None).child(remove("remove-skill").on_click(
                        cx.listener(|view, _, _, cx| view.change(cx, |rule| rule.skill = 0)),
                    )))
                };
                let open = self.picker == Some(Picker::Skill);
                chosen = chosen.child(
                    button(theme::accent_button, "pick-skill".into())
                        .child(theme::glyph("search", 13., theme::ACCENT))
                        .child("Choose a skill")
                        .on_click(cx.listener(|view, _, window, cx| view.open_picker(Picker::Skill, window, cx))),
                );
                card = card.child(field("Which skill?", chosen));
                if open {
                    card = card
                        .child(self.picker_panel(Picker::Skill, false, cx))
                        .child(hint("Pick the same level that your character has."));
                }
                return card.child(line(
                    "Only when it is reset",
                    "Off: also when its cooldown starts or gets shorter.",
                    self.toggle("only-reset", rule.only_reset, |view, on, cx| {
                        view.change(cx, |rule| rule.only_reset = on)
                    }, cx),
                ));
            }
            _ => {}
        }
        let target = match rule.target {
            SelfPlayer => 0,
            Party => 1,
            PartySelfExcluded => 2,
            Boss => 3,
            MyBoss => 4,
        };
        card = card.child(field(
            "On whom?",
            self.choice("on", Some(target), &ON, |view, pick, cx| {
                view.change(cx, |rule| {
                    rule.target = match pick {
                        0 => SelfPlayer,
                        1 => Party,
                        2 => PartySelfExcluded,
                        3 => Boss,
                        _ => MyBoss,
                    }
                })
            }, cx),
        ));
        let timed = rule.trigger.is_timed();
        let chosen = self.names.chosen_buffs(rule);
        let several = chosen.len() + usize::from(!rule.types.is_empty()) > 1;
        let mut chips = div().flex().flex_wrap().items_center().gap(px(8.));
        for (index, entry) in chosen.iter().enumerate() {
            let ids = entry.keys.clone();
            let stacks = ids.iter().filter_map(|id| rule.ids.get(id)).max().copied().unwrap_or(0);
            let stacks = (stacks > 1).then(|| format!("{stacks}+ stacks"));
            chips = chips.child(chip(&format!("buff:{index}"), &entry.name, &entry.icon, stacks).child(
                remove(&format!("remove-buff:{index}")).on_click(cx.listener(move |view, _, _, cx| {
                    view.inputs.clear();
                    view.change(cx, |rule| rule.ids.retain(|id, _| !ids.contains(id)));
                })),
            ));
        }
        for (index, name) in names::kind_names(rule).into_iter().enumerate() {
            let shown = name.clone();
            chips = chips.child(chip(&format!("kind:{index}"), &shown, "", None).child(
                remove(&format!("remove-kind:{index}")).on_click(cx.listener(move |view, _, _, cx| {
                    view.change(cx, |rule| {
                        let mut one = rule.clone();
                        rule.types.retain(|kind| {
                            one.types = vec![kind.clone()];
                            names::kind_names(&one)[0] != name
                        });
                    });
                })),
            ));
        }
        chips = chips.child(
            button(theme::accent_button, "pick-buff".into())
                .child(theme::glyph("plus", 13., theme::ACCENT))
                .child(if chosen.is_empty() && rule.types.is_empty() { "Choose a buff" } else { "Add" })
                .on_click(cx.listener(|view, _, window, cx| view.open_picker(Picker::Buff, window, cx))),
        );
        card = card.child(field("Which buff or debuff?", chips));
        if self.picker == Some(Picker::Buff) {
            card = card.child(self.picker_panel(Picker::Buff, timed, cx));
        }
        if several {
            card = card.child(hint(if rule.trigger == MissingDuringFight {
                "Having any one of these is enough to keep it quiet."
            } else {
                "Any one of these sets it off."
            }));
        }
        if !timed && !rule.types.is_empty() {
            card = card.child(hint("“Any …” only works with Is missing and Is running out."));
        }
        if timed {
            let missing = rule.trigger == MissingDuringFight;
            card = card
                .child(line(
                    if missing { "Also when it has less than" } else { "When it has less than" },
                    if missing { "0: only when it is gone. Goes off only in fights." } else { "Goes off only in fights." },
                    self.number(
                        "remaining",
                        rule.remaining as f64,
                        (if missing { 0. } else { 1. }, 86400., 5.),
                        "seconds left",
                        |rule, value| rule.remaining = value as u64,
                        cx,
                    ),
                ))
                .child(line(
                    "Remind me again every",
                    "",
                    self.number(
                        "rewarn",
                        rule.rewarn as f64,
                        (1., 86400., 1.),
                        "seconds",
                        |rule, value| rule.rewarn = value as u64,
                        cx,
                    ),
                ));
        }
        card
    }
    /// The card with one message and one sound. Most alerts have just one of these.
    fn action_card(&mut self, rule: &Rule, index: usize, cx: &mut Context<Self>) -> Div {
        let blank = blank_action();
        let action = rule.actions.get(index).unwrap_or(&blank);
        if names::shows_message(action) {
            self.messages.insert(index);
        }
        let message = self.messages.contains(&index);
        let several = rule.actions.len() > 1;
        let mut card = card(if index == 0 { "What should it do?" } else { "And also" });
        if several {
            card = card.child(
                div().flex().child(
                    button(theme::quiet_button, format!("remove-action:{index}"))
                        .h(px(26.))
                        .child("Remove this one")
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.inputs.clear();
                            view.messages.clear();
                            view.change(cx, |rule| {
                                rule.actions.remove(index);
                            });
                        })),
                ),
            );
        }
        card = card.child(line(
            "Show a message",
            "",
            self.toggle(&format!("message:{index}"), message, move |view, on, cx| {
                view.inputs.clear();
                if on {
                    view.messages.insert(index);
                } else {
                    view.messages.remove(&index);
                }
                view.change(cx, |rule| {
                    let main = format!("{{{}}}", names::blanks_for(rule)[0]);
                    let action = action_mut(rule, index);
                    action.title = if on { names::to_saved(&main) } else { String::new() };
                    action.body.clear();
                });
            }, cx),
        ));
        let mut texts: Vec<String> = Vec::new();
        if message {
            let title = format!("title:{index}");
            // Notifications have one line. A file's second line only shows without a first.
            let shown = if action.title.is_empty() { &action.body } else { &action.title };
            card = card
                .child(line("Text", "", self.input(
                    &title,
                    "Nothing",
                    names::to_shown(shown),
                    move |view, text, cx| {
                        let text = names::to_saved(text);
                        view.change(cx, |rule| {
                            let action = action_mut(rule, index);
                            action.title = text;
                            action.body.clear();
                        })
                    },
                    cx,
                ).w(px(380.))))
                .child(line("Stays for", "", self.number(
                    &format!("duration:{index}"),
                    action.duration as f64 / 1000.,
                    (1., 600., 0.5),
                    "seconds",
                    move |rule, value| action_mut(rule, index).duration = (value * 1000.).round() as u64,
                    cx,
                )));
            texts.push(title);
        }
        let kind = match &action.sound {
            None => SoundKind::None,
            Some(Sound::Speech { .. }) => SoundKind::Speech,
            Some(Sound::Beeps(_)) => SoundKind::Beeps,
            Some(Sound::Music { .. }) => SoundKind::Music,
        };
        card = card.child(line(
            "Sound",
            "",
            self.choice(
                &format!("sound:{index}"),
                Some(kind),
                &[
                    (SoundKind::None, "None"),
                    (SoundKind::Speech, "Voice"),
                    (SoundKind::Beeps, "Beeps"),
                    (SoundKind::Music, "Sound file"),
                ],
                move |view, kind, cx| {
                    view.inputs.clear();
                    view.change(cx, |rule| {
                        let main = format!("{{{}}}", names::blanks_for(rule)[0]);
                        action_mut(rule, index).sound = match kind {
                            SoundKind::None => None,
                            SoundKind::Speech => Some(Sound::Speech {
                                text: names::to_saved(&main),
                                gender: "Female".into(),
                                age: "Adult".into(),
                                culture: "en-US".into(),
                                position: 0,
                                volume: 80,
                                rate: 0,
                            }),
                            SoundKind::Beeps => Some(Sound::Beeps(vec![(880, 150)])),
                            SoundKind::Music => {
                                Some(Sound::Music { file: String::new(), volume: 80, duration: 3000 })
                            }
                        };
                    });
                },
                cx,
            ),
        ));
        match action.sound.clone() {
            Some(Sound::Speech { text, gender, volume, rate, .. }) => {
                let say = format!("say:{index}");
                card = card
                    .child(line("Says", "", self.input(
                        &say,
                        "Nothing",
                        names::to_shown(&text),
                        move |view, text, cx| {
                            let text = names::to_saved(text);
                            view.change(cx, |rule| {
                                if let Some(Sound::Speech { text: say, .. }) = &mut action_mut(rule, index).sound {
                                    *say = text;
                                }
                            })
                        },
                        cx,
                    ).w(px(380.))))
                    .child(line("Voice", "", self.choice(
                        &format!("gender:{index}"),
                        ["Female", "Male"].iter().position(|known| known.eq_ignore_ascii_case(&gender)),
                        &[(0, "Female"), (1, "Male")],
                        move |view, pick, cx| {
                            view.change(cx, |rule| {
                                if let Some(Sound::Speech { gender, .. }) = &mut action_mut(rule, index).sound {
                                    *gender = ["Female", "Male"][pick].into();
                                }
                            })
                        },
                        cx,
                    )))
                    .child(line("Speed", "0 is normal, 10 is the fastest, -10 the slowest.", self.number(
                        &format!("rate:{index}"),
                        rate.into(),
                        (-10., 10., 1.),
                        "",
                        move |rule, value| {
                            if let Some(Sound::Speech { rate, .. }) = &mut action_mut(rule, index).sound {
                                *rate = value as i32;
                            }
                        },
                        cx,
                    )))
                    .child(line("Volume", "", self.volume(index, volume, cx)));
                texts.push(say);
            }
            Some(Sound::Music { file, volume, duration }) => {
                card = card
                    .child(line("File", "", div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(self.input(
                            &format!("file:{index}"),
                            "No file yet",
                            file,
                            move |view, text, cx| {
                                let text = text.trim().trim_matches('"').to_owned();
                                view.change(cx, |rule| {
                                    if let Some(Sound::Music { file, .. }) = &mut action_mut(rule, index).sound {
                                        *file = text;
                                    }
                                })
                            },
                            cx,
                        ).w(px(270.)))
                        .child(
                            button(theme::quiet_button, format!("choose-file:{index}"))
                                .child("Choose…")
                                .on_click(cx.listener(move |view, _, _, cx| view.choose_file(index, cx))),
                        )))
                    .child(line("Play it for", "", self.number(
                        &format!("length:{index}"),
                        duration as f64 / 1000.,
                        (0.1, 600., 0.5),
                        "seconds",
                        move |rule, value| {
                            if let Some(Sound::Music { duration, .. }) = &mut action_mut(rule, index).sound {
                                *duration = (value * 1000.).round() as u64;
                            }
                        },
                        cx,
                    )))
                    .child(line("Volume", "", self.volume(index, volume, cx)));
            }
            Some(Sound::Beeps(beeps)) => {
                for (at, (pitch, length)) in beeps.into_iter().enumerate() {
                    card = card.child(self.beep_row(index, at, pitch, length, cx));
                }
                let add = |key: &'static str, label: &'static str, beep: (u32, u32)| {
                    button(theme::quiet_button, format!("{key}:{index}"))
                        .child(theme::glyph("plus", 13., theme::MUTED))
                        .child(label)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.change(cx, |rule| {
                                if let Some(Sound::Beeps(beeps)) = &mut action_mut(rule, index).sound {
                                    beeps.push(beep);
                                }
                            })
                        }))
                };
                let beep = add("add-beep", "Add a beep", (880, 150));
                let pause = add("add-pause", "Add a pause", (0, 500));
                card = card.child(div().flex().gap(px(8.)).child(beep).child(pause));
            }
            None => {}
        }
        if !texts.is_empty() {
            let mut blanks = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .child(hint("Fills itself in:"));
            for blank in names::blanks_for(rule) {
                let texts = texts.clone();
                blanks = blanks.child(
                    button(theme::quiet_button, format!("blank:{index}:{blank}"))
                        .h(px(24.))
                        .px(px(8.))
                        .text_size(px(12.))
                        .child(blank)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.insert_blank(&texts, blank, window, cx)
                        })),
                );
            }
            card = card
                .child(blanks)
                .child(hint("Click one to add it to the text you are writing."));
        }
        card
    }
    fn volume(&mut self, index: usize, volume: u16, cx: &mut Context<Self>) -> Div {
        self.number(
            &format!("volume:{index}"),
            volume.into(),
            (0., 100., 10.),
            "%",
            move |rule, value| {
                if let Some(Sound::Speech { volume, .. } | Sound::Music { volume, .. }) =
                    &mut action_mut(rule, index).sound
                {
                    *volume = value as u16;
                }
            },
            cx,
        )
    }
    fn beep_row(&mut self, index: usize, at: usize, pitch: u32, length: u32, cx: &mut Context<Self>) -> Div {
        let beep = move |rule: &mut Rule, change: &dyn Fn(&mut (u32, u32))| {
            if let Some(Sound::Beeps(beeps)) = &mut action_mut(rule, index).sound {
                if let Some(beep) = beeps.get_mut(at) {
                    change(beep);
                }
            }
        };
        let mut row = div().flex().items_center().gap(px(8.));
        if pitch > 0 {
            row = row.child(self.number(
                &format!("pitch:{index}:{at}"),
                pitch.into(),
                (37., 20000., 50.),
                "Hz",
                move |rule, value| beep(rule, &|beep| beep.0 = value as u32),
                cx,
            ));
        }
        row = row
            .child(self.number(
                &format!("beep:{index}:{at}"),
                f64::from(length) / 1000.,
                (0.01, 600., 0.05),
                "seconds",
                move |rule, value| beep(rule, &|beep| beep.1 = (value * 1000.).round() as u32),
                cx,
            ))
            .child(remove(&format!("remove-beep:{index}:{at}")).on_click(cx.listener(
                move |view, _, _, cx| {
                    view.inputs.clear();
                    view.change(cx, |rule| {
                        if let Some(Sound::Beeps(beeps)) = &mut action_mut(rule, index).sound {
                            beeps.remove(at);
                        }
                    });
                },
            )));
        line(if pitch > 0 { "Beep" } else { "Pause" }, "", row)
    }
    fn choose_file(&mut self, index: usize, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose a sound file".into()),
        });
        // The answer can come after another alert was opened.
        let (class, selected) = (self.class, self.selected);
        cx.spawn(async move |view, cx| {
            let Ok(Ok(Some(paths))) = picked.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = view.update(cx, |view, cx| {
                if (view.class, view.selected) != (class, selected) {
                    return;
                }
                view.inputs.remove(&format!("file:{index}"));
                view.change(cx, |rule| {
                    if let Some(Sound::Music { file, .. }) = &mut action_mut(rule, index).sound {
                        *file = path.to_string_lossy().into_owned();
                    }
                });
            });
        })
        .detach();
    }
    /// Adds a blank to the text that is being written, or else to the first one.
    fn insert_blank(&mut self, texts: &[String], blank: &str, window: &mut Window, cx: &mut Context<Self>) {
        let writing = texts.iter().find(|key| {
            self.inputs.get(*key).is_some_and(|input| input.read(cx).focus.is_focused(window))
        });
        let Some(input) = writing.or(texts.first()).and_then(|key| self.inputs.get(key)).cloned() else {
            return;
        };
        input.update(cx, |input, cx| {
            let mut text = input.text.clone();
            if !text.is_empty() && !text.ends_with(' ') {
                text.push(' ');
            }
            text.push_str(&format!("{{{blank}}}"));
            input.set_text(text, cx);
            input.focus.focus(window, cx);
        });
    }
    /// What most alerts never need.
    fn more_card(&mut self, rule: &Rule, cx: &mut Context<Self>) -> Div {
        let header = button(theme::quiet_button, "more".into())
            .child(if self.more { "Fewer options" } else { "More options" })
            .child(theme::glyph(if self.more { "chevron-up" } else { "chevron-down" }, 13., theme::MUTED))
            .on_click(cx.listener(|view, _, _, cx| {
                view.more = !view.more;
                cx.notify();
            }));
        let mut all = div().flex().flex_col().gap(px(12.)).child(div().flex().child(header));
        if !self.more {
            return all;
        }
        let mut quiet = card("When should it stay quiet?");
        if rule.trigger != Trigger::Afk {
            quiet = quiet.child(field("It works while", self.choice(
                "ingame",
                Some(rule.ingame),
                &[(true, "I'm in the game"), (false, "Another window is open")],
                |view, pick, cx| view.change(cx, |rule| rule.ingame = pick),
                cx,
            )));
        }
        if matches!(rule.trigger, Trigger::Added | Trigger::Removed) {
            quiet = quiet.child(line(
                "Also outside of fights",
                "",
                self.toggle("out-of-combat", rule.out_of_combat, |view, on, cx| {
                    view.change(cx, |rule| rule.out_of_combat = on)
                }, cx),
            ));
        }
        if self.class == 0 || !rule.ignore_classes.is_empty() {
            let mut classes = div().flex().flex_wrap().gap(px(5.));
            for class in 1..=13 {
                let name = presentation::class_name(class);
                let quiet = rule.ignore_classes.iter().any(|ignored| ignored == name);
                classes = classes.child(
                    button(|id, s| theme::segment(id, quiet, s), format!("quiet:{name}"))
                        .border_1()
                        .border_color(theme::alpha(if quiet { theme::ACCENT } else { 0xffffff }, if quiet { 0.6 } else { 0.12 }))
                        .child(name)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.change(cx, |rule| {
                                if quiet {
                                    rule.ignore_classes.retain(|ignored| ignored != name);
                                } else {
                                    rule.ignore_classes.push(name.into());
                                }
                            })
                        })),
                );
            }
            quiet = quiet.child(field("Not when I play", classes));
        }
        let mut places = div().flex().flex_wrap().items_center().gap(px(8.));
        for (index, entry) in self.names.chosen_places(rule).into_iter().enumerate() {
            let gone: Vec<Place> = entry.keys.clone();
            places = places.child(chip(&format!("place:{index}"), &entry.name, "", None).child(
                remove(&format!("remove-place:{index}")).on_click(cx.listener(move |view, _, _, cx| {
                    view.change(cx, |rule| rule.blacklist.retain(|place| !gone.contains(place)))
                })),
            ));
        }
        places = places.child(
            button(theme::accent_button, "pick-place".into())
                .child(theme::glyph("plus", 13., theme::ACCENT))
                .child("Add a dungeon or boss")
                .on_click(cx.listener(|view, _, window, cx| view.open_picker(Picker::Place, window, cx))),
        );
        quiet = quiet.child(field("Not in these dungeons", places));
        if self.picker == Some(Picker::Place) {
            quiet = quiet.child(self.picker_panel(Picker::Place, false, cx));
        }

        let mut rest = card("Fine-tuning").child(line(
            "Importance",
            "When several go off at once, the highest number comes first.",
            self.number(
                "priority",
                rule.priority.into(),
                (-100., 100., 1.),
                "",
                |rule, value| rule.priority = value as i32,
                cx,
            ),
        ));
        if !matches!(rule.trigger, Trigger::Afk | Trigger::Cooldown) {
            for (index, entry) in self.names.chosen_buffs(rule).into_iter().enumerate() {
                let stacks = entry.keys.iter().filter_map(|id| rule.ids.get(id)).max().copied().unwrap_or(0);
                let ids = entry.keys;
                rest = rest.child(line(
                    &format!("Stacks of {}", entry.name),
                    if index == 0 { "Goes off from this many. 0: any." } else { "" },
                    self.number(
                        &format!("stacks:{index}"),
                        stacks.into(),
                        (0., 999., 1.),
                        "",
                        move |rule, value| {
                            for id in &ids {
                                if let Some(stack) = rule.ids.get_mut(id) {
                                    *stack = value as i32;
                                }
                            }
                        },
                        cx,
                    ),
                ));
            }
        }
        for (index, action) in rule.actions.iter().enumerate() {
            let Some(Sound::Speech { age, culture, .. }) = &action.sound else { continue };
            const AGES: [&str; 4] = ["Child", "Teen", "Adult", "Senior"];
            rest = rest
                .child(line("Voice age", "Used if Windows has such a voice.", self.choice(
                    &format!("age:{index}"),
                    AGES.iter().position(|known| known.eq_ignore_ascii_case(age)),
                    &[(0, "Child"), (1, "Teen"), (2, "Adult"), (3, "Senior")],
                    move |view, pick, cx| {
                        view.change(cx, |rule| {
                            if let Some(Sound::Speech { age, .. }) = &mut action_mut(rule, index).sound {
                                *age = AGES[pick].into();
                            }
                        })
                    },
                    cx,
                )))
                .child(line("Voice language", "For example en-US, de-DE or fr-FR.", self.input(
                    &format!("culture:{index}"),
                    "en-US",
                    culture.clone(),
                    move |view, text, cx| {
                        let text = text.trim().to_owned();
                        view.change(cx, |rule| {
                            if let Some(Sound::Speech { culture, .. }) = &mut action_mut(rule, index).sound {
                                *culture = text;
                            }
                        })
                    },
                    cx,
                ).w(px(110.))));
        }
        rest = rest.child(div().flex().child(
            button(theme::quiet_button, "add-action".into())
                .child(theme::glyph("plus", 13., theme::MUTED))
                .child("Add another message or sound")
                .on_click(cx.listener(|view, _, _, cx| {
                    view.change(cx, |rule| {
                        action_mut(rule, 0);
                        let mut action = blank_action();
                        action.title = names::to_saved(&format!("{{{}}}", names::blanks_for(rule)[0]));
                        rule.actions.push(action);
                    })
                })),
        ));
        all = all.child(quiet).child(rest);
        all
    }
    fn bottom_bar(&mut self, cx: &mut Context<Self>) -> Div {
        let picked = self.selected < self.rules.rules.len();
        let (text, tint) = match &self.status {
            Some(Ok(text)) => (text.clone(), theme::GOOD),
            Some(Err(text)) => (text.clone(), theme::WARN),
            None if self.unsaved => ("Saving…".to_owned(), theme::FAINT),
            None => ("Changes save by themselves.".to_owned(), theme::FAINT),
        };
        let undo = self.deleted.is_some().then(|| {
            button(theme::accent_button, "undo".into())
                .child("Undo delete")
                .on_click(cx.listener(|view, _, _, cx| view.undo_delete(cx)))
        });
        div()
            .h(px(56.))
            .flex_shrink_0()
            .px(px(18.))
            .flex()
            .items_center()
            .gap(px(8.))
            .border_t_1()
            .border_color(theme::alpha(0xffffff, 0.08))
            .when(picked, |bar| {
                bar.child(
                    button(theme::primary_button, "try".into())
                        .child(theme::glyph("play", 13., theme::ON_ACCENT))
                        .child("Try it")
                        .on_click(cx.listener(|view, _, _, cx| view.try_it(cx))),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(6.))
                    .truncate()
                    .text_size(px(12.5))
                    .text_color(rgb(tint))
                    .child(text),
            )
            .children(undo)
            .when(picked, |bar| {
                bar.child(
                    button(theme::quiet_button, "duplicate".into())
                        .child(theme::glyph("copy", 14., theme::MUTED))
                        .child("Make a copy")
                        .on_click(cx.listener(|view, _, _, cx| {
                            if let Some(rule) = view.rules.rules.get(view.selected).cloned() {
                                view.add(rule, view.selected + 1, cx);
                            }
                        })),
                )
                .child(
                    button(theme::quiet_button, "delete".into())
                        .text_color(rgb(theme::BAD))
                        .child(theme::glyph("trash", 14., theme::BAD))
                        .child("Delete")
                        .on_click(cx.listener(|view, _, _, cx| view.delete(cx))),
                )
            })
    }
}
fn blank_action() -> Notify {
    Notify {
        title: String::new(),
        body: String::new(),
        duration: 3000,
        sound: None,
        icon: String::new(),
        priority: 5,
        whisper: String::new(),
    }
}
fn new_rule() -> Rule {
    let mut action = blank_action();
    action.title = "{abnormality_name}".into();
    Rule {
        active: true,
        ingame: true,
        priority: 5,
        out_of_combat: false,
        ignore_classes: vec![],
        blacklist: vec![],
        ids: BTreeMap::new(),
        types: vec![],
        target: Target::SelfPlayer,
        trigger: Trigger::Added,
        remaining: 0,
        rewarn: 5,
        skill: 0,
        only_reset: true,
        actions: vec![action],
    }
}
/// The alert's message and sound number `index`. An alert without any gets an empty one.
fn action_mut(rule: &mut Rule, index: usize) -> &mut Notify {
    while rule.actions.len() <= index {
        rule.actions.push(blank_action());
    }
    &mut rule.actions[index]
}
/// A button of the given style that the click test can find by its name.
fn button(style: impl Fn(SharedString, f32) -> Stateful<Div>, id: String) -> Stateful<Div> {
    let name = id.clone();
    style(id.into(), 1.).debug_selector(move || name)
}
fn remove(id: &str) -> Stateful<Div> {
    button(theme::icon_button, id.to_owned())
        .size(px(22.))
        .child(theme::glyph("close", 11., theme::MUTED))
}
fn hint(text: impl Into<SharedString>) -> Div {
    div().text_size(px(12.)).text_color(rgb(theme::FAINT)).child(text.into())
}
fn card(title: &'static str) -> Div {
    div()
        .flex_shrink_0()
        .p(px(16.))
        .rounded(px(12.))
        .bg(theme::alpha(0xffffff, 0.03))
        .border_1()
        .border_color(theme::alpha(0xffffff, 0.08))
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(title))
}
/// A question with its answers below it.
fn field(label: &'static str, control: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .items_start()
        .gap(px(6.))
        .child(div().text_size(px(12.5)).text_color(rgb(theme::MUTED)).child(label))
        .child(control)
}
/// A setting with its control on the right.
fn line(label: &str, note: &'static str, control: impl IntoElement) -> Div {
    div()
        .min_h(px(32.))
        .flex()
        .items_center()
        .gap(px(12.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().truncate().child(label.to_owned()))
                .when(!note.is_empty(), |label| label.child(hint(note))),
        )
        .child(control)
}
fn tile(icon: &str, trigger: &Trigger, pixels: f32) -> Div {
    if !icon.is_empty() {
        return skill_image(icon, pixels);
    }
    let glyph = if *trigger == Trigger::Afk { "minimize" } else { "alert" };
    div()
        .size(px(pixels))
        .flex_shrink_0()
        .rounded_full()
        .bg(theme::alpha(theme::ACCENT, 0.16))
        .flex()
        .items_center()
        .justify_center()
        .child(theme::glyph(glyph, pixels * 0.5, theme::ACCENT))
}
fn chip(id: &str, name: &str, icon: &str, note: Option<String>) -> Div {
    let id = id.to_owned();
    div()
        .debug_selector(move || id)
        .h(px(32.))
        .pl(px(if icon.is_empty() { 12. } else { 5. }))
        .pr(px(4.))
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(7.))
        .rounded_full()
        .bg(theme::alpha(0xffffff, 0.07))
        .when(!icon.is_empty(), |chip| chip.child(skill_image(icon, 22.)))
        .child(div().max_w(px(260.)).truncate().child(name.to_owned()))
        .children(note.map(hint))
}
fn result<K>(id: &str, entry: &Entry<K>) -> Stateful<Div> {
    let name = id.to_owned();
    div()
        .id(SharedString::from(id.to_owned()))
        .debug_selector(move || name)
        .flex_shrink_0()
        .px(px(8.))
        .py(px(6.))
        .rounded(px(7.))
        .flex()
        .items_center()
        .gap(px(10.))
        .cursor_pointer()
        .hover(|style| style.bg(theme::alpha(theme::ACCENT, 0.14)))
        .when(!entry.icon.is_empty(), |row| row.child(skill_image(&entry.icon, 28.)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(entry.name.clone()))
                .when(!entry.about.is_empty(), |text| text.child(hint(entry.about.clone()).truncate())),
        )
}
impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = crate::meter_window::apply_interactive(window);
        let mut classes = div().flex().flex_wrap().gap(px(4.));
        for class in 0..=13 {
            let name = if class == 0 { "All classes" } else { presentation::class_name(class) };
            classes = classes.child(
                button(|id, s| theme::segment(id, self.class == class, s), format!("class:{class}"))
                    .h(px(28.))
                    .px(px(8.))
                    .child(name)
                    .on_click(cx.listener(move |view, _, _, cx| view.show_class(class, cx))),
            );
        }
        let mut list = div()
            .id("event-list")
            .track_scroll(&self.list)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(6.))
            .flex()
            .flex_col()
            .gap(px(2.));
        for (index, rule) in self.rules.rules.iter().enumerate() {
            list = list.child(self.list_row(index, rule, cx));
        }
        if self.rules.rules.is_empty() {
            list = list.child(hint("No alerts here yet. Press New alert to make one.").p(px(12.)));
        }
        let mut editor = div()
            // Each alert opens at its top.
            .id(("event-fields", self.selected))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(18.))
            .flex()
            .flex_col()
            .gap(px(12.));
        if let Some(rule) = self.rules.rules.get(self.selected).cloned() {
            let summary = names::summary(&rule, &self.names, self.class_name());
            let selected = self.selected;
            editor = editor.child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .child(tile(&summary.icon, &rule.trigger, 46.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(17.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(summary.title),
                            )
                            .child(div().text_color(rgb(theme::MUTED)).child(summary.sentence)),
                    )
                    .child(self.toggle("active", rule.active, move |view, on, cx| {
                        view.change_at(selected, cx, |rule| rule.active = on)
                    }, cx)),
            );
            editor = editor.child(self.when_card(&rule, cx));
            for index in 0..rule.actions.len().max(1) {
                editor = editor.child(self.action_card(&rule, index, cx));
            }
            editor = editor.child(self.more_card(&rule, cx));
        } else {
            editor = editor.child(hint("Pick an alert on the left, or make a new one."));
        }
        let on = self.rules.rules.iter().filter(|rule| rule.active).count();
        let window = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme::SURFACE))
            .text_color(rgb(theme::INK))
            .font_family("Segoe UI")
            .text_size(px(13.))
            .border_1()
            .border_color(theme::alpha(0xffffff, 0.1))
            .child(theme::title_bar("close-events", "Alerts", 1.))
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(10.))
                    .py(px(8.))
                    .border_b_1()
                    .border_color(theme::alpha(0xffffff, 0.08))
                    .child(classes),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .w(px(300.))
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .border_r_1()
                            .border_color(theme::alpha(0xffffff, 0.08))
                            .child(
                                div()
                                    .h(px(48.))
                                    .flex_shrink_0()
                                    .pl(px(16.))
                                    .pr(px(10.))
                                    .flex()
                                    .items_center()
                                    .child(
                                        div()
                                            .flex_1()
                                            .text_color(rgb(theme::MUTED))
                                            .child(format!("{on} of {} on", self.rules.rules.len())),
                                    )
                                    .child(
                                        button(theme::accent_button, "add".into())
                                            .child(theme::glyph("plus", 13., theme::ACCENT))
                                            .child("New alert")
                                            .on_click(cx.listener(|view, _, _, cx| {
                                                view.add(new_rule(), view.rules.rules.len(), cx)
                                            })),
                                    ),
                            )
                            .child(list),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(editor)
                            .child(self.bottom_bar(cx)),
                    ),
            );
        // Every search shows other icons. They go with the window.
        gpui::image_cache(gpui::retain_all("pictures")).size_full().child(window)
    }
}
#[cfg(all(test, feature = "ui-verify"))]
mod tests {
    use super::*;
    use std::{fs, path::{Path, PathBuf}};

    struct Page {
        window: WindowHandle<Editor>,
        view: gpui::VisualTestContext,
        controller: Arc<Mutex<Controller>>,
        app: gpui::TestAppContext,
        root: PathBuf,
    }
    impl Page {
        fn open(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("toolbox-alerts-{name}-{}", std::process::id()));
            let release = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release");
            let module = root.join("modules/shinra-meter-asura");
            let shipped = release.join("modules/shinra-meter-asura");
            let events = "resources/config/events";
            fs::create_dir_all(module.join(events)).unwrap();
            for file in ["profile.json", "camera-control.json", "module-catalog.json", "desktop-ui.json"] {
                fs::copy(release.join("defaults").join(file), root.join(file)).unwrap();
            }
            fs::copy(shipped.join("config.json"), module.join("config.json")).unwrap();
            for file in fs::read_dir(shipped.join(events)).unwrap() {
                let file = file.unwrap();
                fs::copy(file.path(), module.join(events).join(file.file_name())).unwrap();
            }
            crate::meter_events_names::tests::write_data(&module.join("resources/data"));
            let controller = Arc::new(Mutex::new(Controller::open(&root).unwrap()));
            // Nothing here may make a sound.
            {
                let controller = controller.lock().unwrap();
                let mut preferences = controller.meter_preferences().unwrap();
                preferences.advanced.mute_sound = true;
                controller.set_meter_preferences(0, preferences).unwrap();
            }
            let app = gpui::TestAppContext::single();
            let window = app.update(|cx| Editor::open_at(controller.clone(), 0, 0, true, cx)).unwrap();
            let view = gpui::VisualTestContext::from_window(window.into(), &app);
            view.simulate_resize(size(px(1000.), px(2600.)));
            view.run_until_parked();
            Page { window, view, controller, app, root }
        }
        fn has(&mut self, key: &str) -> bool {
            self.view.update(|window, cx| {
                let _ = window.draw(cx);
            });
            let key: &'static str = Box::leak(key.to_owned().into_boxed_str());
            self.view.debug_bounds(key).is_some()
        }
        fn click(&mut self, key: &str) {
            assert!(self.has(key), "{key} is not in the window");
            let key: &'static str = Box::leak(key.to_owned().into_boxed_str());
            let place = self.view.debug_bounds(key).unwrap().center();
            self.view.simulate_click(place, gpui::Modifiers::default());
            self.view.run_until_parked();
        }
        fn type_into(&mut self, key: &str, text: &str) {
            self.click(key);
            self.view.simulate_keystrokes("ctrl-a");
            self.view.simulate_input(text);
            self.view.run_until_parked();
        }
        fn state<T>(&mut self, read: impl FnOnce(&Editor) -> T) -> T {
            self.window.update(&mut self.view.cx, |view, _, _| read(view)).unwrap()
        }
        fn file(&self, class: u8) -> Vec<Rule> {
            self.controller.lock().unwrap().meter_rules(class).unwrap().rules
        }
        /// The selected alert as the meter reads it from the file.
        fn saved(&mut self) -> Rule {
            self.has("active");
            self.view.executor().advance_clock(SAVE_AFTER * 2);
            self.view.run_until_parked();
            let (class, selected, unsaved) =
                self.state(|view| (view.class, view.selected, view.unsaved));
            assert!(!unsaved);
            self.file(class)[selected].clone()
        }
    }
    impl Drop for Page {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
    fn text(rules: &[Rule]) -> String {
        serde_json::to_string(rules).unwrap()
    }

    #[test]
    fn looking_at_alerts_changes_no_file() {
        let mut page = Page::open("look");
        let folder = page.root.join("modules/shinra-meter-asura/resources/config/events");
        let read = || {
            let mut files: Vec<_> = fs::read_dir(&folder).unwrap().map(|file| file.unwrap().path()).collect();
            files.sort();
            files.into_iter().map(|file| fs::read(file).unwrap()).collect::<Vec<_>>()
        };
        let before = read();
        page.click("more");
        for class in 0..=13 {
            page.click(&format!("class:{class}"));
            for index in 0..page.file(class).len() {
                page.click(&format!("rule:{index}"));
                assert_eq!(page.state(|view| (view.class, view.selected)), (class, index));
            }
        }
        page.view.executor().advance_clock(SAVE_AFTER * 2);
        page.view.run_until_parked();
        assert_eq!(page.state(|view| view.status.clone()), None);
        assert!(before == read());
    }
    #[test]
    fn the_icons_do_not_outlive_the_window() {
        let mut page = Page::open("icons");
        page.has("active");
        let icons = page.state(|view| {
            let rules = view.rules.rules.iter();
            rules.map(|rule| names::summary(rule, &view.names, view.class_name()).icon).filter(|icon| !icon.is_empty()).collect::<BTreeSet<_>>()
        });
        assert!(!icons.is_empty());
        for icon in icons {
            let icon = gpui::Resource::Embedded(format!("shinra/icons/{icon}.png").into());
            assert!(!page.app.update(|cx| cx.has_asset::<gpui::ImgResourceLoader>(&icon)), "Kept by the app");
        }
    }
    #[test]
    fn every_control_in_the_alerts_window_does_its_job() {
        let mut page = Page::open("click");
        let shipped = page.file(0);
        // On and off, from the list and from the top.
        page.click("active:0");
        assert!(!page.saved().active);
        page.click("active");
        assert!(page.saved().active);
        assert_eq!(text(&page.file(0)), text(&shipped), "Only the switch was used");

        // A new alert from start to end.
        page.click("add");
        let new = shipped.len();
        assert_eq!(page.state(|view| view.selected), new);
        page.click("pick-buff");
        page.view.simulate_input("kaia");
        page.click("found:0");
        assert_eq!(page.saved().ids.into_keys().collect::<Vec<_>>(), [800300, 800301]);
        page.click("pick-buff");
        page.view.simulate_input("200700");
        page.click("found:0");
        assert!(page.has("buff:1"));
        page.click("remove-buff:1");
        assert_eq!(page.saved().ids.into_keys().collect::<Vec<_>>(), [200700], "Kaia's Shield is gone");
        for (label, target) in [
            ("Party", Target::Party),
            ("Party, not me", Target::PartySelfExcluded),
            ("Any boss", Target::Boss),
            ("Boss I'm hitting", Target::MyBoss),
            ("Me", Target::SelfPlayer),
        ] {
            page.click(&format!("on={label}"));
            assert_eq!(page.saved().target, target);
        }
        for (label, trigger) in [
            ("Ends", Trigger::Removed),
            ("Is missing", Trigger::MissingDuringFight),
            ("Is running out", Trigger::Ending),
        ] {
            page.click(&format!("when={label}"));
            assert_eq!(page.saved().trigger, trigger);
        }
        page.type_into("remaining", "42");
        assert_eq!(page.saved().remaining, 42);
        page.click("remaining+");
        assert_eq!(page.saved().remaining, 47);
        page.click("rewarn-");
        assert_eq!(page.saved().rewarn, 4);
        page.click("pick-buff");
        page.view.simulate_input("crystal");
        page.click("crystal");
        assert_eq!(page.saved().types, ["CrystalBind", "CCrystalBind"]);
        page.click("remove-kind:0");
        assert!(page.saved().types.is_empty());

        // The message.
        page.type_into("title:0", "Watch out");
        page.click("blank:0:time left");
        assert_eq!(page.saved().actions[0].title, "Watch out {time_left}");
        page.click("duration:0+");
        assert_eq!(page.saved().actions[0].duration, 3500);

        // Sounds.
        page.click("sound:0=Voice");
        page.type_into("say:0", "now");
        page.click("blank:0:buff");
        let saved = page.saved();
        let Some(Sound::Speech { text: say, .. }) = &saved.actions[0].sound else { panic!() };
        assert_eq!(say, "now {abnormality_name}", "It goes to the text being written");
        assert_eq!(saved.actions[0].title, "Watch out {time_left}");
        page.type_into("say:0", "Run");
        page.click("gender:0=Male");
        page.click("rate:0+");
        page.click("volume:0-");
        let Some(Sound::Speech { text: say, gender, rate, volume, .. }) = page.saved().actions[0].sound.clone() else {
            panic!()
        };
        assert_eq!((say.as_str(), gender.as_str(), rate, volume), ("Run", "Male", 1, 70));
        page.click("more");
        page.click("age:0=Senior");
        page.type_into("culture:0", "de-DE");
        let Some(Sound::Speech { age, culture, .. }) = page.saved().actions[0].sound.clone() else { panic!() };
        assert_eq!((age.as_str(), culture.as_str()), ("Senior", "de-DE"));
        page.click("sound:0=Beeps");
        page.click("add-pause:0");
        page.click("add-beep:0");
        page.click("pitch:0:0+");
        page.click("beep:0:1-");
        page.click("remove-beep:0:2");
        let Some(Sound::Beeps(beeps)) = page.saved().actions[0].sound.clone() else { panic!() };
        assert_eq!(beeps, [(930, 150), (0, 450)]);
        page.click("sound:0=Sound file");
        page.type_into("file:0", "ElinuDance.mp3");
        page.click("length:0+");
        page.click("volume:0+");
        let Some(Sound::Music { file, volume, duration }) = page.saved().actions[0].sound.clone() else { panic!() };
        assert_eq!((file.as_str(), volume, duration), ("ElinuDance.mp3", 90, 3500));
        page.click("sound:0=None");
        assert!(page.saved().actions[0].sound.is_none());

        // The other options.
        page.click("ingame=Another window is open");
        assert!(!page.saved().ingame);
        page.click("quiet:Priest");
        page.click("quiet:Mystic");
        page.click("quiet:Priest");
        assert_eq!(page.saved().ignore_classes, ["Mystic"]);
        page.click("pick-place");
        page.view.simulate_input("ghillie");
        page.click("found:0");
        assert_eq!(page.saved().blacklist, [(713, -1), (813, -1)]);
        page.click("remove-place:0");
        assert!(page.saved().blacklist.is_empty());
        page.click("priority+");
        page.click("stacks:0+");
        let saved = page.saved();
        assert_eq!((saved.priority, saved.ids[&200700]), (6, 1));
        page.click("when=Starts");
        page.click("out-of-combat");
        assert!(page.saved().out_of_combat);
        page.click("add-action");
        assert_eq!(page.saved().actions.len(), 2);
        page.click("remove-action:1");
        assert_eq!(page.saved().actions.len(), 1);
        page.click("message:0");
        assert_eq!(page.saved().actions[0].title, "");
        assert!(!page.has("title:0"));
        page.click("try");
        assert!(page.state(|view| view.status.clone()).unwrap().is_err(), "There is nothing to try");
        page.click("message:0");
        assert_eq!(page.saved().actions[0].title, "{abnormality_name}");
        // An erased text keeps its box, so that a new one can be written.
        page.type_into("title:0", "x");
        page.view.simulate_keystrokes("backspace");
        assert!(page.has("title:0"));
        page.view.simulate_input("Again");
        assert_eq!(page.saved().actions[0].title, "Again");

        // Skills and the background alert.
        page.click("when=Skill reset");
        page.click("pick-skill");
        page.view.simulate_input("point");
        page.click("found:0");
        assert_eq!(page.saved().skill, 40800);
        page.click("only-reset");
        assert!(!page.saved().only_reset);
        page.click("remove-skill");
        assert_eq!(page.saved().skill, 0);
        page.click("when=Game in background");
        assert_eq!(page.saved().trigger, Trigger::Afk);
        assert!(!page.has("on=Me") && !page.has("ingame=I'm in the game"));

        // Copy, delete, undo, and a sample on screen.
        page.click("duplicate");
        assert_eq!(page.state(|view| (view.selected, view.rules.rules.len())), (new + 1, new + 2));
        page.click("delete");
        assert_eq!(page.state(|view| view.rules.rules.len()), new + 1);
        page.click("undo");
        assert_eq!(page.state(|view| (view.selected, view.rules.rules.len())), (new + 1, new + 2));
        let windows = page.app.windows().len();
        page.click("try");
        assert_eq!(page.app.windows().len(), windows + 1);
        page.click("delete");
        page.click("delete");
        page.saved();
        assert_eq!(text(&page.file(0)), text(&shipped), "The other alerts are as they were");

        // Leaving at once still saves.
        page.click("active:1");
        page.click("class:7");
        assert!(!page.file(0)[1].active);
        page.click("active:0");
        let active = page.state(|view| view.rules.rules[0].active);
        page.window.update(&mut page.view.cx, |_, window, _| window.remove_window()).unwrap();
        page.view.run_until_parked();
        assert_eq!(page.file(7)[0].active, active);
    }
}
