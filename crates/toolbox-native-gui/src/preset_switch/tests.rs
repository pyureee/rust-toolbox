//! Clicks through both windows and looks at what they ask the mod for.
use super::{editor::hotkey, pages, *};
use crate::mod_overlays::sample_presets;
use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext};
use serde_json::{json, Value};
// GPUI has one of its own.
use std::prelude::v1::test;
use toolbox_native::{
    preset_switch::{options, Action, Scope, Source, ID, SETTINGS},
    settings::Settings,
};

struct Test {
    root: std::path::PathBuf,
    screen: Arc<Screen>,
    presets: Entity<Presets>,
    app: TestAppContext,
}
impl Test {
    fn new(change: impl FnOnce(&mut Value)) -> Self {
        static MADE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let nth = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("toolbox-preset-windows-{}-{nth}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let mut file: Value = serde_json::from_str(SETTINGS).unwrap();
        change(&mut file["data"]);
        std::fs::write(root.join("config.json"), file.to_string()).unwrap();
        let settings = Settings::load(&root.join("config.json"), ID).unwrap();
        let screen = Screen::sample(settings, sample_presets());
        let app = TestAppContext::single();
        let presets = app.update(|cx| {
            let presets = Presets::new(screen.clone(), false, cx);
            presets.update(cx, |presets, cx| presets.refresh(cx));
            presets
        });
        let test = Self { root, screen, presets, app };
        // Everything can be clicked. A test's window doesn't take the size of its content.
        test.bar().simulate_resize(size(px(600.), px(200.)));
        test.manager().simulate_resize(size(px(800.), px(2600.)));
        test
    }
    fn bar(&self) -> VisualTestContext {
        let window = self.app.update(|cx| self.presets.read(cx).bar).unwrap();
        VisualTestContext::from_window(window.into(), &self.app)
    }
    fn manager(&self) -> VisualTestContext {
        let window = self.app.update(|cx| self.presets.read(cx).manager).unwrap();
        VisualTestContext::from_window(window.into(), &self.app)
    }
    fn click_in(cx: &mut VisualTestContext, name: &str) {
        cx.run_until_parked();
        let bounds = cx.debug_bounds(Box::leak(name.to_owned().into_boxed_str())).unwrap_or_else(|| panic!("no {name}"));
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.run_until_parked();
    }
    /// Clicks something in the manager, and returns what it asked for.
    fn click(&self, name: &str) -> Vec<Action> {
        Self::click_in(&mut self.manager(), name);
        self.screen.take_actions()
    }
    fn click_bar(&self, name: &str) -> Vec<Action> {
        Self::click_in(&mut self.bar(), name);
        self.screen.take_actions()
    }
    fn wait(&self, milliseconds: u64) {
        self.app.executor().advance_clock(std::time::Duration::from_millis(milliseconds));
        self.app.run_until_parked();
    }
}
impl Drop for Test {
    fn drop(&mut self) {
        let presets = self.presets.clone();
        self.app.update(|cx| presets.update(cx, |presets, cx| presets.close(cx)));
        self.app.run_until_parked();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
fn set(key: &'static str, value: impl Into<Value>) -> Vec<Action> {
    vec![Action::Set(key.into(), value.into())]
}

#[test]
fn the_bar_switches_presets_and_has_its_tools() {
    let test = Test::new(|_| ());
    assert_eq!(test.click_bar("bar dps"), [Action::Apply("dps".into(), Source::Bar)]);
    // The same button again right away is one click that came twice.
    assert_eq!(test.click_bar("bar dps"), []);
    assert_eq!(test.click_bar("bar tank"), [Action::Apply("tank".into(), Source::Bar)]);
    assert_eq!(test.click_bar("bar Lock"), set("gui.barLocked", true));
    assert_eq!(test.click_bar("bar Manager"), [Action::OpenManager]);
    assert_eq!(test.click_bar("bar Close"), [Action::CloseBar]);
    // In combat the button only looks different. The mod decides.
    let mut view = sample_presets();
    view.in_combat = true;
    test.screen.show(view);
    assert_eq!(test.click_bar("bar heal"), [Action::Apply("heal".into(), Source::Bar)]);
}
#[test]
fn letting_go_over_another_button_does_nothing() {
    let test = Test::new(|_| ());
    let mut bar = test.bar();
    bar.run_until_parked();
    let (tank, dps) = (bar.debug_bounds("bar tank").unwrap().center(), bar.debug_bounds("bar dps").unwrap().center());
    bar.simulate_mouse_down(tank, MouseButton::Left, Modifiers::default());
    bar.simulate_mouse_up(dps, MouseButton::Left, Modifiers::default());
    assert_eq!(test.screen.take_actions(), []);
    // Windows can lose the press, so a release alone counts.
    bar.simulate_mouse_up(dps, MouseButton::Left, Modifiers::default());
    assert_eq!(test.screen.take_actions(), [Action::Apply("dps".into(), Source::Bar)]);
}
#[test]
fn a_bar_without_buttons_opens_the_window() {
    let test = Test::new(|_| ());
    let mut view = sample_presets();
    view.presets.iter_mut().for_each(|preset| preset.on_bar = false);
    test.screen.show(view);
    test.app.update(|cx| test.presets.update(cx, |presets, cx| presets.refresh(cx)));
    assert_eq!(test.click_bar("bar empty"), [Action::OpenManager]);
}
#[test]
fn a_preset_can_be_switched_and_changed_from_its_card() {
    let test = Test::new(|_| ());
    assert_eq!(test.click("big dps"), [Action::Apply("dps".into(), Source::Manager)]);
    assert_eq!(test.click("chip tank talents"), [Action::Update("tank".into(), json!({"parts":{"talents":false}}))]);
    assert_eq!(test.click("chip dps crests"), [Action::Update("dps".into(), json!({"parts":{"crests":true}}))]);
    // An empty name only puts the cursor into the box.
    assert_eq!(test.click("save new"), []);
    test.manager().simulate_input("a name that is much too long");
    assert_eq!(test.click("save new"), [Action::Save("a name that is much too ".trim().into())]);
    assert_eq!(test.click("toggle bar"), [Action::ToggleBar]);
    assert_eq!(test.click("pin"), set("gui.managerOnTop", true));
    assert_eq!(test.click("close"), [Action::CloseManager]);
}
#[test]
fn the_editor_changes_everything_about_a_preset() {
    let test = Test::new(|data| data["customIcons"] = json!({"c-1":{"name":"Mine","svg":"<svg/>","tint":true}}));
    let update = |value: Value| vec![Action::Update("tank".into(), value)];
    assert_eq!(test.click("name tank"), []);
    assert_eq!(test.click("part servant"), update(json!({"parts":{"servant":false}})));
    assert_eq!(test.click("list 0"), []);
    assert_eq!(test.click("on bar"), update(json!({"showOnBar":false})));
    assert_eq!(test.click("clear key"), update(json!({"hotkey":""})));
    assert_eq!(test.click("color #6fe0a0"), update(json!({"color":"#6fe0a0"})));
    assert_eq!(test.click("color "), update(json!({"color":""})));
    assert_eq!(test.click("scope shared"), [Action::SetScope("tank".into(), Scope::Shared)]);
    assert_eq!(test.click("move up"), [Action::Move("tank".into(), false)]);
    assert_eq!(test.click("move down"), [Action::Move("tank".into(), true)]);
    // Icons: another group, then an own one.
    assert_eq!(test.click("icon sword").len() + test.click("icons 0").len(), 1);
    let own = toolbox_native::preset_switch::icons::GROUPS.len();
    assert_eq!(test.click(&format!("icons {own}")), []);
    assert_eq!(test.click("icon c-1"), update(json!({"icon":"c-1"})));
    let mut view = sample_presets();
    view.presets[0].icon = "c-1".into();
    test.screen.show(view);
    assert_eq!(test.click(&format!("icons {own}")), []);
    assert_eq!(test.click("tint"), [Action::TintIcon("c-1".into(), false)]);
    assert_eq!((test.click("delete icon"), test.click("delete icon")), (vec![], vec![Action::DeleteIcon("c-1".into())]));
    // Overwriting has to be confirmed, and not too late.
    assert_eq!(test.click("overwrite"), []);
    test.wait(2600);
    assert_eq!(test.click("overwrite"), []);
    assert_eq!(test.click("overwrite"), [Action::Save("tank".into())]);
    assert_eq!(test.click("copy"), [Action::Copy("tank".into())]);
    assert_eq!(test.click("name dps"), []);
    assert_eq!((test.click("delete"), test.click("delete")), (vec![], vec![Action::Delete("dps".into())]));
}
#[test]
fn a_key_is_taken_from_the_keyboard() {
    let test = Test::new(|_| ());
    test.click("name tank");
    test.click("key");
    let mut manager = test.manager();
    // A letter alone would be missing in the game's chat.
    manager.simulate_keystrokes("a");
    assert_eq!(test.screen.take_actions(), []);
    manager.simulate_keystrokes("ctrl-shift-f5");
    assert_eq!(test.screen.take_actions(), [Action::Update("tank".into(), json!({"hotkey":"Ctrl+Shift+F5"}))]);
    test.click("key");
    test.manager().simulate_keystrokes("escape");
    assert_eq!(test.screen.take_actions(), []);
    // The editor is still open, and the next Escape closes it.
    test.click("done");
    test.click("big dps");
}
#[test]
fn keys_are_written_like_the_original_does() {
    let held = |control, alt, shift, platform| Modifiers { control, alt, shift, platform, function: false };
    for (key, modifiers, name) in [
        ("1", held(true, true, false, false), Ok("Ctrl+Alt+1")),
        ("f9", Modifiers::default(), Ok("F9")),
        ("pageup", held(true, false, false, false), Ok("Ctrl+PageUp")),
        ("home", held(false, false, true, false), Ok("Shift+Home")),
        ("k", held(false, false, false, true), Ok("Super+K")),
        ("f", Modifiers::default(), Err("Добавьте Ctrl, Alt или Shift (или F-клавишу)")),
        ("nothing", held(true, false, false, false), Err("Эта клавиша не поддерживается")),
    ] {
        assert_eq!(hotkey(key, modifiers), name.map(str::to_owned), "{key}");
    }
}
#[test]
fn a_new_name_is_kept_when_the_editor_closes() {
    let test = Test::new(|_| ());
    for (end, renamed) in [("done", true), ("back", true), ("page look", true), ("escape", false)] {
        test.click("page main");
        test.click("name tank");
        let mut manager = test.manager();
        let window = test.app.update(|cx| test.presets.read(cx).manager).unwrap();
        window.update(&mut manager, |manager, window, cx| manager.name.read(cx).focus.clone().focus(window, cx)).unwrap();
        manager.run_until_parked();
        manager.simulate_keystrokes("end");
        manager.simulate_input("2");
        let actions = if end == "escape" {
            manager.simulate_keystrokes("escape");
            test.screen.take_actions()
        } else {
            test.click(end)
        };
        let wanted = renamed.then(|| Action::Rename("tank".into(), "tank2".into()));
        assert_eq!(actions, wanted.into_iter().collect::<Vec<_>>(), "{end}");
    }
}
#[test]
fn every_setting_can_be_changed() {
    let test = Test::new(|_| ());
    let first = options::defaults();
    for (page, keys) in [
        ("bar", vec!["gui.barOnLogin", "gui.barOnTop", "gui.barNoFocus", "gui.hideUnfocused", "gui.barLocked", "gui.transparentBg"]),
        ("look", vec!["gui.iconShadow", "gui.labels", "gui.buttonBg", "gui.buttonBorder", "gui.activeButtonBg", "gui.activeButtonBorder", "gui.activeGlow"]),
        ("window", vec!["gui.managerOnLogin", "gui.managerOnTop"]),
        ("switch", vec!["blockInCombat", "summonOnLogin", "hotkeysEnabled"]),
        ("notify", vec!["chatReports", "gui.confirmDelete"]),
        ("data", vec!["gui.barDebug"]),
    ] {
        test.click(&format!("page {page}"));
        for key in keys {
            assert_eq!(test.click(key), set(key, !options::on(&first, key)), "{key}");
        }
    }
    test.click("page look");
    assert_eq!(test.click("gui.layout column"), set("gui.layout", "column"));
    assert_eq!(test.click("gui.normalGlow always"), set("gui.normalGlow", "always"));
    assert_eq!(test.click("gui.iconColor #ffffff"), set("gui.iconColor", "#ffffff"));
    assert_eq!(test.click("gui.activeBgColor #3a1a1a"), set("gui.activeBgColor", "#3a1a1a"));
    // The middle of the slider.
    assert_eq!(test.click("gui.iconSize"), set("gui.iconSize", 64));
    test.click("page window");
    assert_eq!(test.click("theme light"), set("gui.theme", "light"));
    assert_eq!((test.click("language"), test.click("language ru")), (vec![], set("language", "ru")));
    test.click("page switch");
    assert_eq!((test.click("crestsWhenBusy"), test.click("crestsWhenBusy abort")), (vec![], set("crestsWhenBusy", "abort")));
    // Every setting of the mod has its place on a page. The windows save their own places.
    let shown = pages::keys();
    let own = ["enabled", "gui", "learned", "customIcons", "characters", "shared"];
    let missing: Vec<_> = first.as_object().unwrap().keys().filter(|key| !shown.contains(&key.as_str()) && !own.contains(&key.as_str())).collect();
    assert!(missing.is_empty(), "{missing:?}");
    let own = ["barDebug", "barPosition", "position", "size"];
    let gui = first["gui"].as_object().unwrap().keys().filter(|key| !shown.contains(&format!("gui.{key}").as_str()));
    assert_eq!(gui.filter(|key| !own.contains(&key.as_str())).count(), 0);
}
#[test]
fn a_dragged_slider_saves_where_it_is_let_go() {
    let test = Test::new(|_| ());
    test.click("page bar");
    let mut manager = test.manager();
    let track = manager.debug_bounds("gui.opacity").unwrap();
    let at = |part: f32| point(track.left() + track.size.width * part, track.center().y);
    manager.simulate_mouse_down(at(0.9), MouseButton::Left, Modifiers::default());
    for part in [0.7, 0.4, 0.1, -3.] {
        manager.simulate_mouse_move(at(part), MouseButton::Left, Modifiers::default());
    }
    manager.simulate_mouse_up(at(-3.), MouseButton::Left, Modifiers::default());
    assert_eq!(test.screen.take_actions(), set("gui.opacity", 30));
    test.wait(200);
    assert_eq!(test.screen.take_actions(), []);
}
#[test]
fn the_look_can_be_reset() {
    let test = Test::new(|data| data["gui"]["iconSize"] = json!(96));
    test.click("page look");
    assert_eq!(test.click("reset look"), []);
    let first = options::defaults();
    let actions = test.click("reset look");
    assert_eq!(actions.len(), 24);
    for action in actions {
        let Action::Set(key, value) = action else { panic!("{action:?}") };
        assert_eq!(&value, options::read(&first, &key), "{key}");
    }
}
#[test]
fn the_data_page_has_its_buttons() {
    let test = Test::new(|data| data["gui"]["confirmDelete"] = json!(false));
    test.click("page data");
    for (name, action) in [("forget", Action::Forget), ("center", Action::Center), ("test bar", Action::TestBar), ("new bar", Action::NewBar)] {
        assert_eq!(test.click(name), [action]);
    }
}
#[test]
fn a_message_goes_away_by_itself_or_with_a_click() {
    use toolbox_native::preset_switch::{Level, Report};
    let test = Test::new(|_| ());
    let tell = |number, level| {
        let mut view = sample_presets();
        view.report = Some(Report { number, text: "Preset \"tank\": ok".into(), level });
        test.screen.show(view);
        test.app.update(|cx| test.presets.update(cx, |presets, cx| presets.refresh(cx)));
        test.app.run_until_parked();
    };
    let shown = || test.manager().debug_bounds("toast").is_some();
    tell(1, Level::Good);
    assert!(shown());
    test.wait(8100);
    assert!(!shown());
    // Bad news stays twice as long.
    tell(2, Level::Error);
    test.wait(8100);
    assert!(shown());
    test.click("toast");
    assert!(!shown());
    // The same news isn't told again.
    tell(2, Level::Error);
    assert!(!shown());
}
#[test]
fn uploaded_icons_are_cleaned_first() {
    let test = Test::new(|_| ());
    test.click("name tank");
    let (good, bad, other) = (test.root.join("a.SVG"), test.root.join("b.svg"), test.root.join("c.png"));
    std::fs::write(&good, r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 9 9"><script>x</script><path d="M0 0h9v9z" fill="#f00"/></svg>"##).unwrap();
    std::fs::write(&bad, "nothing").unwrap();
    let window = test.app.update(|cx| test.presets.read(cx).manager).unwrap();
    let add = |files: Vec<std::path::PathBuf>| {
        window.update(&mut test.manager(), |manager, _, cx| manager.add_icons(files, cx)).unwrap();
        test.app.run_until_parked();
        test.screen.take_actions()
    };
    let actions = add(vec![good.clone(), other.clone()]);
    let [Action::AddIcon { name, svg, tint: true, preset: Some(preset) }] = &actions[..] else { panic!("{actions:?}") };
    assert_eq!((name.as_str(), preset.as_str(), svg.contains("script")), ("a.SVG", "tank", false));
    // Several at once don't change the preset, and a bad one is reported.
    let actions = add(vec![good, bad]);
    assert!(matches!(&actions[..], [Action::AddIcon { preset: None, .. }]), "{actions:?}");
    assert!(test.manager().debug_bounds("toast").is_some());
    assert_eq!(add(vec![other]), []);
}
#[test]
fn the_windows_open_and_close_with_the_mod() {
    let test = Test::new(|_| ());
    let open = || test.app.update(|cx| (test.presets.read(cx).bar.is_some(), test.presets.read(cx).manager.is_some()));
    assert_eq!(open(), (true, true));
    test.app.update(|cx| test.presets.update(cx, |presets, cx| presets.close(cx)));
    assert_eq!(open(), (false, false));
    test.app.update(|cx| test.presets.update(cx, |presets, cx| presets.refresh(cx)));
    assert_eq!(open(), (true, true));
}
