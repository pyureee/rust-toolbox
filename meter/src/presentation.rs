//! Presentation contracts recovered from Asura's FormatHelpers and XAML.
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Metric {
    None,
    Damage,
    DamagePerc,
    Dps,
    CritRate,
    HealCritRate,
    DamageFromCrits,
    DamageTaken,
    DpsTaken,
    Deaths,
    Floortime,
    FloortimePerc,
    AggroPerc,
    EnrageCasts,
    Hps,
    EnduDebuffUptime,
    HealerUptimes,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub x: f64,
    pub y: f64,
    pub width: f32,
    pub remember_position: bool,
    pub main_opacity: f32,
    pub detail_opacity: f32,
    pub background: u32,
    pub border: u32,
    pub dps_color: u32,
    pub tank_color: u32,
    pub healer_color: u32,
    pub self_color: u32,
    pub hide_names: bool,
    pub hide_general: bool,
    pub show_graph: bool,
    pub show_adds: bool,
    pub dps_metrics: [Metric; 5],
    pub tank_metrics: [Metric; 5],
    pub healer_metrics: [Metric; 5],
}
impl Default for Appearance {
    fn default() -> Self {
        Self {
            x: 0.,
            y: 0.,
            width: 350.,
            remember_position: true,
            main_opacity: 0.5,
            detail_opacity: 0.9,
            background: 0xff000000,
            border: 0xff000000,
            dps_color: 0xffff4466,
            tank_color: 0xff44b2fc,
            healer_color: 0xff3be24b,
            self_color: 0xfff4a442,
            hide_names: false,
            hide_general: false,
            show_graph: false,
            show_adds: false,
            dps_metrics: [
                Metric::Dps,
                Metric::DamagePerc,
                Metric::CritRate,
                Metric::None,
                Metric::None,
            ],
            tank_metrics: [
                Metric::Dps,
                Metric::DamagePerc,
                Metric::AggroPerc,
                Metric::None,
                Metric::None,
            ],
            healer_metrics: [
                Metric::Dps,
                Metric::DamagePerc,
                Metric::EnduDebuffUptime,
                Metric::None,
                Metric::None,
            ],
        }
    }
}
impl Appearance {
    pub fn metrics(&self, class: u8) -> [Metric; 5] {
        if matches!(class, 2 | 11) {
            self.tank_metrics
        } else if matches!(class, 7 | 8) {
            self.healer_metrics
        } else {
            self.dps_metrics
        }
    }
    pub fn role_color(&self, class: u8, own: bool) -> u32 {
        if own {
            self.self_color
        } else if class == 0 {
            0xffc8c8c8
        } else if matches!(class, 2 | 11) {
            self.tank_color
        } else if matches!(class, 7 | 8) {
            self.healer_color
        } else {
            self.dps_color
        }
    }
}
fn round_even(n: i128, divisor: i128) -> i128 {
    let sign = if n < 0 { -1 } else { 1 };
    let n = n.abs();
    let q = n / divisor;
    let rem = n % divisor;
    let up = rem * 2 > divisor || (rem * 2 == divisor && q % 2 != 0);
    sign * (q + i128::from(up))
}
pub fn format_value(value: i128, korean: bool, thinspace: bool) -> String {
    let group = if korean { 4 } else { 3 };
    let threshold = if korean { 10000 } else { 1000 };
    let mut exponent = 0u32;
    let mut rounded = value;
    while rounded.abs() >= threshold {
        exponent += 1;
        rounded = round_even(value, 10_i128.pow(exponent));
    }
    let padded = if exponent % group == 0 {
        exponent
    } else {
        exponent + group - exponent % group
    };
    let digits = padded - exponent;
    let divisor = 10_i128.pow(digits);
    let sign = if rounded < 0 { "-" } else { "" };
    let rounded = rounded.abs();
    let mut number = if digits == 0 {
        format!("{sign}{rounded}")
    } else {
        format!(
            "{sign}{}.{:0width$}",
            rounded / divisor,
            rounded % divisor,
            width = digits as usize
        )
    };
    let unit = if korean {
        match padded {
            0 => String::new(),
            4 => "만".into(),
            8 => "억".into(),
            _ => format!("E{}{padded}", if thinspace { "\u{2009}" } else { "" }),
        }
    } else {
        match padded {
            0 => String::new(),
            3 => "k".into(),
            6 => "M".into(),
            9 => "B".into(),
            _ => format!("E{}{padded}", if thinspace { "\u{2009}" } else { "" }),
        }
    };
    if !unit.is_empty() {
        if thinspace {
            number.push('\u{2009}');
        }
        number.push_str(&unit);
    }
    number
}
pub fn per_second(amount: i128, interval: i64) -> i128 {
    if interval <= 0 {
        amount
    } else {
        amount * 10_000_000 / i128::from(interval)
    }
}
pub fn time_span(ticks: i64) -> String {
    let sign = if ticks < 0 { "-" } else { "" };
    let seconds = ticks.unsigned_abs() / 10_000_000;
    let days = seconds / 86400;
    let hours = (seconds / 3600) % 24;
    let minutes = (seconds / 60) % 60;
    let seconds = seconds % 60;
    let fraction = ticks.unsigned_abs() % 10_000_000;
    let fraction = if fraction == 0 {
        String::new()
    } else {
        format!(".{fraction:07}").trim_end_matches('0').to_owned()
    };
    if days > 0 {
        format!("{sign}{days}:{hours}:{minutes:02}:{seconds:02}{fraction}")
    } else if hours > 0 {
        format!("{sign}{hours}:{minutes:02}:{seconds:02}{fraction}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}
pub fn clock(ticks: i64) -> String {
    let seconds = ticks.unsigned_abs() / 10_000_000;
    format!("{:02}:{:02}", seconds / 60 % 60, seconds % 60)
}
pub fn class_name(class: u8) -> &'static str {
    match class {
        1 => "Warrior",
        2 => "Lancer",
        3 => "Slayer",
        4 => "Berserker",
        5 => "Sorcerer",
        6 => "Archer",
        7 => "Priest",
        8 => "Mystic",
        9 => "Reaper",
        10 => "Gunner",
        11 => "Brawler",
        12 => "Ninja",
        13 => "Valkyrie",
        _ => "Common",
    }
}

pub fn percent(numerator: i128, denominator: i128) -> String {
    let ratio = if denominator == 0 {
        numerator as f64
    } else {
        numerator as f64 * 100. / denominator as f64
    };
    format!("{:.0}%", ratio.round_ties_even())
}

/// Text and glyph selection from the actual Asura metric templates. Enum values
/// with no bound DataTemplate intentionally render empty, as in that build.
pub fn metric_text(
    metric: Metric,
    player: &crate::aggregate::PlayerSummary,
    summary: &crate::aggregate::Summary,
    korean: bool,
) -> String {
    match metric {
        Metric::Damage => format_value(player.damage.amount, korean, false),
        Metric::DamagePerc => {
            if summary.total_damage == 0 {
                "NaN%".into()
            } else {
                percent(player.damage.amount, summary.total_damage)
            }
        }
        Metric::Dps => format!(
            "{}/s",
            format_value(
                per_second(player.damage.amount, summary.interval()),
                korean,
                false
            )
        ),
        Metric::CritRate => format!("{:.0}%", player.damage.source_crit_rate().round_ties_even()),
        Metric::HealCritRate => format!(
            "{:.0}%",
            player.healing.source_crit_rate().round_ties_even()
        ),
        Metric::DamageFromCrits => format!(
            "{:.0}%",
            player.damage.source_crit_damage_rate().round_ties_even()
        ),
        Metric::Deaths => player.deaths.to_string(),
        Metric::Floortime => {
            let seconds = player.death_ticks.unsigned_abs() / 10_000_000;
            format!("{:02}:{:02}", seconds / 60 % 60, seconds % 60)
        }
        Metric::FloortimePerc => percent(player.death_ticks.into(), summary.interval().into()),
        Metric::AggroPerc => percent(player.aggro_ticks.into(), summary.interval().into()),
        Metric::EnduDebuffUptime => {
            if crate::aggregate::endurance_debuffs(player.class).is_empty() {
                String::new()
            } else if summary.interval() == 0 {
                percent(i128::from(player.endurance_ticks) * 100, 0)
            } else {
                percent(player.endurance_ticks.into(), summary.interval().into())
            }
        }
        _ => String::new(),
    }
}
pub fn metric_icon(metric: Metric) -> Option<&'static str> {
    match metric {
        Metric::Deaths | Metric::Floortime | Metric::FloortimePerc => Some("Svg.Death"),
        Metric::AggroPerc => Some("Svg.Aggro"),
        Metric::EnduDebuffUptime => Some("Svg.Shield"),
        _ => None,
    }
}
pub fn metric_color(metric: Metric) -> u32 {
    match metric {
        Metric::Damage | Metric::DamagePerc => 0xffaaaaaa,
        Metric::CritRate => 0xfff08080,
        Metric::HealCritRate => 0xff3cb371,
        Metric::DamageFromCrits => 0xffffa500,
        _ => 0xffffffff,
    }
}
