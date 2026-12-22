//! Recent dungeon runs of a player, from moongourd.com (`KabedonManager`, `MoongourdPopupViewModel`).
use super::{ask, encoded, get, Request};
use crate::{actions::{UiAction, WindowId}, Tcc};
use serde_json::Value;

const MAX_ENCOUNTERS: usize = 5;
/// What the popup shows.
#[derive(Clone, Debug)]
pub struct State {
    pub player: String,
    /// Shown while there are no runs: loading, nothing found, or what went wrong.
    pub text: String,
    pub encounters: Vec<Encounter>,
    region: String,
    /// The current search, and its runs as they come in.
    number: u64,
    runs: Vec<(Encounter, bool)>,
}
impl Default for State {
    fn default() -> Self { Self { player: String::new(), text: "No data.".into(), encounters: vec![], region: String::new(), number: 0, runs: vec![] } }
}
/// One boss a player fought.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Encounter { pub dungeon: String, pub boss: String, pub area_id: u32, pub boss_id: u32, pub log_id: i64, pub dps: i64, pub deaths: i64, /** Its page. */ pub url: String }

/// Look a player up and show the result next to the player menu.
pub fn look_up(t: &mut Tcc, name: &str, region: &str) {
    let region = if region.starts_with("EU") { "EU" } else { region };
    let number = t.id();
    t.interop.moongourd = State { player: name.into(), text: "Loading...".into(), region: region.into(), number, ..State::default() };
    let url = format!("https://moongourd.com/api/mg/search?region={}&name={}&server={}", encoded(region), encoded(name), encoded(&t.game.server.name));
    ask(t, get(url), Request::Search(number));
    t.ui(UiAction::Show(WindowId::Moongourd));
    touch(t);
}
/// Open the page of a run in the browser.
pub fn browse(t: &mut Tcc, encounter: &Encounter) { t.ui(UiAction::OpenUrl(encounter.url.clone())); }

fn touch(t: &mut Tcc) { t.touch(WindowId::Moongourd); t.touch(WindowId::PlayerMenu); }
fn fail(t: &mut Tcc, error: &str) {
    let state = &mut t.interop.moongourd;
    state.text = format!("Failed to retrieve data.\n{error}");
    // Answers still under way belong to a search that is over.
    state.number = 0;
    state.runs.clear();
    touch(t);
}
/// Numbers come as numbers or as text.
fn number(value: &Value) -> Option<i64> { value.as_i64().or_else(|| value.as_f64().map(|v| v as i64)).or_else(|| value.as_str()?.trim().parse().ok()) }

/// The list of a player's runs: `[{"count": 1}, [run, ..]]`.
pub(super) fn found(t: &mut Tcc, search: u64, result: Result<&str, &str>) {
    if t.interop.moongourd.number != search { return; }
    let list = result.map_err(str::to_owned).and_then(|text| serde_json::from_str::<Value>(text).map_err(|error| error.to_string()));
    let list = match list { Ok(list) => list, Err(error) => return fail(t, &error) };
    let Some(entries) = list.get(1).and_then(Value::as_array) else { return fail(t, "The answer has no list of runs.") };
    let player = t.interop.moongourd.player.clone();
    let mut runs = vec![];
    for entry in entries.iter().filter(|entry| entry["playerName"] == player.as_str()).take(MAX_ENCOUNTERS) {
        let ids = (number(&entry["logId"]), number(&entry["zoneId"]).and_then(|n| u32::try_from(n).ok()), number(&entry["bossId"]).and_then(|n| u32::try_from(n).ok()));
        let (Some(log_id), Some(area_id), Some(boss_id)) = ids else { return fail(t, "A run has no number.") };
        // Moongourd's own address leaves North America out.
        let language = t.settings.last_language.to_lowercase();
        let place = match language.as_str() { "na" => String::new(), eu if eu.starts_with("eu") => "eu/".into(), other => format!("{other}/") };
        runs.push((Encounter { dungeon: t.db.region_name(area_id), boss: t.db.npc_name(boss_id, area_id), area_id, boss_id, log_id,
            url: format!("https://moongourd.com/{place}upload/{area_id}/{boss_id}/1/{log_id}"), ..Encounter::default() }, false));
    }
    t.interop.moongourd.runs = runs;
    let region = encoded(&t.interop.moongourd.region);
    for index in 0..t.interop.moongourd.runs.len() {
        let run = &t.interop.moongourd.runs[index].0;
        let url = format!("https://storage.googleapis.com/mg-uploads/{region}/{}/{}/1/{}.json", run.area_id, run.boss_id, run.log_id);
        ask(t, get(url), Request::Run(search, index));
    }
    finish(t);
}
/// The details of one run: `{"members": [{"playerName", "playerDps", "playerDeaths"}, ..]}`.
pub(super) fn run_read(t: &mut Tcc, search: u64, index: usize, result: Result<&str, &str>) {
    if t.interop.moongourd.number != search { return; }
    let read = result.map_err(str::to_owned).and_then(|text| {
        let log: Value = serde_json::from_str(text).map_err(|error| error.to_string())?;
        let member = log["members"].as_array().and_then(|all| all.iter().find(|m| m["playerName"] == t.interop.moongourd.player.as_str()));
        member.and_then(|m| Some((number(&m["playerDps"])?, number(&m["playerDeaths"])?))).ok_or_else(|| "The player is not in the run.".to_owned())
    });
    match read {
        Ok((dps, deaths)) => {
            if let Some((run, done)) = t.interop.moongourd.runs.get_mut(index) { (run.dps, run.deaths, *done) = (dps, deaths, true); }
            finish(t);
        }
        Err(error) => fail(t, &error),
    }
}
/// Show the runs once all of them are here.
fn finish(t: &mut Tcc) {
    let state = &mut t.interop.moongourd;
    if state.runs.iter().any(|(_, done)| !done) { return; }
    state.encounters = std::mem::take(&mut state.runs).into_iter().map(|(run, _)| run).collect();
    state.text = "No entries.".into();
    touch(t);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{testing, Action, Event};
    fn requests(t: &mut Tcc) -> Vec<(u64, String)> {
        t.take_actions().into_iter().filter_map(|a| if let Action::Http { id, request } = a { Some((id, request.url)) } else { None }).collect()
    }
    fn answer(t: &mut Tcc, id: u64, text: &str) { t.event(Event::Http { id, result: Ok(text.into()) }); }
    #[test]
    fn runs_are_listed_once_all_are_read() {
        let mut t = testing::tcc();
        (t.settings.last_language, t.game.server.name) = ("EU-EN".into(), "MT: The Dream".into());
        look_up(&mut t, "Foo", "EU-EN");
        assert_eq!(t.interop.moongourd.text, "Loading...");
        let search = requests(&mut t);
        assert_eq!(search[0].1, "https://moongourd.com/api/mg/search?region=EU&name=Foo&server=MT%3A%20The%20Dream");
        answer(&mut t, search[0].0, r#"[{"count":3},[{"playerName":"Foo","logId":"12","zoneId":9781,"bossId":1000},{"playerName":"Other","logId":"13","zoneId":1,"bossId":1},
            {"playerName":"Foo","logId":"14","zoneId":9781,"bossId":2000}]]"#);
        let logs = requests(&mut t);
        assert_eq!(logs[1].1, "https://storage.googleapis.com/mg-uploads/EU/9781/2000/1/14.json");
        let log = r#"{"members":[{"playerName":"Foo","playerDps":"1500000","playerDeaths":"2"}]}"#;
        answer(&mut t, logs[1].0, log);
        assert!(t.interop.moongourd.encounters.is_empty());
        answer(&mut t, logs[0].0, log);
        let runs = &t.interop.moongourd.encounters;
        assert_eq!((runs.len(), runs[0].log_id, runs[0].dps, runs[0].deaths, runs[0].url.as_str()), (2, 12, 1_500_000, 2, "https://moongourd.com/eu/upload/9781/1000/1/12"));
    }
    #[test]
    fn a_newer_search_replaces_the_old_one() {
        let mut t = testing::tcc();
        look_up(&mut t, "Foo", "NA");
        let old = requests(&mut t)[0].0;
        look_up(&mut t, "Bar", "NA");
        let new = requests(&mut t)[0].0;
        answer(&mut t, old, "nonsense");
        assert_eq!(t.interop.moongourd.text, "Loading...");
        answer(&mut t, new, "[{\"count\":0},[]]");
        assert_eq!(t.interop.moongourd.text, "No entries.");
        look_up(&mut t, "Bar", "NA");
        let id = requests(&mut t)[0].0;
        answer(&mut t, id, "nonsense");
        assert!(t.interop.moongourd.text.starts_with("Failed to retrieve data.\n"));
    }
}
