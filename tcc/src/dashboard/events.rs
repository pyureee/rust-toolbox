//! Today's timed events, by the server's clock (`DailyEvent`, `EventGroup`, `LoadEvents`).
//! The player keeps them in `resources/config/events/events-<region>.xml`; TCC starts them off with an example.
use crate::{files, game::daily, MessageBoxType, Tcc, WindowId};
use anyhow::{bail, Context, Result};
use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, Timelike};
use std::path::PathBuf;

pub(super) const BROKEN: &str = "dashboard.events";
const DAY: i64 = 24 * 60;

#[derive(Clone, Debug, PartialEq)]
pub struct DailyEvent {
    pub name: String,
    /// `RRGGBB`.
    pub color: String,
    pub start: NaiveDateTime,
    /// In minutes. `shown` ends at midnight, `length` may go on.
    shown: i64,
    length: i64,
    /// The time came from the server, so it is final.
    happened: bool,
}
impl DailyEvent {
    pub fn new(name: &str, color: &str, day: NaiveDate, start: i64, length: i64) -> Self {
        let start = start.clamp(0, DAY - 1);
        Self { name: name.into(), color: color.into(), start: day.and_time(NaiveTime::MIN) + TimeDelta::minutes(start), shown: length.min(DAY - start), length, happened: false }
    }
    /// Which part of the day is over when it starts.
    pub fn start_factor(&self) -> f32 { day_factor(self.start) }
    /// Which part of the day it takes.
    pub fn length_factor(&self) -> f32 { self.shown as f32 / DAY as f32 }
    /// It starts in the next quarter of an hour.
    pub fn is_close(&self, now: NaiveDateTime) -> bool { let left = self.start - now; left > TimeDelta::zero() && left <= TimeDelta::minutes(15) }
    pub fn tooltip(&self) -> String {
        let end = if self.length > 0 { format!(" to {}", (self.start + TimeDelta::minutes(self.length)).format("%H:%M")) } else { String::new() };
        format!("{} {}{end}", self.name, self.start.format("%H:%M"))
    }
}
/// The part of its day that is over at a time.
pub fn day_factor(time: NaiveDateTime) -> f32 { (time.hour() * 60 + time.minute()) as f32 / DAY as f32 }

#[derive(Clone, Debug, PartialEq)]
pub struct EventGroup {
    pub name: String,
    /// Its events happen once a day at a time only the server knows: the guild BAM.
    pub remote: bool,
    pub tooltip: String,
    pub events: Vec<DailyEvent>,
}
/// `EU server time`.
pub fn marker_name(t: &Tcc) -> String { format!("{} server time", t.daily.region.name()) }

pub(super) fn path(t: &Tcc) -> PathBuf { t.folder.join(format!("resources/config/events/events-{}.xml", t.daily.region.name())) }
const EXAMPLE: &str = r##"<?xml version="1.0" encoding="utf-8"?>
<Events>
  <EventGroup name="Example event group">
    <Event name="Example Event" days="*" start="12:00" end="15:00" color="ff5566" />
    <Event name="Example event 2" days="*" start="16:00" duration="3:00" color="ff5566" />
  </EventGroup>
</Events>
"##;

pub(super) fn load(t: &mut Tcc) {
    t.touch(WindowId::Dashboard);
    t.dashboard.event_groups.clear();
    t.dashboard.special_events.clear();
    if t.folder.as_os_str().is_empty() { return; }
    let path = path(t);
    if !path.exists() {
        if let Err(error) = files::write(&path, EXAMPLE.as_bytes()) { t.log(format!("Could not write an example of the events file: {error:#}")); }
    }
    let now = daily::server_time(t);
    match std::fs::read_to_string(&path).map_err(Into::into).and_then(|text| read(text.trim_start_matches('\u{feff}'), now)) {
        Ok(groups) => {
            t.dashboard.event_groups = groups;
            t.dashboard.special_events = vec![DailyEvent::new("Reset", "ff0000", now.date(), t.daily.reset_hour as i64 * 60, 0)];
        }
        Err(error) => {
            let region = t.daily.region.name();
            t.log(format!("Could not read events-{region}.xml: {error:#}"));
            if !std::mem::replace(&mut t.dashboard.asked_about_events, true) {
                t.ask(BROKEN, 0, "TCC", &format!("There was an error while reading events-{region}.xml. Manually correct the error and press Yes to try again, else press No to \
                    build a default config file."), MessageBoxType::ConfirmationWithYesNo);
            }
        }
    }
    place_guild_bam(t);
    // `SetGuildBamTime(false)`: only worth asking when there is an event that waits for it.
    if t.game.logged && waiting(t, now) { daily::request_guild_bam(t); }
}
fn waiting(t: &Tcc, now: NaiveDateTime) -> bool {
    t.dashboard.event_groups.iter().filter(|g| g.remote).any(|g| g.events.iter().any(|e| !e.happened && now >= e.start))
}
/// `UpdateFromServer`: from the time on that it could come, the event waits for the real one.
pub(super) fn place_guild_bam(t: &mut Tcc) {
    let (now, Some(time)) = (daily::server_time(t), t.daily.guild_bam.map(|at| daily::to_server(t, at))) else { return };
    for event in t.dashboard.event_groups.iter_mut().filter(|g| g.remote).flat_map(|g| &mut g.events) {
        if event.happened || now < event.start || time < event.start { continue; }
        (event.start, event.shown, event.length, event.happened) = (time, 0, 0, true);
    }
    t.touch(WindowId::Dashboard);
}

/// The groups of the file that have something today.
fn read(text: &str, now: NaiveDateTime) -> Result<Vec<EventGroup>> {
    let document = roxmltree::Document::parse(text)?;
    let (today, yesterday) = (now.weekday(), now.weekday().pred());
    let mut groups: Vec<EventGroup> = vec![];
    for node in document.descendants().filter(|n| n.has_tag_name("EventGroup")) {
        let name = node.attribute("name").unwrap_or("Event");
        let start = node.attribute("start").map(date).transpose()?;
        // The last day is part of it.
        let end = node.attribute("end").map(date).transpose()?.map(|end| end + TimeDelta::days(1));
        if start.is_some_and(|start| now < start) || end.is_some_and(|end| now > end) { continue; }
        let mut group = EventGroup { name: name.into(), remote: node.attribute("remote").is_some_and(|r| r.trim().eq_ignore_ascii_case("true")), tooltip: span(name, start, end), events: vec![] };
        for event in node.descendants().filter(|n| n.has_tag_name("Event")) {
            let get = |name: &str| event.attribute(name).with_context(|| format!("An event of \"{}\" has no {name}", group.name));
            let days = get("days")?;
            let (mut is_today, mut is_yesterday) = (days == "*", days == "*");
            if days != "*" { for day in days.split(',') { let day = weekday(day)?; is_today |= day == today; is_yesterday |= day == yesterday; } }
            if !is_today && !is_yesterday { continue; }
            let (name, start, color) = (get("name")?, minutes(get("start")?)?, event.attribute("color").unwrap_or("5599ff"));
            let length = match (event.attribute("duration"), event.attribute("end")) {
                (Some(duration), _) => minutes(duration)?,
                (None, Some(end)) => { let end = minutes(end)?; if end < start { end + DAY - start } else { end - start } }
                (None, None) => 0,
            };
            // The original draws events that go past midnight wrongly; here each day gets its part.
            if is_today { group.events.push(DailyEvent::new(name, color, now.date(), start, length)); }
            if is_yesterday && start + length > DAY { group.events.push(DailyEvent::new(name, color, now.date(), 0, start + length - DAY)); }
        }
        if group.events.is_empty() { continue; }
        match groups.iter_mut().find(|g| g.name == group.name) { Some(same) => same.events.append(&mut group.events), None => groups.push(group) }
    }
    Ok(groups)
}
fn span(name: &str, start: Option<NaiveDateTime>, end: Option<NaiveDateTime>) -> String {
    let written = |time: NaiveDateTime| time.format(if time.time() == NaiveTime::MIN { "%d/%m/%Y" } else { "%d/%m/%Y %H:%M" }).to_string();
    match (start, end) {
        (None, None) => format!("{name} (permanent)"),
        _ => format!("{name}: from {} to {}", start.map_or("the beginning".into(), written), end.map_or("the end".into(), written)),
    }
}
/// `Monday`, or a number with Sunday as 0.
fn weekday(text: &str) -> Result<chrono::Weekday> {
    let text = text.trim();
    if let Ok(number) = text.parse::<u8>() { return chrono::Weekday::try_from((number + 6) % 7).ok().with_context(|| format!("Unknown day {text}")); }
    text.parse().ok().with_context(|| format!("Unknown day \"{text}\""))
}
/// `15:30`, `3:00 PM` or just `15`, in minutes.
fn minutes(text: &str) -> Result<i64> {
    let lower = text.trim().to_lowercase();
    let (clock, afternoon) = match (lower.strip_suffix("pm"), lower.strip_suffix("am")) { (Some(t), _) => (t, Some(true)), (_, Some(t)) => (t, Some(false)), _ => (lower.as_str(), None) };
    let mut parts = clock.trim().split(':').map(|part| part.trim().parse::<i64>().ok());
    let (Some(Some(hours)), Some(minutes)) = (parts.next(), parts.next().unwrap_or(Some(0))) else { bail!("\"{text}\" is not a time") };
    if !(0..=24).contains(&hours) || !(0..60).contains(&minutes) { bail!("\"{text}\" is not a time"); }
    let hours = match afternoon { Some(true) if hours < 12 => hours + 12, Some(false) if hours == 12 => 0, _ => hours };
    Ok(hours * 60 + minutes)
}
/// A day, with or without a time, in the usual ways to write one.
fn date(text: &str) -> Result<NaiveDateTime> {
    let text = text.trim().replace('T', " ");
    let (day, time) = text.split_once(' ').map_or((text.as_str(), None), |(day, time)| (day, Some(time)));
    let day = ["%Y-%m-%d", "%Y/%m/%d", "%Y.%m.%d", "%d/%m/%Y", "%m/%d/%Y", "%d.%m.%Y", "%d-%m-%Y"].iter().find_map(|format| NaiveDate::parse_from_str(day, format).ok())
        .with_context(|| format!("\"{text}\" is not a date"))?;
    Ok(day.and_time(NaiveTime::MIN) + TimeDelta::minutes(time.map(minutes).transpose()?.unwrap_or(0)))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(text: &str) -> NaiveDateTime { NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap() }
    fn names(xml: &str, now: &str) -> Vec<String> { read(xml, at(now)).unwrap().iter().flat_map(|g| &g.events).map(DailyEvent::tooltip).collect() }

    #[test]
    fn the_example_can_be_read() {
        assert_eq!(names(EXAMPLE, "2024-05-08 10:00"), ["Example Event 12:00 to 15:00", "Example event 2 16:00 to 19:00"]);
        let groups = read(EXAMPLE, at("2024-05-08 10:00")).unwrap();
        assert_eq!((groups.len(), groups[0].tooltip.as_str()), (1, "Example event group (permanent)"));
        assert_eq!((groups[0].events[0].start_factor(), groups[0].events[0].length_factor()), (0.5, 0.125));
    }
    #[test]
    fn events_follow_their_days_and_go_past_midnight() {
        // 2024-05-12 is a Sunday, the day after is a new week for the original.
        let xml = r#"<Events><EventGroup name="A" start="2024-05-01" end="12/05/2024"><Event name="late" days="Saturday" start="22:30" duration="3:00"/>
            <Event name="end" days="Sunday,Monday" start="23:00" end="1:00"/></EventGroup></Events>"#;
        assert_eq!(names(xml, "2024-05-11 10:00"), ["late 22:30 to 01:30"]);
        assert_eq!(names(xml, "2024-05-12 10:00"), ["late 00:00 to 01:30", "end 23:00 to 01:00"]);
        assert_eq!(names(xml, "2024-05-13 10:00"), Vec::<String>::new());
        let groups = read(xml, at("2024-05-11 10:00")).unwrap();
        assert_eq!((groups[0].events[0].length_factor(), groups[0].tooltip.as_str()), (90. / 1440., "A: from 01/05/2024 to 13/05/2024"));
    }
    #[test]
    fn groups_with_one_name_become_one_and_mistakes_are_told() {
        let xml = |days: &str| format!(r#"<Events><EventGroup name="A"><Event name="x" days="{days}" start="1:00"/></EventGroup><EventGroup name="A"><Event name="y" days="*" start="2:00"/></EventGroup></Events>"#);
        assert_eq!(names(&xml("*"), "2024-05-08 10:00"), ["x 01:00", "y 02:00"]);
        assert_eq!(read(&xml("*"), at("2024-05-08 10:00")).unwrap().len(), 1);
        assert!(read(&xml("Someday"), at("2024-05-08 10:00")).is_err());
        assert_eq!((minutes("12:15 am").unwrap(), minutes("3:00 PM").unwrap(), minutes("24:00").unwrap()), (15, 900, 1440));
        assert!(minutes("25:00").is_err() && minutes("noon").is_err());
    }
    #[test]
    fn events_are_close_in_the_last_quarter_of_an_hour() {
        let event = DailyEvent::new("x", "", at("2024-05-08 00:00").date(), 720, 0);
        assert!(!event.is_close(at("2024-05-08 11:44")) && event.is_close(at("2024-05-08 11:45")) && event.is_close(at("2024-05-08 11:59")));
        assert!(!event.is_close(at("2024-05-08 12:00")));
    }
}
