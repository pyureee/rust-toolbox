use crate::meter::{color, icon, skill_image};
use crate::meter_theme as theme;
use gpui::{
    div, point, prelude::*, px, rgb, size, Bounds, Context, MouseButton, Window,
    WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions,
};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use toolbox_native::{
    frontend::Controller,
    shinra::{
        events::{Notify, Sound},
        Preferences,
    },
};
struct ActivePopup(Option<WindowHandle<Popup>>);
impl gpui::Global for ActivePopup {}
pub struct Popup {
    controller: Arc<Mutex<Controller>>,
    meter_id: u64,
    preferences: Preferences,
    /// The settings it took over from the meter last.
    synced: Option<Arc<Preferences>>,
    items: Vec<(u64, Notify, Instant)>,
    next_id: u64,
    rendered_size: (f32, f32),
    geometry_dirty: bool,
    _bounds: gpui::Subscription,
    geometry: crate::meter_geometry::Geometry,
}
/// The height of one notification.
const CARD: f32 = 50.;
/// The one line of a notification. The second line of an alert file only stands in
/// for a missing first one.
fn line(notification: &Notify) -> &str {
    let text = if notification.title.is_empty() { &notification.body } else { &notification.title };
    text.lines().next().unwrap_or("")
}
/// A whisper takes one or two lines below its sender.
fn card_height(notification: &Notify) -> f32 {
    match notification.whisper.chars().count() {
        0 => CARD,
        1..=30 => CARD + 6.,
        _ => CARD + 22.,
    }
}
fn cards_height<'a>(cards: impl Iterator<Item = &'a Notify>, scale: f32) -> f32 {
    let heights: Vec<_> = cards.map(card_height).collect();
    let gaps = heights.len().saturating_sub(1) as f32 * 6.;
    (heights.iter().sum::<f32>() + gaps).max(CARD) * scale
}
pub fn popup_width(scale: f32) -> f32 {
    280. * scale.max(0.5)
}
impl Popup {
    /// Takes over the place the player drags the popup to. Saved when the popup is let go,
    /// or when it closes, so the next one opens there.
    fn remember_place(&mut self, window: &Window) {
        let origin = window.bounds().origin;
        let place = &mut self.preferences.advanced.popup_notification;
        place.x = f32::from(origin.x) as f64;
        place.y = f32::from(origin.y) as f64;
        self.geometry_dirty = true;
    }
    fn flush_geometry(&mut self) -> bool {
        if !self.geometry_dirty {
            return true;
        }
        let x = self.preferences.advanced.popup_notification.x;
        let y = self.preferences.advanced.popup_notification.y;
        if let Ok(ctrl) = self.controller.lock() {
            if let Ok(mut latest) = ctrl.meter_preferences() {
                latest.advanced.popup_notification.x = x;
                latest.advanced.popup_notification.y = y;
                if ctrl.set_meter_preferences(self.meter_id, latest).is_ok() {
                    self.geometry_dirty = false;
                    return true;
                }
            }
        }
        false
    }
    pub fn clear(cx: &mut gpui::App) {
        if let Some(handle) = cx.try_global::<ActivePopup>().and_then(|g| g.0.clone()) {
            let _ = handle.update(cx, |popup, window, _| {
                popup.flush_geometry();
                popup.items.clear();
                window.remove_window();
            });
        }
        cx.set_global(ActivePopup(None));
    }
    pub fn sync_preferences(preferences: &Arc<Preferences>, cx: &mut gpui::App) {
        let Some(handle) = cx.try_global::<ActivePopup>().and_then(|g| g.0.clone()) else {
            return;
        };
        if handle
            .update(cx, |popup, _, cx| {
                if popup.synced.as_ref().is_some_and(|synced| Arc::ptr_eq(synced, preferences)) {
                    return;
                }
                popup.synced = Some(preferences.clone());
                let saved_x = popup.preferences.advanced.popup_notification.x;
                let saved_y = popup.preferences.advanced.popup_notification.y;
                let dirty = popup.geometry_dirty;
                popup.preferences = (**preferences).clone();
                if dirty || saved_x != 0. || saved_y != 0. {
                    popup.preferences.advanced.popup_notification.x = saved_x;
                    popup.preferences.advanced.popup_notification.y = saved_y;
                }
                cx.notify();
            })
            .is_err()
        {
            cx.set_global(ActivePopup(None));
        }
    }
    fn push_batch(&mut self, notifications: Vec<Notify>) {
        let now = Instant::now();
        for notification in notifications {
            if notification.title.is_empty() && notification.body.is_empty() {
                continue;
            }
            if let Some(existing) = self.items.iter_mut().find(|(_, item, _)| {
                line(item) == line(&notification) && item.whisper == notification.whisper
            }) {
                existing.1 = notification;
                existing.2 = now;
            } else {
                let id = self.next_id;
                self.next_id += 1;
                self.items.push((id, notification, now));
            }
        }
        while self.items.len() > 6 {
            self.items.remove(0);
        }
    }
    pub fn show(
        controller: Arc<Mutex<Controller>>,
        meter_id: u64,
        preferences: &Preferences,
        notifications: Vec<Notify>,
        cx: &mut gpui::App,
    ) -> anyhow::Result<()> {
        let notifications: Vec<Notify> = notifications
            .into_iter()
            .filter(|n| !n.title.is_empty() || !n.body.is_empty())
            .collect();
        if notifications.is_empty() {
            return Ok(());
        }
        if let Some(handle) = cx.try_global::<ActivePopup>().and_then(|g| g.0.clone()) {
            let next = preferences.clone();
            let mut pending = Some(notifications);
            if handle
                .update(cx, |popup, _, cx| {
                    popup.meter_id = meter_id;
                    let saved_x = popup.preferences.advanced.popup_notification.x;
                    let saved_y = popup.preferences.advanced.popup_notification.y;
                    if !popup.geometry_dirty {
                        popup.preferences = next;
                        popup.synced = None;
                        if saved_x != 0. || saved_y != 0. {
                            popup.preferences.advanced.popup_notification.x = saved_x;
                            popup.preferences.advanced.popup_notification.y = saved_y;
                        }
                    }
                    if let Some(batch) = pending.take() {
                        popup.push_batch(batch);
                    }
                    cx.notify();
                })
                .is_ok()
            {
                return Ok(());
            }
            cx.set_global(ActivePopup(None));
            let notifications = pending.unwrap_or_default();
            if notifications.is_empty() {
                return Ok(());
            }
            return Self::open_window(controller, meter_id, preferences, notifications, cx);
        }
        Self::open_window(controller, meter_id, preferences, notifications, cx)
    }
    fn open_window(
        controller: Arc<Mutex<Controller>>,
        meter_id: u64,
        preferences: &Preferences,
        notifications: Vec<Notify>,
        cx: &mut gpui::App,
    ) -> anyhow::Result<()> {
        Self::open_visible(controller, meter_id, preferences, notifications, true, cx)?;
        Ok(())
    }
    #[cfg(feature = "ui-verify")]
    pub fn render_fixture(
        controller: Arc<Mutex<Controller>>,
        cx: &mut gpui::App,
    ) -> anyhow::Result<WindowHandle<Self>> {
        let preferences = controller.lock().unwrap().meter_preferences()?;
        Self::open_visible(
            controller,
            0,
            &preferences,
            vec![Notify {
                title: "Debilitate".into(),
                body: String::new(),
                duration: 10000,
                sound: None,
                icon: "icon_skills.armorbreak_tex".into(),
                priority: 0,
                whisper: String::new(),
            }, Notify {
                title: "Whisper: Player".into(),
                body: String::new(),
                duration: 10000,
                sound: None,
                icon: String::new(),
                priority: 0,
                whisper: "Hey, do you want to run Harrowhold with us tonight?".into(),
            }],
            false,
            cx,
        )
    }
    fn open_visible(
        controller: Arc<Mutex<Controller>>,
        meter_id: u64,
        preferences: &Preferences,
        notifications: Vec<Notify>,
        visible: bool,
        cx: &mut gpui::App,
    ) -> anyhow::Result<WindowHandle<Self>> {
        let effective_prefs = controller
            .lock()
            .ok()
            .and_then(|c| c.meter_preferences().ok())
            .unwrap_or_else(|| preferences.clone());
        let status = &effective_prefs.advanced.popup_notification;
        let scale = status.scale.max(0.5);
        let init_height = cards_height(notifications.iter(), scale);
        let saved_origin = point(px(status.x as f32), px(status.y as f32));
        let origin = if (status.x != 0. || status.y != 0.)
            && (cx
                .displays()
                .iter()
                .any(|display| display.bounds().contains(&saved_origin))
                || crate::meter_window::is_point_on_monitor(status.x as i32, status.y as i32))
        {
            saved_origin
        } else {
            point(px(30.), px(90.))
        };
        let bounds = Bounds::new(origin, size(px(popup_width(scale)), px(init_height)));
        let prefs_init = effective_prefs;
        let handle = cx.open_window(
            WindowOptions {
                display_id: crate::meter_window::display_for(bounds, cx),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                kind: WindowKind::PopUp,
                titlebar: None,
                focus: false,
                show: visible,
                is_resizable: false,
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            },
            move |window, cx| {
                window.set_window_title("Shinra notification");
                if visible {
                    crate::meter_geometry::settle(window, origin, cx.foreground_executor());
                }
                cx.new(|cx| {
                    cx.on_release(|popup: &mut Self, _| {
                        popup.flush_geometry();
                    })
                    .detach();
                    let bounds_sub =
                        cx.observe_window_bounds(window, |view: &mut Self, window, _| {
                            if crate::meter_geometry::is_moving(window) {
                                view.geometry.note_move();
                                view.remember_place(window);
                            }
                        });
                    cx.spawn(async move |view, cx| loop {
                        cx.background_executor()
                            .timer(Duration::from_millis(100))
                            .await;
                        if view
                            .update_in(cx, |popup, window, cx| {
                                let scale =
                                    popup.preferences.advanced.popup_notification.scale.max(0.5);
                                let placed = popup.geometry.tick(
                                    window,
                                    popup.rendered_size,
                                    false,
                                    scale,
                                    cx.foreground_executor(),
                                );
                                if placed.moving {
                                    // It stays open while the player holds it.
                                    cx.notify();
                                    return;
                                }
                                if placed.user_moved {
                                    popup.remember_place(window);
                                }
                                if placed.changed {
                                    cx.notify();
                                }
                                popup.flush_geometry();
                                let shown = popup.items.len();
                                popup.items.retain(|(_, n, started)| {
                                    started.elapsed() < Duration::from_millis(n.duration.max(1000))
                                });
                                if popup.items.is_empty() {
                                    popup.flush_geometry();
                                    window.remove_window();
                                } else if popup.items.len() != shown {
                                    // Nothing else on it moves, so it is not drawn again over the game.
                                    cx.notify();
                                }
                            })
                            .is_err()
                        {
                            break;
                        }
                    })
                    .detach();
                    let mut popup = Self {
                        controller,
                        meter_id,
                        preferences: prefs_init,
                        synced: None,
                        items: Vec::new(),
                        next_id: 1,
                        rendered_size: (popup_width(scale), init_height),
                        geometry_dirty: false,
                        _bounds: bounds_sub,
                        geometry: Default::default(),
                    };
                    popup.push_batch(notifications);
                    popup
                })
            },
        )?;
        cx.set_global(ActivePopup(Some(handle)));
        Ok(handle)
    }
}
impl Render for Popup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let click_through = self.preferences.advanced.popup_click_through;
        let opacity = 1. - self.preferences.advanced.popup_transparency;
        let _ = crate::meter_window::apply_overlay(window, click_through);
        crate::meter_window::register(window, self.preferences.topmost);
        let scale = self.preferences.advanced.popup_notification.scale.max(0.5);
        let a = &self.preferences.appearance;
        let width = popup_width(scale);
        let height = cards_height(self.items.iter().map(|(_, item, _)| item), scale);
        self.rendered_size = (width, height);
        let mut root = div()
            .id("shinra-popup-notifications")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(6. * scale))
            .font_family("Segoe UI")
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                cx.stop_propagation();
                let _ = crate::meter_window::start_drag(window);
            });
        for (item_id, notification, _) in &self.items {
            let card_id = *item_id;
            let tile = if notification.icon.is_empty() {
                div()
                    .size(px(34. * scale))
                    .flex_shrink_0()
                    .rounded(px(8. * scale))
                    .bg(theme::alpha(theme::ACCENT, 0.18))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("Svg.Events", 18. * scale, 0xff000000 | theme::ACCENT))
            } else {
                skill_image(&notification.icon, 34. * scale)
            };

            root = root.child(
                div()
                    .w_full()
                    .h(px(card_height(notification) * scale))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .rounded(px(10. * scale))
                    .bg(color(a.background, opacity))
                    .border_1()
                    .border_color(color(a.border, opacity))
                    .text_color(rgb(theme::INK))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .pl(px(10. * scale))
                            .pr(px(6. * scale))
                            .flex()
                            .items_center()
                            .gap(px(10. * scale))
                            .child(tile)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6. * scale))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_size(px(13.5 * scale))
                                                    .line_height(px(18. * scale))
                                                    .child(line(notification).to_owned()),
                                            )
                                            .when(notification.sound.is_some(), |title| {
                                                title.child(icon(
                                                    "Svg.Sound",
                                                    13. * scale,
                                                    0xff000000 | theme::FAINT,
                                                ))
                                            }),
                                    )
                                    .when(!notification.whisper.is_empty(), |text| {
                                        text.child(
                                            div()
                                                .line_clamp(2)
                                                .text_size(px(12.5 * scale))
                                                .line_height(px(16. * scale))
                                                .text_color(rgb(theme::MUTED))
                                                .child(notification.whisper.clone()),
                                        )
                                    }),
                            )
                            // Nothing can press it while clicks go to the game.
                            .children((!click_through).then(|| {
                                theme::icon_button(("popup-dismiss", card_id), scale)
                                    .size(px(26. * scale))
                                    .child(theme::glyph("close", 13. * scale, theme::MUTED))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.items.retain(|(id, _, _)| *id != card_id);
                                        if this.items.is_empty() {
                                            this.flush_geometry();
                                            window.remove_window();
                                        } else {
                                            cx.notify();
                                        }
                                    }))
                            })),
                    ),
            );
        }
        root
    }
}
/// Plays an alert on a thread of its own. Speech and music need a thread that no other
/// part of the app has set up for its own use, so the shared workers can't play them.
pub fn play_in_background(
    sound: Sound,
    resources: PathBuf,
    preferences: Preferences,
    controller: Arc<Mutex<Controller>>,
) -> async_channel::Receiver<Result<(), String>> {
    let (done, result) = async_channel::bounded(1);
    if preferences.advanced.mute_sound {
        return result;
    }
    let finish = move |played: anyhow::Result<()>| {
        let played = played.map_err(|error| format!("{error:#}"));
        if let Err(error) = &played {
            if let Ok(controller) = controller.lock() {
                controller.note("ERROR", format!("[Shinra] Alert sound: {error}"));
            }
        }
        let _ = done.try_send(played);
    };
    let on_thread = finish.clone();
    let started = std::thread::Builder::new()
        .name("shinra-sound".into())
        .spawn(move || {
            on_thread(com_thread().and_then(|_com| play(sound, resources, preferences)))
        });
    if let Err(error) = started {
        finish(Err(error.into()));
    }
    result
}
/// Sets the current thread up for speech and music until the value is dropped.
fn com_thread() -> anyhow::Result<impl Drop> {
    use windows::Win32::System::Com::*;
    struct Com;
    impl Drop for Com {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    Ok(Com)
}
/// Lists the app as "Rust Toolbox" in the Windows volume mixer from now on, so that its
/// volume can be set before the first alert. The stream that keeps it there never plays.
pub fn show_in_volume_mixer() {
    use windows::{
        core::w,
        Win32::{Media::Audio::*, System::Com::*},
    };
    static ONCE: std::sync::Once = std::sync::Once::new();
    fn open() -> windows::core::Result<()> {
        unsafe {
            CoIncrementMTAUsage()?;
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
            let stream: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let format = stream.GetMixFormat()?;
            let opened = stream.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 0, 0, format, None);
            CoTaskMemFree(Some(format.cast()));
            opened?;
            let session: IAudioSessionControl = stream.GetService()?;
            session.SetDisplayName(w!("Rust Toolbox"), std::ptr::null())?;
            // Kept open for as long as the app runs.
            std::mem::forget((stream, session));
        }
        Ok(())
    }
    ONCE.call_once(|| {
        // Without a sound device there is nothing to list.
        let _ = std::thread::Builder::new()
            .name("shinra-mixer".into())
            .spawn(open);
    });
}
/// The alert behind the "Test alert" button.
pub fn test_alert() -> Notify {
    Notify {
        title: "Test alert".into(),
        body: String::new(),
        duration: 4000,
        sound: Some(Sound::Speech {
            text: "Test alert".into(),
            gender: "Female".into(),
            age: "Adult".into(),
            culture: "en-US".into(),
            position: 0,
            volume: 80,
            rate: 0,
        }),
        // Adrenaline Rush, so that the sample has a picture like a real alert.
        icon: "icon_skills.fightingwill_tex".into(),
        priority: 0,
        whisper: String::new(),
    }
}
fn play(sound: Sound, resources: PathBuf, preferences: Preferences) -> anyhow::Result<()> {
    #[cfg(windows)]
    match sound {
        Sound::Beeps(beeps) => {
            for (frequency, duration) in beeps {
                // A beep without a pitch is a pause.
                if frequency == 0 {
                    std::thread::sleep(Duration::from_millis(duration.into()));
                    continue;
                }
                unsafe {
                    windows_sys::Win32::System::Diagnostics::Debug::Beep(
                        frequency.clamp(37, 32767),
                        duration,
                    );
                }
            }
        }
        Sound::Music {
            file,
            volume,
            duration,
        } => {
            let path = if std::path::Path::new(&file).exists() {
                PathBuf::from(file)
            } else {
                resources.join("sound").join(file)
            };
            let alias = format!(
                "shinra_{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_nanos()
            );
            let command = |text: String| -> anyhow::Result<()> {
                let text: Vec<_> = text.encode_utf16().chain(Some(0)).collect();
                let code = unsafe {
                    windows_sys::Win32::Media::Multimedia::mciSendStringW(
                        text.as_ptr(),
                        std::ptr::null_mut(),
                        0,
                        std::ptr::null_mut(),
                    )
                };
                anyhow::ensure!(code == 0, "Playing notification music failed: {code}");
                Ok(())
            };
            anyhow::ensure!(
                !path.to_string_lossy().contains('"'),
                "Invalid music filename"
            );
            command(format!(
                "open \"{}\" type mpegvideo alias {alias}",
                path.display()
            ))?;
            let result = (|| {
                command(format!(
                    "setaudio {alias} volume to {}",
                    u32::from(volume.min(100)) * 10
                ))?;
                command(format!("play {alias}"))?;
                std::thread::sleep(Duration::from_millis(duration.max(1)));
                Ok::<_, anyhow::Error>(())
            })();
            let _ = command(format!("close {alias}"));
            result?;
        }
        Sound::Speech {
            text,
            gender,
            age,
            culture,
            position: _,
            volume,
            rate,
        } => unsafe {
            use windows::{
                core::PCWSTR,
                Win32::{Globalization::LocaleNameToLCID, Media::Speech::*, System::Com::*},
            };
            let voice: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL)?;
            let category: ISpObjectTokenCategory =
                CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_ALL)?;
            category.SetId(SPCAT_VOICES, false)?;
            let locale: Vec<u16> = culture.encode_utf16().chain(Some(0)).collect();
            let lcid = LocaleNameToLCID(PCWSTR(locale.as_ptr()), 0);
            let attributes: Vec<u16> = format!("Gender={gender};Age={age};Language={lcid:X}")
                .encode_utf16()
                .chain(Some(0))
                .collect();
            let tokens = category.EnumTokens(PCWSTR::null(), PCWSTR(attributes.as_ptr()))?;
            if let Ok(token) = tokens.Item(0) {
                voice.SetVoice(&token)?;
            }
            voice.SetVolume(volume.min(100))?;
            voice.SetRate(rate.clamp(-10, 10))?;
            let text = if text.chars().count() > preferences.advanced.tts_max_size {
                if preferences.advanced.tts_truncate {
                    text.chars()
                        .take(preferences.advanced.tts_max_size)
                        .collect()
                } else {
                    return Ok(());
                }
            } else {
                text
            };
            let text: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
            voice.Speak(PCWSTR(text.as_ptr()), 0, None)?;
        },
    }
    Ok(())
}
/// Moves a popup to every monitor and opens it again, the way the player does.
#[cfg(feature = "ui-verify")]
pub(super) async fn exercise_places(
    controller: Arc<Mutex<Controller>>,
    cx: &mut gpui::AsyncApp,
) -> anyhow::Result<Vec<String>> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::{
        Foundation::RECT,
        UI::WindowsAndMessaging::{
            GetWindowRect, SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
        },
    };
    let timers = cx.background_executor().clone();
    let wait = |ms| timers.timer(Duration::from_millis(ms));
    let shown = |cx: &mut gpui::AsyncApp| {
        cx.update(|cx| {
            let preferences = controller.lock().unwrap().meter_preferences()?;
            Popup::show(controller.clone(), 0, &preferences, vec![test_alert()], cx)?;
            let handle = cx.global::<ActivePopup>().0.clone().unwrap();
            let hwnd = handle.update(cx, |_, window, _| {
                let raw = HasWindowHandle::window_handle(window).unwrap().as_raw();
                let RawWindowHandle::Win32(raw) = raw else { unreachable!() };
                raw.hwnd.get()
            })?;
            anyhow::Ok((handle, hwnd))
        })
    };
    let place = |hwnd: isize| unsafe {
        let mut rect: RECT = std::mem::zeroed();
        GetWindowRect(hwnd as _, &mut rect);
        (rect.left, rect.top)
    };
    wait(500).await;
    cx.update(Popup::clear);
    let displays = cx.update(|cx| {
        cx.displays().iter().map(|display| display.bounds()).collect::<Vec<_>>()
    });
    let mut log = Vec::new();
    for display in displays {
        for closes_by_itself in [false, true] {
            let (handle, hwnd) = shown(cx)?;
            wait(300).await;
            let x = f32::from(display.origin.x) as i32 + 300 + 200 * i32::from(closes_by_itself);
            let y = f32::from(display.origin.y) as i32 + 400;
            unsafe {
                SetWindowPos(
                    hwnd as _,
                    std::ptr::null_mut(),
                    x,
                    y,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER,
                );
            }
            handle.update(cx, |popup, window, _| {
                popup.geometry.note_move();
                popup.remember_place(window);
                if closes_by_itself {
                    popup.items.clear();
                }
            })?;
            wait(300).await;
            if !closes_by_itself {
                cx.update(Popup::clear);
            }
            wait(100).await;
            let (_, hwnd) = shown(cx)?;
            wait(300).await;
            let now = place(hwnd);
            log.push(format!("moved to {x},{y}, next one at {},{}", now.0, now.1));
            anyhow::ensure!(
                (now.0 - x).abs() <= 1 && (now.1 - y).abs() <= 1,
                "Not remembered: {log:?}"
            );
            cx.update(Popup::clear);
            wait(100).await;
        }
    }
    Ok(log)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "ui-verify")]
    #[test]
    fn an_alert_is_drawn_again_only_when_the_settings_change() {
        let root = std::env::temp_dir().join(format!("toolbox-alert-sync-{}", std::process::id()));
        toolbox_native::profile::init_demo(&root).unwrap();
        let controller = Arc::new(Mutex::new(Controller::open(&root).unwrap()));
        let app = gpui::TestAppContext::single();
        let mut preferences = Arc::new(Preferences::default());
        let popup = app.update(|cx| {
            Popup::open_visible(controller, 0, &preferences, vec![test_alert()], false, cx).unwrap().entity(cx).unwrap()
        });
        let drawn = std::rc::Rc::new(std::cell::Cell::new(0));
        let count = drawn.clone();
        app.update(|cx| cx.observe(&popup, move |_, _| count.set(count.get() + 1)).detach());
        let polls = |preferences: &Arc<Preferences>| {
            for _ in 0..60 {
                app.update(|cx| Popup::sync_preferences(preferences, cx));
            }
            drawn.take()
        };
        assert_eq!(polls(&preferences), 1);
        assert_eq!(polls(&preferences), 0);
        Arc::make_mut(&mut preferences).advanced.popup_notification.scale = 1.5;
        assert_eq!(polls(&preferences), 1);
        assert_eq!(app.read(|cx| popup.read(cx).preferences.advanced.popup_notification.scale), 1.5);
        drop(popup);
        drop(app);
        std::fs::remove_dir_all(root).unwrap();
    }
    /// Silent: speech at no volume. The machine needs a sound device to run it.
    #[test]
    #[ignore = "opens the sound device"]
    fn alerts_play_when_the_calling_thread_was_set_up_by_someone_else() {
        use windows::Win32::System::Com::*;
        std::thread::spawn(|| {
            unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).unwrap() };
            let mut sound = test_alert().sound.unwrap();
            if let Sound::Speech { volume, .. } = &mut sound {
                *volume = 0;
            }
            show_in_volume_mixer();
            let root = std::env::temp_dir().join(format!("toolbox-meter-sound-{}", std::process::id()));
            let defaults = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../release/defaults");
            std::fs::create_dir(&root).unwrap();
            for file in ["profile.json", "camera-control.json", "module-catalog.json", "desktop-ui.json"] {
                std::fs::copy(defaults.join(file), root.join(file)).unwrap();
            }
            let controller = Arc::new(Mutex::new(Controller::open(&root).unwrap()));
            let music = std::env::var("SHINRA_MUSIC").ok();
            let music = music.map(|file| Sound::Music { file, volume: 0, duration: 400 });
            for sound in [Some(sound), Some(Sound::Beeps(vec![(0, 300)])), music].into_iter().flatten() {
                let started = Instant::now();
                let name = format!("{sound:?}");
                let result = play_in_background(sound, PathBuf::new(), Preferences::default(), controller.clone());
                assert_eq!(result.recv_blocking().unwrap(), Ok(()), "{name}");
                assert!(started.elapsed() >= Duration::from_millis(300), "{name}");
            }
            if std::env::var_os("SHINRA_HOLD").is_some() { std::thread::sleep(Duration::from_secs(12)); }
        })
        .join()
        .unwrap();
    }
}
