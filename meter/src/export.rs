use crate::{
    aggregate::{self, Selection, Summary},
    combat::{DamageKind, Hit},
    entity::PlayerKey,
    TICKS_PER_MILLISECOND,
};
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RotationHit {
    pub time: i32,
    #[serde(rename = "type")]
    pub kind: i32,
    pub crit: bool,
    pub dot: bool,
    pub skill_id: u32,
    pub amount: String,
    pub target: Option<String>,
}
/// Local export of Asura's RotationEnricher format. This never performs HTTP.
pub fn rotation(
    hits: &[Hit],
    player: PlayerKey,
    selection: Selection,
    first_tick: i64,
    pet_skill: impl Fn(&Hit) -> Option<u32>,
) -> Vec<RotationHit> {
    let range = aggregate::bounds(hits, selection);
    let mut hits: Vec<_> = hits
        .iter()
        .filter(|hit| {
            hit.source_player() == Some(player) && aggregate::selected(hit, selection, range)
        })
        .collect();
    hits.sort_by_key(|hit| hit.time);
    hits.into_iter()
        .map(|hit| RotationHit {
            time: ((hit.time - first_tick) / TICKS_PER_MILLISECOND) as i32,
            kind: match hit.kind() {
                DamageKind::Damage => 1,
                DamageKind::Heal => 2,
                DamageKind::Mana => 3,
                DamageKind::Counter => 4,
            },
            crit: hit.critical(),
            dot: hit.periodic(),
            skill_id: pet_skill(hit).unwrap_or(hit.skill),
            amount: hit.amount.to_string(),
            target: (hit.target != u64::MAX).then(|| hit.target.to_string()),
        })
        .collect()
}
pub fn rotation_for_server(
    upload_url: &str,
    hits: &[Hit],
    player: PlayerKey,
    selection: Selection,
    first_tick: i64,
) -> Option<Vec<RotationHit>> {
    upload_url
        .to_ascii_lowercase()
        .contains("enragedon")
        .then(|| rotation(hits, player, selection, first_tick, |_| None))
}
fn quote(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}
pub fn csv(summary: &Summary) -> String {
    let mut output="Player,Server,PlayerId,Class,Damage,DPS,CritRate,Healing,Mana,DamageTaken,Deaths,DeathTicks,AggroTicks\r\n".to_owned();
    for player in &summary.players {
        output.push_str(&format!(
            "{},{},{},{},{},{:.3},{:.0},{},{},{},{},{},{}\r\n",
            quote(&player.name),
            player.key.server,
            player.key.player,
            player.class,
            player.damage.amount,
            player.damage.per_second(summary.interval()),
            player.damage.source_crit_rate(),
            player.healing.amount,
            player.mana.amount,
            player.damage_received.amount,
            player.deaths,
            player.death_ticks,
            player.aggro_ticks
        ));
    }
    output
}
