//! A real settings page that tests can click and type in.
use super::*;
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(super) struct Page {
    root: PathBuf,
    file: PathBuf,
    window: gpui::WindowHandle<SettingsWindow>,
    view: gpui::VisualTestContext,
    _app: gpui::TestAppContext,
}
impl Page {
    /// Opens the page with the settings the release comes with.
    pub(super) fn open(id: &str, height: f32) -> anyhow::Result<Self> {
        Self::open_with(id, "config.json", height, |file| {
            let release = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release/modules");
            fs::copy(release.join(id).join("config.json"), file)?;
            Ok(())
        })
    }
    /// `prepare` writes the settings file, and what else the mod needs next to it.
    /// Only what fits in `height` can be clicked.
    pub(super) fn open_with(
        id: &str,
        file: &str,
        height: f32,
        prepare: impl FnOnce(&Path) -> anyhow::Result<()>,
    ) -> anyhow::Result<Self> {
        static OPENED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let nth = OPENED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("toolbox-{id}-page-{}-{nth}", std::process::id()));
        let defaults = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release/defaults");
        let module = root.join("modules").join(id);
        fs::create_dir(&root)?;
        fs::create_dir_all(&module)?;
        for file in ["profile.json", "camera-control.json", "module-catalog.json", "desktop-ui.json"] {
            fs::copy(defaults.join(file), root.join(file))?;
        }
        let file = module.join(file);
        prepare(&file)?;
        let controller = Arc::new(Mutex::new(Controller::open(&root)?));
        let app = gpui::TestAppContext::single();
        let bounds = gpui::Bounds {
            origin: gpui::point(px(0.), px(0.)),
            size: gpui::size(px(1295.), px(height)),
        };
        let window = app.update(|cx| {
            let options = gpui::WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                ..Default::default()
            };
            cx.open_window(options, |_, cx| {
                SettingsWindow::embedded(id.into(), id.into(), controller, cx).unwrap()
            })
        })?;
        let view = gpui::VisualTestContext::from_window(window.into(), &app);
        Ok(Self { root, file, window, view, _app: app })
    }
    pub(super) fn change(&mut self, change: impl FnOnce(&mut SettingsWindow, &mut Context<SettingsWindow>)) {
        self.window.update(&mut self.view.cx, |view, _, cx| change(view, cx)).unwrap();
    }
    pub(super) fn change_in<T>(&mut self, change: impl FnOnce(&mut SettingsWindow, &mut Window, &mut Context<SettingsWindow>) -> T) -> T {
        self.window.update(&mut self.view.cx, change).unwrap()
    }
    /// Where Translate Chat AI keeps its translations.
    pub(super) fn memory(&self) -> PathBuf {
        self.window.read_with(&self.view.cx, |view, _| view.controller.lock().unwrap().translate_ai_desk().1).unwrap()
    }
    /// What is saved on disk now.
    pub(super) fn saved(&self) -> Value {
        let raw = fs::read(&self.file).unwrap();
        let raw = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&raw);
        let saved: Value = serde_json::from_slice(raw).unwrap();
        saved.get("data").unwrap_or(&saved).clone()
    }
    /// The saved settings that are not `on_page`.
    pub(super) fn missing(&self, on_page: impl Fn(&str) -> bool) -> Vec<String> {
        let saved = self.saved();
        let mut left: Vec<_> = saved.as_object().unwrap().keys().filter(|key| !on_page(key)).cloned().collect();
        left.sort_unstable();
        left
    }
    pub(super) fn shows(&mut self, key: &str) -> bool {
        self.bounds(key).is_some()
    }
    /// Where these are in one drawing of the page.
    pub(super) fn all_bounds<'a>(&mut self, keys: impl IntoIterator<Item = &'a str>) -> Vec<Option<gpui::Bounds<gpui::Pixels>>> {
        self.view.update(|window, cx| {
            let _ = window.draw(cx);
        });
        keys.into_iter().map(|key| self.view.debug_bounds(Box::leak(key.to_owned().into_boxed_str()))).collect()
    }
    pub(super) fn bounds(&mut self, key: &str) -> Option<gpui::Bounds<gpui::Pixels>> {
        self.view.update(|window, cx| {
            let _ = window.draw(cx);
        });
        self.view.debug_bounds(Box::leak(key.to_owned().into_boxed_str()))
    }
    pub(super) fn resize(&mut self, width: f32, height: f32, scale: f32) {
        self.view.simulate_scale_factor_change(scale);
        self.view.simulate_resize(gpui::size(px(width), px(height)));
    }
    /// Waits for what is read beside the page.
    pub(super) fn settle(&mut self) {
        self.view.run_until_parked();
    }
    /// Scrolls the page and returns how far it could go.
    pub(super) fn scroll_to(&mut self, y: f32) -> f32 {
        self.window
            .update(&mut self.view.cx, |view, _, cx| {
                view.scroll.set_offset(gpui::point(px(0.), px(-y)));
                cx.notify();
                view.scroll.max_offset().y.into()
            })
            .unwrap()
    }
    pub(super) fn click(&mut self, key: &str) {
        let bounds = self.bounds(key).unwrap_or_else(|| panic!("{key} is not on the page"));
        self.view.simulate_click(bounds.center(), gpui::Modifiers::default());
    }
    pub(super) fn click_at(&mut self, x: f32, y: f32) {
        self.view.simulate_click(gpui::point(px(x), px(y)), gpui::Modifiers::default());
    }
    /// Whether the keyboard is on something in here.
    pub(super) fn has_focus(&mut self, within: &FocusHandle) -> bool {
        self.view.update(|window, cx| within.contains_focused(window, cx))
    }
    /// Clicks and checks that nothing is saved.
    pub(super) fn click_saves_nothing(&mut self, key: &str) {
        let before = self.saved();
        self.click(key);
        assert_eq!(self.saved(), before, "{key}");
    }
    /// Clicks and checks that the saved settings changed exactly like `change` does.
    pub(super) fn click_changes(&mut self, key: &str, change: impl FnOnce(&mut Value)) {
        let mut expected = self.saved();
        change(&mut expected);
        assert_ne!(expected, self.saved(), "{key} would change nothing");
        self.click(key);
        assert_eq!(self.saved(), expected, "{key}");
    }
    /// Clicks and checks that only this setting changed, to this value.
    pub(super) fn click_saves(&mut self, click: &str, key: &str, value: Value) {
        self.click_changes(click, |saved| *saved.get_mut(key).unwrap() = value);
    }
    /// Turns each switch the other way and back.
    pub(super) fn click_switches(&mut self, switches: &[cards::Switch]) {
        for (key, ..) in switches {
            let on = self.saved()[*key] == true;
            self.click_saves(key, key, Value::Bool(!on));
            self.click_saves(key, key, Value::Bool(on));
        }
    }
    pub(super) fn type_text(&mut self, text: &str) {
        self.view.simulate_input(text);
    }
    /// Presses and lets go of a key.
    pub(super) fn press_key(&mut self, key: &'static str) {
        self.view.simulate_keystrokes(key);
        self.view.update(|window, cx| {
            let _ = window.draw(cx);
        });
        self.view.simulate_event(gpui::KeyUpEvent { keystroke: gpui::Keystroke::parse(key).unwrap() });
    }
    /// Types into a box and presses Enter.
    pub(super) fn enter(&mut self, key: &str, text: &str) {
        self.click_saves_nothing(key);
        self.type_text(text);
        self.press_key("enter");
    }
    pub(super) fn error(&mut self) -> Option<String> {
        self.window
            .update(&mut self.view.cx, |view, _, _| view.error.clone().map(|(_, message)| message))
            .unwrap()
    }
    pub(super) fn close(self) -> anyhow::Result<()> {
        let root = self.root.clone();
        drop(self);
        Ok(fs::remove_dir_all(root)?)
    }
}
