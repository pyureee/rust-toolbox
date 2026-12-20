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
    items: Vec<(u64, Notify, Instant)>,
    next_id: u64,
    rendered_size: (f32, f32),
    geometry_dirty: bool,
    _bounds: gpui::Subscription,
    geometry: crate::meter_geometry::Geometry,
}
pub fn popup_width(scale: f32) -> f32 {
    280. * scale.max(0.5)
}
impl Popup {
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
    pub fn sync_preferences(preferences: &Preferences, cx: &mut gpui::App) {
        let Some(handle) = cx.try_global::<ActivePopup>().and_then(|g| g.0.clone()) else {
            return;
        };
        let next = preferences.clone();
        if handle
            .update(cx, |popup, _, cx| {
                let saved_x = popup.preferences.advanced.popup_notification.x;
                let saved_y = popup.preferences.advanced.popup_notification.y;
                let dirty = popup.geometry_dirty;
                popup.preferences = next;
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
                item.title == notification.title && item.body == notification.body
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
                body: "Keep the endurance debuff active".into(),
                duration: 10000,
                sound: None,
                icon: String::new(),
                priority: 0,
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
        let n = notifications.len().max(1) as f32;
        let init_height = (n * 58. + (n - 1.) * 6.) * scale;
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
        let kind = if prefs_init.topmost {
            WindowKind::PopUp
        } else {
            WindowKind::Normal
        };
        let handle = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                kind,
                titlebar: None,
                focus: false,
                show: visible,
                is_resizable: false,
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            },
            move |window, cx| {
                window.set_window_title("Shinra notification");
                cx.new(|cx| {
                    cx.on_release(|popup: &mut Self, _| {
                        popup.flush_geometry();
                    })
                    .detach();
                    let bounds_sub =
                        cx.observe_window_bounds(window, |view: &mut Self, window, _| {
                            if crate::meter_geometry::is_moving(window) {
                                view.geometry.note_move();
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
                                if placed.user_moved {
                                    let origin = window.bounds().origin;
                                    popup.preferences.advanced.popup_notification.x =
                                        f32::from(origin.x) as f64;
                                    popup.preferences.advanced.popup_notification.y =
                                        f32::from(origin.y) as f64;
                                    popup.geometry_dirty = true;
                                }
                                if placed.changed {
                                    cx.notify();
                                }
                                popup.flush_geometry();
                                popup.items.retain(|(_, n, started)| {
                                    started.elapsed() < Duration::from_millis(n.duration.max(1000))
                                });
                                if popup.items.is_empty() {
                                    popup.flush_geometry();
                                    window.remove_window();
                                } else {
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
        let _ = crate::meter_window::apply(window, &self.preferences, false);
        let scale = self.preferences.advanced.popup_notification.scale.max(0.5);
        let a = &self.preferences.appearance;
        let width = popup_width(scale);
        let n = self.items.len().max(1) as f32;
        let height = (n * 58. + (n - 1.) * 6.) * scale;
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
        for (item_id, notification, started) in &self.items {
            let card_id = *item_id;
            let lasts = Duration::from_millis(notification.duration.max(1000));
            let left = 1. - (started.elapsed().as_secs_f32() / lasts.as_secs_f32()).clamp(0., 1.);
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
            let body = if notification.body.is_empty() {
                None
            } else {
                Some(
                    div()
                        .truncate()
                        .text_size(px(12.5 * scale))
                        .line_height(px(16. * scale))
                        .text_color(rgb(theme::MUTED))
                        .child(notification.body.clone()),
                )
            };
            root = root.child(
                div()
                    .w_full()
                    .h(px(58. * scale))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .rounded(px(10. * scale))
                    .bg(color(a.background, a.main_opacity))
                    .border_1()
                    .border_color(color(a.border, a.main_opacity))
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
                                                    .child(notification.title.clone()),
                                            )
                                            .when(notification.sound.is_some(), |title| {
                                                title.child(icon(
                                                    "Svg.Sound",
                                                    13. * scale,
                                                    0xff000000 | theme::FAINT,
                                                ))
                                            }),
                                    )
                                    .children(body),
                            )
                            .child(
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
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .h(px(2. * scale))
                            .w_full()
                            .flex_shrink_0()
                            .bg(theme::alpha(0xffffff, 0.08))
                            .child(
                                div()
                                    .h_full()
                                    .w(px((width - 2.) * left))
                                    .bg(theme::alpha(theme::ACCENT, 0.9)),
                            ),
                    ),
            );
        }
        root
    }
}
pub fn play(sound: Sound, resources: PathBuf, preferences: Preferences) -> anyhow::Result<()> {
    if preferences.advanced.mute_sound {
        return Ok(());
    }
    #[cfg(windows)]
    match sound {
        Sound::Beeps(beeps) => {
            for (frequency, duration) in beeps {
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
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            struct Com;
            impl Drop for Com {
                fn drop(&mut self) {
                    unsafe { CoUninitialize() }
                }
            }
            let _com = Com;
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
