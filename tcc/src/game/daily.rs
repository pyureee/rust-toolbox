//! The server's clock, daily and weekly resets, timed events and the guild BAM (`GameEventManager`).
use crate::{dashboard, enums::*, settings, text, Event, HttpRequest, Module, Tcc};
use chrono::{DateTime, NaiveDateTime};

#[derive(Clone, Debug)]
pub struct State {
    pub region: Region,
    /// Minutes the server's clock is ahead of UTC.
    pub server_offset_minutes: i32,
    pub reset_hour: u32,
    /// When the guild BAM came, in ms since 1970: seen here, or told by TCC's own server (see `request_guild_bam`).
    pub guild_bam: Option<i64>,
    /// When dailies were last checked, in ms since 1970; read from its file the first time.
    last_run: Option<i64>,
    /// The minute of the last look at the clock, and the server's day then.
    minute: i64,
    day: i64,
    close_events_due: bool,
    request: Option<u64>,
}
impl Default for State {
    fn default() -> Self {
        Self { region: Region::EU, server_offset_minutes: 60, reset_hour: 6, guild_bam: None, last_run: None, minute: 0, day: 0,
            close_events_due: false, request: None }
    }
}
pub const MODULE: Module = Module { on_event, on_tick, ..Module::new("daily") };

/// When a region's server resets, and on which clock (`TeraServerTimeInfo`). Days count from Monday = 0.
struct ServerTime { offset_hours: i32, summer: Summer, vanguard_reset: i64, dungeon_reset: i64 }
enum Summer { Never, Europe, America }
const RESET_HOUR: u32 = 6;
fn server_time_of(region: Region) -> ServerTime {
    const TUESDAY: i64 = 1;
    const WEDNESDAY: i64 = 2;
    const THURSDAY: i64 = 3;
    let (offset_hours, summer) = match region {
        Region::EU => (1, Summer::Europe), Region::NA => (-6, Summer::America), Region::RU => (3, Summer::Never),
        Region::TW => (8, Summer::Never), Region::JP | Region::KR => (9, Summer::Never), Region::THA => (7, Summer::Never),
    };
    ServerTime { offset_hours, summer, vanguard_reset: if region == Region::NA { TUESDAY } else { WEDNESDAY }, dungeon_reset: THURSDAY }
}
const DAY: i64 = 86_400;
const HOUR: i64 = 3600;
/// Days since 1970 to the weekday, Monday = 0.
fn weekday(day: i64) -> i64 { (day + 3).rem_euclid(7) }
/// The first Sunday on or after this day of the month.
fn sunday_from(year: i32, month: u32, day: u32) -> i64 {
    let date = chrono::NaiveDate::from_ymd_opt(year, month, day).unwrap_or_default();
    let days = date.and_time(chrono::NaiveTime::MIN).and_utc().timestamp() / DAY;
    days + (6 - weekday(days))
}
/// Minutes the clock of a region's server is ahead of UTC at a moment (seconds since 1970), summer time included.
fn offset_minutes(region: Region, at: i64) -> i32 {
    let ServerTime { offset_hours, summer, .. } = server_time_of(region);
    let year = chrono::Datelike::year(&DateTime::from_timestamp(at, 0).unwrap_or_default());
    let is_summer = match summer {
        Summer::Never => false,
        // Last Sunday of March to last Sunday of October, at 1:00 UTC.
        Summer::Europe => (sunday_from(year, 3, 25) * DAY + HOUR..sunday_from(year, 10, 25) * DAY + HOUR).contains(&at),
        // Second Sunday of March to first Sunday of November, at 2:00 by the clock there.
        Summer::America => (sunday_from(year, 3, 8) * DAY + 8 * HOUR..sunday_from(year, 11, 1) * DAY + 7 * HOUR).contains(&at),
    };
    (offset_hours + is_summer as i32) * 60
}

/// A moment (ms since 1970) as the server's clock shows it.
pub fn to_server(t: &Tcc, at: i64) -> NaiveDateTime {
    DateTime::from_timestamp_millis(at + t.daily.server_offset_minutes as i64 * 60_000).unwrap_or_default().naive_utc()
}
/// `CurrentServerTime`.
pub fn server_time(t: &Tcc) -> NaiveDateTime { to_server(t, t.now) }
/// `CheckCloseEvents`: true during one tick every three minutes. The dashboard then counts the event groups
/// with an event starting in the next 15 minutes and warns at the floating button.
pub fn close_events_due(t: &Tcc) -> bool { t.daily.close_events_due }

/// `SetServerTimeZone`: follow the region of the current language.
fn set_region(t: &mut Tcc) {
    t.daily.region = Region::from_language(super::language(t));
    t.daily.reset_hour = RESET_HOUR;
    t.daily.server_offset_minutes = offset_minutes(t.daily.region, t.now / 1000);
    t.daily.day = server_seconds(t) / DAY;
    check_reset(t);
    dashboard::load_events(t);
}
fn server_seconds(t: &Tcc) -> i64 { t.now / 1000 + t.daily.server_offset_minutes as i64 * 60 }

fn on_event(t: &mut Tcc, event: &Event) {
    match event {
        Event::LoggedIn | Event::DbLoaded => set_region(t),
        Event::Settings if t.daily.region != Region::from_language(super::language(t)) => set_region(t),
        Event::Http { id, result } if t.daily.request == Some(*id) => {
            t.daily.request = None;
            match result.as_ref().ok().and_then(|text| text.trim().parse::<i64>().ok()) {
                Some(seconds) => { t.daily.guild_bam = Some(seconds * 1000); dashboard::guild_bam_changed(t); }
                None => {
                    t.say(text::CANNOT_RETRIEVE_GBAM);
                    t.notify("Guild BAM", text::CANNOT_RETRIEVE_GBAM, NotificationType::Error);
                }
            }
        }
        _ => {}
    }
}
/// `CheckNewDay`, once a minute.
fn on_tick(t: &mut Tcc) {
    t.daily.close_events_due = false;
    let minute = t.now / 60_000;
    if std::mem::replace(&mut t.daily.minute, minute) == minute { return; }
    t.daily.server_offset_minutes = offset_minutes(t.daily.region, t.now / 1000);
    t.daily.close_events_due = minute % 3 == 0;
    check_reset(t);
    let day = server_seconds(t) / DAY;
    if std::mem::replace(&mut t.daily.day, day) != day { dashboard::load_events(t); }
}

// ---- resets
/// The last time it was the reset hour (on that weekday, if one is given), by the server's clock.
fn last_reset(now: i64, hour: u32, day: Option<i64>) -> i64 {
    let hour = hour as i64 * HOUR;
    let today = (now - hour).div_euclid(DAY);
    (today - day.map_or(0, |day| (weekday(today) - day).rem_euclid(7))) * DAY + hour
}
/// `CheckReset`: forget what was done before the server's last reset. The original compares with the PC's own clock and
/// only knows weekly resets of today; this one uses the server's clock and catches up on resets missed while TCC was off.
fn check_reset(t: &mut Tcc) {
    // Without characters or tables there is nothing to reset yet, and the reset must not count as done.
    if t.game.account.characters.is_empty() || !t.db.is_loaded() { return; }
    let last = match t.daily.last_run { Some(at) => at, None => load_last_run(t).unwrap_or(t.now) };
    let first = t.daily.last_run.is_none();
    let info = server_time_of(t.daily.region);
    let (now, hour, offset) = (server_seconds(t), t.daily.reset_hour, t.daily.server_offset_minutes as i64 * 60);
    let missed = |day| last / 1000 + offset < last_reset(now, hour, day);
    let (daily, dungeons, vanguard) = (missed(None), missed(Some(info.dungeon_reset)), missed(Some(info.vanguard_reset)));
    t.daily.last_run = Some(t.now);
    if daily {
        dashboard::reset_daily(t);
        if dungeons { dashboard::reset_weekly_dungeons(t); }
        if vanguard { dashboard::reset_weekly_vanguard(t); }
        dashboard::save_characters(t);
    }
    if daily || first { save_last_run(t); }
}
const LAST_RUN_FILE: &str = "last-run.txt";
/// The original kept it in its settings file, as a date.
fn load_last_run(t: &Tcc) -> Option<i64> {
    if let Ok(text) = std::fs::read_to_string(t.folder.join(LAST_RUN_FILE)) { return text.trim().parse().ok(); }
    let old = std::fs::read_to_string(t.folder.join(settings::FILE)).ok()?;
    let old: serde_json::Value = serde_json::from_str(old.trim_start_matches('\u{feff}')).ok()?;
    Some(DateTime::parse_from_rfc3339(old.get("LastRun")?.as_str()?).ok()?.timestamp_millis())
}
fn save_last_run(t: &mut Tcc) {
    if !t.folder.is_dir() { return; }
    if let Err(error) = crate::files::write(&t.folder.join(LAST_RUN_FILE), t.now.to_string().as_bytes()) {
        t.log(format!("Could not save the time of the daily reset: {error:#}"));
    }
}

// ---- guild BAM
fn bam_url(t: &Tcc) -> String {
    format!("https://tcc-web-99a64.firebaseapp.com/bam?srv={}&reg={}", t.game.server.id, t.daily.region.name())
}
/// `RetrieveGuildBamDateTime`: ask TCC's server when this server's guild BAM came. `dashboard::guild_bam_changed` is called with the answer.
pub fn request_guild_bam(t: &mut Tcc) {
    if t.daily.request.is_some() { return; }
    let request = HttpRequest { method: "GET", url: bam_url(t), ..HttpRequest::default() };
    t.daily.request = Some(t.http(request));
}
/// The guild BAM is about to appear: tell TCC's server and the dashboard. The message to Discord is `interop::discord`'s.
pub fn guild_bam_spawned(t: &mut Tcc) {
    let request = HttpRequest { method: "POST", url: bam_url(t) + "&post", body: Some(String::new()), ..HttpRequest::default() };
    t.http(request);
    t.daily.guild_bam = Some(t.now);
    dashboard::guild_bam_changed(t);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{game::Character, testing};
    fn at(text: &str) -> i64 { DateTime::parse_from_rfc3339(text).unwrap().timestamp() }

    #[test]
    fn servers_follow_their_own_summer_time() {
        for (region, time, hours) in [
            (Region::EU, "2024-03-31T00:59:00Z", 1), (Region::EU, "2024-03-31T01:00:00Z", 2), (Region::EU, "2024-10-27T00:59:00Z", 2),
            (Region::EU, "2024-10-27T01:00:00Z", 1), (Region::NA, "2024-03-10T07:59:00Z", -6), (Region::NA, "2024-03-10T08:00:00Z", -5),
            (Region::NA, "2024-11-03T06:59:00Z", -5), (Region::NA, "2024-11-03T07:00:00Z", -6), (Region::RU, "2024-07-01T00:00:00Z", 3),
            (Region::JP, "2024-07-01T00:00:00Z", 9), (Region::THA, "2024-07-01T00:00:00Z", 7),
        ] { assert_eq!(offset_minutes(region, at(time)), hours * 60, "{region:?} {time}"); }
    }
    #[test]
    fn the_last_reset_is_found_by_day_and_by_weekday() {
        // 2024-05-08 is a Wednesday.
        let reset = |now: &str, day| last_reset(at(now), 6, day);
        assert_eq!(reset("2024-05-08T06:00:00Z", None), at("2024-05-08T06:00:00Z"));
        assert_eq!(reset("2024-05-08T05:59:59Z", None), at("2024-05-07T06:00:00Z"));
        assert_eq!(reset("2024-05-08T06:00:00Z", Some(2)), at("2024-05-08T06:00:00Z"));
        assert_eq!(reset("2024-05-08T05:59:59Z", Some(2)), at("2024-05-01T06:00:00Z"));
        assert_eq!(reset("2024-05-08T12:00:00Z", Some(3)), at("2024-05-02T06:00:00Z"));
    }
    #[test]
    fn the_time_of_the_last_reset_is_remembered_and_taken_over_from_the_original() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join(settings::FILE), "\u{feff}{\"LastRun\":\"2024-05-07T20:00:00.1234567+02:00\"}").unwrap();
        let mut t = testing::tcc();
        t.folder = folder.path().into();
        assert_eq!(load_last_run(&t), Some(at("2024-05-07T18:00:00Z") * 1000 + 123));
        t.now = at("2024-05-08T08:00:00Z") * 1000;
        t.game.account.characters.push(Character::default());
        crate::db::edit(&mut t, |db| db.language = "EU-EN".into());
        t.event(Event::DbLoaded);
        assert_eq!(load_last_run(&t), Some(t.now));
        // Nothing new until the next reset: 6:00 there is 4:00 UTC in summer.
        let before = t.now;
        t.tick(at("2024-05-09T03:59:00Z") * 1000);
        assert_eq!(load_last_run(&t), Some(before));
        t.tick(at("2024-05-09T04:00:00Z") * 1000);
        assert_eq!(load_last_run(&t), Some(t.now));
    }
    #[test]
    fn close_events_are_checked_every_three_minutes_for_one_tick() {
        let mut t = testing::tcc();
        let start = at("2024-05-08T08:00:00Z") * 1000;
        let due = |t: &mut Tcc, ms: i64| { t.tick(start + ms); close_events_due(t) };
        t.now = 0;
        assert!(due(&mut t, 0));
        assert!(!due(&mut t, 100));
        assert!(!due(&mut t, 60_000) && !due(&mut t, 120_000));
        assert!(due(&mut t, 180_000));
    }
    #[test]
    fn the_guild_bam_time_comes_from_the_web() {
        let mut t = testing::tcc();
        t.game.server.id = 2800;
        t.take_actions();
        request_guild_bam(&mut t);
        request_guild_bam(&mut t);
        let actions = t.take_actions();
        let [crate::Action::Http { id, request }] = &actions[..] else { panic!("{actions:?}") };
        assert_eq!(request.url, "https://tcc-web-99a64.firebaseapp.com/bam?srv=2800&reg=EU");
        t.event(Event::Http { id: *id, result: Ok("1715155200".into()) });
        assert_eq!(t.daily.guild_bam, Some(1_715_155_200_000));
    }
}
