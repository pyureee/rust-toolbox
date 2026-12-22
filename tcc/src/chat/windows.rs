//! What each chat window shows: tabs, important messages, fading out, collapsing (`ChatViewModel`, `Tab`).
//! `t.chat.windows` always has the windows and tabs of `t.settings.chat_windows_settings`, in the same order.
use super::model::*;
use crate::{enums::*, settings::{ChatWindow as Saved, Place, Point, Positions, TabInfo, WindowBase}, Tcc, WindowId};

/// The height a window keeps while it stays collapsed.
pub const COLLAPSED_HEIGHT: f64 = 84.;

/// `ChatTabClient.GetNewHost`, `InitWindows`: a new window's settings, at a place on the game's screen (0 to 1).
pub fn new_window(x: f64, y: f64, tabs: Vec<TabInfo>) -> Saved {
    let base = Saved::default().base;
    let base = WindowBase { enabled: true, visible: true, scale: 1., dim_opacity: 1., w: 500., h: 200., positions: Positions::at(x, y, ButtonsPosition::Above), ..base };
    Saved { base, hide_timeout: 10, lfg_on: false, tabs, ..Saved::default() }
}
/// The tabs a first window has (`LoadTabs`).
pub fn default_tabs() -> Vec<TabInfo> {
    use ChatChannel::*;
    let tab = |name: &str, channels: &[ChatChannel]| TabInfo { name: name.into(), showed_channels: channels.into(), ..TabInfo::default() };
    vec![
        TabInfo { hidden_authors: vec!["System".into()], ..tab("All", &[]) },
        tab("Guild", &[Guild, GuildNotice]),
        tab("Group", &[Party, PartyNotice, Raid, RaidLeader, Ress, Death, Group, GroupAlerts]),
        tab("Whisper", &[ReceivedWhisper, SentWhisper]),
        TabInfo { showed_authors: vec!["System".into()], ..tab("System", &[]) },
    ]
}
/// `InitWindows`: once at the start. Windows without tabs are dropped, and there is always at least one.
pub(super) fn start(t: &mut Tcc) {
    if std::mem::replace(&mut t.chat.started, true) { return; }
    let saved = &t.settings.chat_windows_settings;
    if saved.is_empty() || saved.iter().any(|window| window.tabs.is_empty()) {
        t.edit_quietly(|s| {
            s.chat_windows_settings.retain(|window| !window.tabs.is_empty());
            if s.chat_windows_settings.is_empty() { s.chat_windows_settings.push(new_window(0., 1., default_tabs())); }
        });
        t.touch_all();
    }
    sync(t);
}
/// Follow the settings: windows and tabs that were added, removed or changed. Call it after changing `chat_windows_settings`;
/// whoever moves or removes one that is not the last has to do the same in `t.chat.windows` first.
pub fn sync(t: &mut Tcc) {
    let (now, folded) = (t.now, !(t.game.in_game_ui_on || t.game.in_game_chat_open));
    let saved = &t.settings.chat_windows_settings;
    t.chat.windows.truncate(saved.len());
    for (index, saved) in saved.iter().enumerate() {
        if index == t.chat.windows.len() {
            t.chat.windows.push(WindowState { visible: true, last_active: now, wants_collapse: folded || saved.stays_collapsed, ..WindowState::default() });
        }
        let window = &mut t.chat.windows[index];
        window.tabs.resize_with(saved.tabs.len(), TabState::default);
        window.current_tab = window.current_tab.min(saved.tabs.len().saturating_sub(1));
        window.collapsed = saved.can_collapse && window.wants_collapse;
    }
}
/// `CheckCollapsed`: only the tabs stay while the game's own windows and chat box are closed.
pub(super) fn check_collapsed(t: &mut Tcc) {
    let folded = !(t.game.in_game_ui_on || t.game.in_game_chat_open);
    let mut shrink = vec![];
    for (index, (window, saved)) in t.chat.windows.iter_mut().zip(&t.settings.chat_windows_settings).enumerate() {
        let wants = folded || saved.stays_collapsed;
        if std::mem::replace(&mut window.wants_collapse, wants) == wants { continue; }
        window.collapsed = saved.can_collapse && wants;
        if window.collapsed && saved.stays_collapsed { shrink.push(index); }
    }
    for index in shrink {
        t.edit_window(WindowId::Chat(index), |window, class| {
            window.h = COLLAPSED_HEIGHT;
            // The original adds the height to a place that counts from 0 to 1, which puts the window at the bottom.
            let Place { position, .. } = window.place_mut(class);
            *position = Point { y: 1., ..*position };
        });
    }
    touch(t);
}
/// Every chat window shows something new.
pub(super) fn touch(t: &mut Tcc) { for index in 0..t.chat.windows.len() { t.touch(WindowId::Chat(index)); } }

/// A message is about to be shown (`CheckAttention`, `CheckVisibility`): mark it where it is important, and bring
/// back the windows whose open tab shows it.
pub(super) fn arrived(t: &mut Tcc, message: &ChatMessage) {
    let now = t.now;
    for index in 0..t.chat.windows.len() {
        let (window, Some(saved)) = (&mut t.chat.windows[index], t.settings.chat_windows_settings.get(index)) else { continue };
        let mut changed = false;
        if message.is_important() && saved.show_important {
            for (tab, info) in window.tabs.iter_mut().zip(&saved.tabs) {
                if shows(info, message) { tab.important.push(message.id); changed = true; }
            }
        }
        if saved.tabs.get(window.current_tab).is_some_and(|tab| shows(tab, message)) {
            (window.last_active, window.visible, changed) = (now, true, true);
        }
        if changed { t.touch(WindowId::Chat(index)); }
    }
}
/// A message is gone: nothing may point at it any more.
pub(super) fn forget(windows: &mut [WindowState], id: u64) {
    for tab in windows.iter_mut().flat_map(|window| &mut window.tabs) {
        tab.important.retain(|other| *other != id);
        if tab.pinned == Some(id) { tab.pinned = None; }
    }
}
/// `OnHideTimerTick`.
pub(super) fn on_tick(t: &mut Tcc) {
    for index in 0..t.chat.windows.len() {
        let (window, Some(saved)) = (&mut t.chat.windows[index], t.settings.chat_windows_settings.get(index)) else { continue };
        if window.mouse_over { continue; }
        let visible = !saved.fade_out || (window.visible && t.now - window.last_active < saved.hide_timeout as i64 * 1000);
        if std::mem::replace(&mut window.visible, visible) != visible { t.touch(WindowId::Chat(index)); }
    }
}

// ---- done by the player
/// The mouse came or went: the window stays while it is there, and its time starts again after.
pub fn set_mouse_over(t: &mut Tcc, index: usize, over: bool) {
    let now = t.now;
    let Some(window) = t.chat.windows.get_mut(index) else { return };
    let before = (window.mouse_over, window.visible);
    (window.mouse_over, window.last_active) = (over, now);
    window.visible |= over;
    if before != (window.mouse_over, window.visible) { t.touch(WindowId::Chat(index)); }
}
pub fn select_tab(t: &mut Tcc, index: usize, tab: usize) {
    let Some(window) = t.chat.windows.get_mut(index).filter(|window| tab < window.tabs.len() && window.current_tab != tab) else { return };
    window.current_tab = tab;
    t.touch(WindowId::Chat(index));
}
/// Keep a message at the top of the window's open tab, or let go of it when it is the one there.
pub fn toggle_pin(t: &mut Tcc, index: usize, id: u64) {
    let Some(tab) = t.chat.windows.get_mut(index).and_then(|window| window.tabs.get_mut(window.current_tab)) else { return };
    tab.pinned = if tab.pinned == Some(id) { None } else { Some(id) };
    t.touch(WindowId::Chat(index));
}
/// An important message was looked at: in one tab means in all (`SyncImportant`).
pub fn remove_important(t: &mut Tcc, id: u64) {
    for tab in t.chat.windows.iter_mut().flat_map(|window| &mut window.tabs) { tab.important.retain(|other| *other != id); }
    touch(t);
}
pub fn clear_important(t: &mut Tcc) {
    for tab in t.chat.windows.iter_mut().flat_map(|window| &mut window.tabs) { tab.important.clear(); }
    touch(t);
}
