//! What the player does with the tabs of the chat windows: opening, naming, moving and tearing off (Dragablz, `ChatTabClient`,
//! `TabSettingControl`), and scrolling through their messages.
use super::{model::*, pause_window, set_paused, take_from_queue, windows};
use crate::{settings::{ChatWindow as Saved, TabInfo}, visibility, Tcc, UiAction, WindowId};

/// How many messages one notch of the wheel moves a collapsed window, as Windows does by itself.
const COLLAPSED_STEP: usize = 3;

fn saved(t: &Tcc, index: usize) -> Option<&Saved> { t.settings.chat_windows_settings.get(index) }
pub fn tab(t: &Tcc, index: usize, tab: usize) -> Option<&TabInfo> { saved(t, index)?.tabs.get(tab) }
fn state(t: &mut Tcc, index: usize, tab: usize) -> Option<&mut TabState> { t.chat.windows.get_mut(index)?.tabs.get_mut(tab) }
/// The open tab of a window.
pub fn current(t: &Tcc, index: usize) -> usize { t.chat.windows.get(index).map_or(0, |window| window.current_tab) }

// ---- reading
/// What a window shows of its open tab.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page<'a> {
    /// From the lowest one up.
    pub messages: Vec<&'a ChatMessage>,
    /// How many newer ones are out of sight below.
    pub below: usize,
    pub total: usize,
}
/// The messages of the open tab, from the lowest visible one up, at most `rows` of them.
pub fn page(t: &Tcc, index: usize, rows: usize) -> Page<'_> {
    let at = current(t, index);
    let (Some(info), Some(state)) = (tab(t, index, at), t.chat.windows.get(index).and_then(|window| window.tabs.get(at))) else { return Page::default() };
    let (mut page, mut reached) = (Page::default(), false);
    for message in t.chat.messages.iter().filter(|message| shows(info, message)) {
        page.total += 1;
        reached |= state.scroll.is_none_or(|lowest| message.id <= lowest);
        if !reached { page.below += 1; } else if page.messages.len() < rows { page.messages.push(message); }
    }
    // The message it was scrolled to is gone, and all the older ones with it.
    if !reached && page.total > 0 {
        page.below = page.total - 1;
        page.messages.extend(t.chat.messages.iter().rev().find(|message| shows(info, message)));
    }
    page
}
/// Show the open tab with this many newer messages out of sight.
fn set_below(t: &mut Tcc, index: usize, below: usize) {
    let at = current(t, index);
    let lowest = if below == 0 { None } else {
        let Some(info) = tab(t, index, at) else { return };
        t.chat.messages.iter().filter(|message| shows(info, message)).take(below + 1).last().map(|message| message.id)
    };
    let Some(state) = state(t, index, at) else { return };
    if std::mem::replace(&mut state.scroll, lowest) != lowest { t.touch(WindowId::Chat(index)); }
}
/// `ItemsControl_OnMouseWheel`: one notch of the wheel. `above` is how many older messages are not fully in sight.
/// Away from the newest message new ones wait; back there they come in a few at a time.
pub fn wheel(t: &mut Tcc, index: usize, up: bool, above: usize) {
    let below = page(t, index, 0).below;
    if t.chat.windows.get(index).is_some_and(|window| window.collapsed) {
        return set_below(t, index, if up { below + COLLAPSED_STEP.min(above) } else { below.saturating_sub(COLLAPSED_STEP) });
    }
    let amount = t.settings.chat_scroll_amount.max(1) as usize;
    // The original compares with 120, the wheel's own number: up near the oldest ones it goes one by one.
    let step = if up && above <= 120 { 1 } else { amount };
    scroll_to(t, index, if up { below + step.min(above) } else { below.saturating_sub(step) });
}
/// Scroll so that `below` newer messages are out of sight, by the wheel or by the scroll bar.
pub fn scroll_to(t: &mut Tcc, index: usize, below: usize) {
    set_below(t, index, below);
    if below == 0 { take_from_queue(t, t.settings.chat_scroll_amount.max(1) as usize); }
    let waiting = !t.chat.queue.is_empty();
    set_paused(t, below > 0 || waiting);
}
/// `ScrollToBottom`, "Jump to present": every window shows its newest messages again.
pub fn jump(t: &mut Tcc) {
    for index in 0..t.chat.windows.len() {
        if t.chat.windows[index].tabs.iter_mut().fold(false, |moved, tab| tab.scroll.take().is_some() || moved) { t.touch(WindowId::Chat(index)); }
    }
    set_paused(t, false);
}
/// `ScrollToMessage`: open the tab and scroll to one of its messages.
pub fn go_to(t: &mut Tcc, index: usize, at: usize, id: u64) {
    windows::select_tab(t, index, at);
    let Some(info) = tab(t, index, at) else { return };
    let Some(below) = t.chat.messages.iter().filter(|message| shows(info, message)).position(|message| message.id == id) else { return };
    set_below(t, index, below);
    if below > 0 { set_paused(t, true); }
}
/// `SetPaused(v, message)`: hold new messages back where this one is shown, while the mouse is on its buttons.
pub fn hold(t: &mut Tcc, id: u64) {
    let Some(message) = super::find(t, id).cloned() else { return };
    for index in 0..t.chat.windows.len() {
        if tab(t, index, current(t, index)).is_some_and(|info| shows(info, &message)) { pause_window(t, index, true); }
    }
}

// ---- opening and closing
/// The "+" next to the tabs.
pub fn add(t: &mut Tcc, index: usize) {
    if saved(t, index).is_none() { return; }
    t.edit_settings(|s| s.chat_windows_settings[index].tabs.push(TabInfo { name: "New tab".into(), ..TabInfo::default() }));
    let last = t.chat.windows.get(index).map_or(0, |window| window.tabs.len().saturating_sub(1));
    windows::select_tab(t, index, last);
}
/// Close a tab, and its window with the last one.
pub fn remove(t: &mut Tcc, index: usize, at: usize) {
    let Some((_, state)) = take(t, index, at) else { return };
    if let Some(number) = state.settings { t.ui(UiAction::Hide(WindowId::ChatSettings(number))); }
    drop_if_empty(t, index);
    t.edit_settings(|_| {});
}
pub fn rename(t: &mut Tcc, number: usize, name: &str) { edit(t, number, |tab| tab.name = name.into()); }
/// Take a tab out of its window. The settings are told by the caller.
fn take(t: &mut Tcc, index: usize, at: usize) -> Option<(TabInfo, TabState)> {
    tab(t, index, at)?;
    let window = t.chat.windows.get_mut(index).filter(|window| at < window.tabs.len())?;
    let state = window.tabs.remove(at);
    window.popup = None;
    // `OpenTabSettings`: the one before the open tab is shown next.
    if at <= window.current_tab { window.current_tab = window.current_tab.saturating_sub(1); }
    let mut info = None;
    t.edit_quietly(|s| info = Some(s.chat_windows_settings[index].tabs.remove(at)));
    Some((info?, state))
}
fn put(t: &mut Tcc, index: usize, at: usize, (info, state): (TabInfo, TabState)) {
    let Some(window) = t.chat.windows.get_mut(index) else { return };
    let at = at.min(window.tabs.len());
    window.tabs.insert(at, state);
    (window.current_tab, window.popup) = (at, None);
    t.edit_quietly(|s| s.chat_windows_settings[index].tabs.insert(at, info));
}
/// `RemoveEmptyChatWindows`. The windows after it take its number, and so the place of another one.
fn drop_if_empty(t: &mut Tcc, index: usize) -> bool {
    if saved(t, index).is_none_or(|window| !window.tabs.is_empty()) { return false; }
    t.edit_quietly(|s| { s.chat_windows_settings.remove(index); });
    if index < t.chat.windows.len() { t.chat.windows.remove(index); }
    // The paused one may be the one that is gone.
    let paused = t.chat.windows.iter().any(|window| window.paused);
    if t.chat.paused != paused { set_paused(t, paused); }
    t.touch_all();
    t.ui(UiAction::ReloadPositions);
    true
}

// ---- dragging
/// Move a tab to another place among the tabs of its window.
pub fn reorder(t: &mut Tcc, index: usize, from: usize, to: usize) {
    let Some(window) = t.chat.windows.get_mut(index).filter(|window| from != to && from.max(to) < window.tabs.len()) else { return };
    let state = window.tabs.remove(from);
    window.tabs.insert(to, state);
    window.popup = None;
    window.current_tab = match window.current_tab {
        at if at == from => to,
        at if from < at && at <= to => at - 1,
        at if to <= at && at < from => at + 1,
        at => at,
    };
    t.edit_quietly(|s| { let tabs = &mut s.chat_windows_settings[index].tabs; let tab = tabs.remove(from); tabs.insert(to, tab); });
    t.touch(WindowId::Chat(index));
}
/// `ChatTabClient.GetNewHost`: a window of its own for a tab, at a place on the game's screen (0 to 1). Gives its number.
pub fn tear_off(t: &mut Tcc, index: usize, at: usize, x: f64, y: f64) -> Option<usize> {
    if saved(t, index)?.tabs.len() < 2 { return None; }
    let (info, state) = take(t, index, at)?;
    t.edit_settings(|s| s.chat_windows_settings.push(windows::new_window(x, y, vec![info])));
    let new = t.chat.windows.len() - 1;
    if let Some(tab) = self::state(t, new, 0) { *tab = state; }
    Some(new)
}
/// Drop the only tab of a window among the tabs of another one; its own window closes.
pub fn merge(t: &mut Tcc, index: usize, into: usize, at: usize) {
    if index == into || saved(t, into).is_none() { return; }
    let Some(tab) = take(t, index, 0) else { return };
    put(t, into, at, tab);
    drop_if_empty(t, index);
    t.edit_settings(|_| {});
}
/// Mark the window a dragged tab would land in.
pub fn set_drop_target(t: &mut Tcc, target: Option<usize>) {
    for index in 0..t.chat.windows.len() {
        let here = target == Some(index);
        if std::mem::replace(&mut t.chat.windows[index].drop_here, here) != here { t.touch(WindowId::Chat(index)); }
    }
}

// ---- what opens next to a window
/// One at a time, like `TabOpened`. `None` closes it.
pub fn set_popup(t: &mut Tcc, index: usize, popup: Option<Popup>) {
    for at in 0..t.chat.windows.len() {
        let wanted = popup.filter(|_| at == index);
        if std::mem::replace(&mut t.chat.windows[at].popup, wanted) != wanted { t.touch(WindowId::Chat(at)); }
    }
}
pub fn popup(t: &Tcc) -> Option<(usize, Popup)> { t.chat.windows.iter().enumerate().find_map(|(index, window)| Some((index, window.popup?))) }
/// `CanCollapse`: a window that may not collapse does not stay collapsed either.
pub fn set_can_collapse(t: &mut Tcc, index: usize, on: bool) {
    t.edit_settings(|s| if let Some(window) = s.chat_windows_settings.get_mut(index) { (window.can_collapse, window.stays_collapsed) = (on, on && window.stays_collapsed); });
}

// ---- the settings of a tab
/// Every tab has a settings window of its own, and several may be open.
pub fn open_settings(t: &mut Tcc, index: usize, at: usize) {
    let used: Vec<usize> = t.chat.windows.iter().flat_map(|window| &window.tabs).filter_map(|tab| tab.settings).collect();
    let free = (0..).find(|number| !used.contains(number)).unwrap_or(0);
    let Some(state) = state(t, index, at) else { return };
    let number = *state.settings.get_or_insert(free);
    // The chat stays while the player is busy with its settings.
    visibility::set_force_focused(t, true);
    t.touch(WindowId::ChatSettings(number));
    t.ui(UiAction::Show(WindowId::ChatSettings(number)));
}
pub fn settings_closed(t: &mut Tcc, number: usize) {
    for tab in t.chat.windows.iter_mut().flat_map(|window| &mut window.tabs) { if tab.settings == Some(number) { tab.settings = None; } }
    set_dragging(t, false);
}
/// The chat windows stay visible while one of their tabs is dragged, or its settings are open.
pub fn set_dragging(t: &mut Tcc, on: bool) {
    let open = t.chat.windows.iter().any(|window| window.tabs.iter().any(|tab| tab.settings.is_some()));
    visibility::set_force_focused(t, on || open);
}
/// The window and tab a settings window is for.
pub fn edited(t: &Tcc, number: usize) -> Option<(usize, usize)> {
    t.chat.windows.iter().enumerate().find_map(|(index, window)| Some((index, window.tabs.iter().position(|tab| tab.settings == Some(number))?)))
}
pub fn edit(t: &mut Tcc, number: usize, change: impl FnOnce(&mut TabInfo)) {
    let Some((index, at)) = edited(t, number) else { return };
    t.edit_settings(|s| if let Some(tab) = s.chat_windows_settings.get_mut(index).and_then(|window| window.tabs.get_mut(at)) { change(tab); });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{chat, testing, Action, ChatChannel};

    fn started() -> Tcc {
        let mut t = testing::tcc();
        let now = t.now;
        t.tick(now);
        t.take_actions();
        t
    }
    fn say(t: &mut Tcc, channel: ChatChannel, text: &str) -> u64 {
        let message = chat::create(t, channel, "Foglio", text);
        let id = message.id;
        chat::add_message(t, message);
        id
    }
    fn names(t: &Tcc, index: usize) -> Vec<&str> { t.settings.chat_windows_settings[index].tabs.iter().map(|tab| tab.name.as_str()).collect() }
    fn lowest(t: &Tcc) -> Option<u64> { page(t, 0, 5).messages.first().map(|message| message.id) }

    #[test]
    fn the_wheel_holds_new_messages_back_until_the_end_is_reached() {
        let mut t = started();
        let ids: Vec<u64> = (0..20).map(|n| say(&mut t, ChatChannel::Say, &format!("line {n}"))).collect();
        assert_eq!((lowest(&t), page(&t, 0, 5).total), (Some(ids[19]), 20));
        wheel(&mut t, 0, true, 15);
        wheel(&mut t, 0, true, 14);
        assert_eq!((lowest(&t), page(&t, 0, 5).below), (Some(ids[17]), 2));
        let late = [say(&mut t, ChatChannel::Say, "late one"), say(&mut t, ChatChannel::Say, "late two")];
        assert_eq!((t.chat.queue.len(), lowest(&t)), (2, Some(ids[17])));
        wheel(&mut t, 0, false, 15);
        wheel(&mut t, 0, false, 15);
        // One waiting message per notch at the end, and pausing goes on until all are in.
        assert_eq!((lowest(&t), t.chat.paused), (Some(late[0]), true));
        wheel(&mut t, 0, false, 15);
        assert_eq!((lowest(&t), t.chat.paused), (Some(late[1]), false));
        wheel(&mut t, 0, true, 15);
        say(&mut t, ChatChannel::Say, "later");
        jump(&mut t);
        assert!(!t.chat.paused && t.chat.queue.is_empty() && page(&t, 0, 5).below == 0);
    }
    #[test]
    fn long_lists_scroll_by_the_amount_of_the_settings() {
        let mut t = started();
        t.settings.chat_scroll_amount = 4;
        for n in 0..200 { say(&mut t, ChatChannel::Say, &format!("line {n}")); }
        wheel(&mut t, 0, true, 190);
        assert_eq!(page(&t, 0, 5).below, 4);
        wheel(&mut t, 0, true, 100);
        assert_eq!(page(&t, 0, 5).below, 5);
        wheel(&mut t, 0, true, 0);
        assert_eq!(page(&t, 0, 5).below, 5, "nothing more above");
    }
    #[test]
    fn a_collapsed_window_scrolls_without_pausing() {
        let mut t = started();
        let ids: Vec<u64> = (0..20).map(|n| say(&mut t, ChatChannel::Say, &format!("line {n}"))).collect();
        t.chat.windows[0].collapsed = true;
        wheel(&mut t, 0, true, 15);
        assert!(!t.chat.paused);
        say(&mut t, ChatChannel::Say, "new");
        assert_eq!((lowest(&t), page(&t, 0, 5).below), (Some(ids[16]), 4), "what is read stays in place");
    }
    #[test]
    fn going_to_a_message_opens_its_tab() {
        let mut t = started();
        let wanted = say(&mut t, ChatChannel::Guild, "hello guild");
        for n in 0..5 { say(&mut t, ChatChannel::Guild, &format!("g{n}")); say(&mut t, ChatChannel::Say, &format!("s{n}")); }
        go_to(&mut t, 0, 1, wanted);
        assert_eq!((current(&t, 0), page(&t, 0, 5).below, lowest(&t), t.chat.paused), (1, 5, Some(wanted), true));
    }
    #[test]
    fn tabs_move_with_everything_they_know() {
        let mut t = started();
        t.chat.windows[0].tabs[1].pinned = Some(7);
        windows::select_tab(&mut t, 0, 1);
        reorder(&mut t, 0, 1, 3);
        assert_eq!(names(&t, 0), ["All", "Group", "Whisper", "Guild", "System"]);
        assert_eq!((current(&t, 0), t.chat.windows[0].tabs[3].pinned), (3, Some(7)));
        reorder(&mut t, 0, 4, 0);
        assert_eq!((names(&t, 0)[0], current(&t, 0)), ("System", 4));

        assert_eq!(tear_off(&mut t, 0, 4, 0.5, 0.25), Some(1));
        assert_eq!((names(&t, 1), t.chat.windows[1].tabs[0].pinned), (vec!["Guild"], Some(7)));
        assert_eq!((names(&t, 0).len(), current(&t, 0), t.chat.windows[0].tabs.len()), (4, 3, 4));
        assert_eq!(tear_off(&mut t, 1, 0, 0., 0.), None, "a window with one tab is moved itself");

        merge(&mut t, 1, 0, 2);
        assert_eq!((t.chat.windows.len(), names(&t, 0)), (1, vec!["System", "All", "Guild", "Group", "Whisper"]));
        assert_eq!((current(&t, 0), t.chat.windows[0].tabs[2].pinned), (2, Some(7)));
    }
    #[test]
    fn the_last_tab_takes_its_window_along() {
        let mut t = started();
        tear_off(&mut t, 0, 0, 0.5, 0.5);
        tear_off(&mut t, 0, 0, 0.6, 0.5);
        t.take_actions();
        open_settings(&mut t, 1, 0);
        t.chat.windows[2].tabs[0].pinned = Some(9);
        remove(&mut t, 1, 0);
        assert_eq!((t.chat.windows.len(), names(&t, 1), t.chat.windows[1].tabs[0].pinned), (2, vec!["Guild"], Some(9)));
        let actions = t.take_actions();
        assert!(actions.contains(&Action::Ui(UiAction::Hide(WindowId::ChatSettings(0)))) && actions.contains(&Action::Ui(UiAction::ReloadPositions)));
    }
    #[test]
    fn settings_windows_follow_their_tab() {
        let mut t = started();
        open_settings(&mut t, 0, 0);
        open_settings(&mut t, 0, 2);
        open_settings(&mut t, 0, 2);
        assert_eq!((edited(&t, 0), edited(&t, 1)), (Some((0, 0)), Some((0, 2))));
        reorder(&mut t, 0, 2, 4);
        rename(&mut t, 1, "Party");
        assert_eq!(names(&t, 0)[4], "Party");
        settings_closed(&mut t, 0);
        assert!(t.visibility.force_focused);
        settings_closed(&mut t, 1);
        assert!(!t.visibility.force_focused);
    }
    #[test]
    fn a_new_tab_is_opened() {
        let mut t = started();
        add(&mut t, 0);
        assert_eq!((names(&t, 0).last().copied(), current(&t, 0)), (Some("New tab"), 5));
        set_popup(&mut t, 0, Some(Popup::Important(1)));
        assert_eq!(popup(&t), Some((0, Popup::Important(1))));
        set_popup(&mut t, 0, None);
        assert_eq!(popup(&t), None);
        t.settings.chat_windows_settings[0].stays_collapsed = true;
        set_can_collapse(&mut t, 0, false);
        assert!(!t.settings.chat_windows_settings[0].stays_collapsed);
    }
}
