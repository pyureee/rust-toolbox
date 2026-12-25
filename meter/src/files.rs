//! Native JSON/7z and XLSX reports. No subprocesses or HTTP requests.
use crate::{combat::DamageKind, document::Fight, presentation, settings::Settings};
use anyhow::{Context, Result};
use rust_xlsxwriter::{Chart, ChartType, Format, Image, Workbook};
use std::{
    io::Cursor,
    path::{Path, PathBuf},
};
pub fn export_path(
    fight: &Fight,
    settings: &Settings,
    user: &str,
    extension: &str,
    now: chrono::DateTime<chrono::Local>,
) -> PathBuf {
    let clean = |text: &str| text.replace(':', "-");
    let filename = settings
        .advanced
        .export_path_template
        .replace("{Area}", &clean(&fight.area))
        .replace("{Boss}", &clean(&fight.boss))
        .replace("{Date}", &now.format("%Y-%m-%d").to_string())
        .replace("{Time}", &now.format("%H-%M-%S").to_string())
        .replace("{User}", if user.is_empty() { "_____" } else { user });
    let root = if settings.advanced.export_directory.is_empty() {
        std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Documents/ShinraMeter")
    } else {
        PathBuf::from(&settings.advanced.export_directory)
    };
    root.join(format!("{filename}.{extension}"))
}
pub fn json7z(fight: &Fight, path: &Path) -> Result<()> {
    anyhow::ensure!(!path.exists(), "Report already exists");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    let mut writer = sevenz_rust::SevenZWriter::new(output)?;
    let mut entry = sevenz_rust::SevenZArchiveEntry::new();
    entry.name = format!(
        "{}.json",
        path.file_stem()
            .context("Missing report filename")?
            .to_string_lossy()
    );
    writer.push_archive_entry(
        entry,
        Some(Cursor::new(serde_json::to_vec_pretty(&fight.record)?)),
    )?;
    writer.finish()?;
    Ok(())
}
pub fn xlsx(fight: &Fight, path: &Path, resources: &Path) -> Result<()> {
    xlsx_with_options(fight, path, resources, 10)
}
pub fn xlsx_with_options(
    fight: &Fight,
    path: &Path,
    resources: &Path,
    cma_seconds: u32,
) -> Result<()> {
    anyhow::ensure!(!path.exists(), "Report already exists");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let cma = cma_seconds.max(1) as usize;
    let cma_label = format!("{cma}s CMA DPS");
    let mut book = Workbook::new();
    let header = Format::new()
        .set_bold()
        .set_font_name("Arial")
        .set_font_size(12)
        .set_font_color(0xEF5350);
    let normal = Format::new().set_font_name("Arial").set_font_size(12);
    {
        let details = book.add_worksheet();
        details.set_name("Details")?;
        details.write_string(0, 0, "Boss")?;
        details.write_string(0, 1, &fight.boss)?;
        details.write_string(1, 0, "Seconds")?;
        details.write_string(1, 1, "Seconds")?;
        let seconds = ((fight.end - fight.begin) / 10_000_000) as u32;
        for second in 0..=seconds {
            details.write_number(second + 2, 0, second)?;
            details.write_number(second + 2, 1, second)?;
        }
        for (index, player) in fight.summary.players.iter().enumerate() {
            let col = 10 + index as u16 * 7;
            details.write_string(0, col, &player.name)?;
            for (offset, label) in [
                "BuffNum",
                "Start",
                "Duration",
                "BuffName",
                "DPS",
                cma_label.as_str(),
                "Avg DPS",
            ]
            .iter()
            .enumerate()
            {
                details.write_string(1, col + offset as u16, *label)?;
            }
            let mut total = 0i128;
            let mut moving = std::collections::VecDeque::new();
            for second in 0..=seconds {
                let time = fight.begin + i64::from(second) * 10_000_000;
                let damage: i128 = fight
                    .hits
                    .iter()
                    .filter(|hit| {
                        hit.kind() == DamageKind::Damage
                            && hit.source_player() == Some(player.key)
                            && hit.time >= time
                            && hit.time <= time + 10_000_000
                    })
                    .map(|hit| i128::from(hit.amount))
                    .sum();
                total += damage;
                moving.push_back(damage);
                if moving.len() > cma {
                    moving.pop_front();
                }
                details.write_number(second + 2, col + 4, damage as f64 / 1000.)?;
                details.write_number(
                    second + 2,
                    col + 5,
                    moving.iter().sum::<i128>() as f64 / (cma as f64 * 1000.),
                )?;
                details.write_number(
                    second + 2,
                    col + 6,
                    total as f64 / 1000. / f64::from(second.max(1)),
                )?;
            }
        }
    }
    {
        let sheet = book.add_worksheet();
        sheet.set_name("Boss")?;
        sheet.set_default_row_height(30);
        sheet.set_column_width(0, 6)?;
        sheet.set_column_width(1, 30)?;
        sheet.merge_range(
            0,
            0,
            0,
            9,
            &format!(
                "{}: {} {}",
                fight.area,
                fight.boss,
                presentation::clock(fight.end - fight.begin)
            ),
            &header,
        )?;
        sheet.write_number(
            0,
            10,
            presentation::per_second(fight.summary.total_damage, fight.end - fight.begin) as f64,
        )?;
        for (col, label) in [
            "Ic",
            "Name",
            "Deaths",
            "Death time",
            "Damage %",
            "Crit %",
            "Crit damage %",
            "Heal crit %",
            "Hits taken",
            "Damage taken",
            "DPS",
            "Damage",
        ]
        .iter()
        .enumerate()
        {
            sheet.write_string_with_format(1, col as u16, *label, &header)?;
        }
        let mut row = 2u32;
        for (index, player) in fight
            .summary
            .players
            .iter()
            .filter(|player| player.damage.amount != 0)
            .enumerate()
        {
            sheet.write_number(row, 0, index as u32 + 1)?;
            sheet.write_string_with_format(row, 1, &player.name, &normal)?;
            let interval = fight.end - fight.begin;
            let values = [
                player.deaths as f64,
                player.death_ticks as f64 / 10_000_000.,
                player.damage.amount as f64 * 100. / fight.summary.total_damage.max(1) as f64,
                player.damage.source_crit_rate(),
                player.damage.source_crit_damage_rate(),
                player.healing.source_crit_rate(),
                player.damage_received.hits as f64,
                player.damage_received.amount as f64,
                presentation::per_second(player.damage.amount, interval) as f64,
                player.damage.amount as f64,
            ];
            for (col, value) in values.into_iter().enumerate() {
                sheet.write_number(row, col as u16 + 2, value)?;
            }
            row += 1;
        }
        if let Some(debuffs) = fight.base["debuffUptime"].as_array() {
            if !debuffs.is_empty() {
                row += 1;
                sheet.write_string_with_format(row, 0, "Id", &header)?;
                sheet.write_string_with_format(row, 1, "Debuff %", &header)?;
                row += 1;
                for entry in debuffs {
                    let id = entry["Key"].as_str().unwrap_or_default();
                    sheet.write_string(row, 0, id)?;
                    if let Some(pct) = entry["Value"]
                        .as_str()
                        .and_then(|text| text.trim_end_matches('%').parse::<f64>().ok())
                        .or_else(|| entry["Value"].as_f64())
                    {
                        sheet.write_number(row, 1, pct)?;
                    } else if let Some(text) = entry["Value"].as_str() {
                        sheet.write_string(row, 1, text)?;
                    }
                    row += 1;
                }
            }
        }
        let mut chart = Chart::new(ChartType::Line);
        let last = ((fight.end - fight.begin) / 10_000_000) as u32 + 2;
        for (index, player) in fight.summary.players.iter().enumerate() {
            chart
                .add_series()
                .set_name(&player.name)
                .set_categories(("Details", 2, 1, last, 1))
                .set_values((
                    "Details",
                    2,
                    16 + index as u16 * 7,
                    last,
                    16 + index as u16 * 7,
                ));
        }
        let chart_row = row.max(fight.summary.players.len() as u32 + 2) + 3;
        sheet.insert_chart(chart_row, 0, &chart)?;
    }
    for report in &fight.reports {
        let mut name = report
            .player
            .name
            .replace(['[', ']', ':', '*', '?', '/', '\\'], "_");
        name = name.chars().take(28).collect();
        if name == "Boss" || name == "Details" {
            name.push('_');
        }
        let sheet = book.add_worksheet();
        let mut unique = name.clone();
        let mut suffix = 1;
        while sheet.set_name(&unique).is_err() {
            unique = format!("{}_{suffix}", name.chars().take(25).collect::<String>());
            suffix += 1;
        }
        sheet.set_default_row_height(30);
        sheet.set_column_width(1, 32)?;
        sheet.write_string_with_format(0, 1, &report.player.name, &header)?;
        let headings = [
            "Ic",
            "Name",
            "Damage",
            "Damage %",
            "Crit %",
            "Max crit",
            "Avg crit",
            "Avg white",
            "Average",
            "Hits",
            "Crits",
            "HPM",
            "Min crit",
        ];
        for (col, label) in headings.iter().enumerate() {
            sheet.write_string_with_format(1, col as u16, *label, &header)?;
        }
        let mut row = 2;
        for group in report
            .groups
            .iter()
            .filter(|group| group.kind == DamageKind::Damage)
        {
            sheet.write_string(row, 1, &group.name)?;
            let stats = &group.stats;
            let hits = stats.hits.max(1);
            let critical = stats.critical_hits;
            let whites = hits - critical;
            let values = [
                stats.amount as f64,
                stats.amount as f64 * 100. / report.player.damage.amount.max(1) as f64,
                (critical * 100 / hits) as f64,
                stats.highest_critical as f64,
                if critical == 0 {
                    0.
                } else {
                    stats.critical_amount as f64 / critical as f64
                },
                if whites == 0 {
                    0.
                } else {
                    (stats.amount - stats.critical_amount) as f64 / whites as f64
                },
                stats.amount as f64 / hits as f64,
                hits as f64,
                critical as f64,
                if report.player.damage.interval() == 0 {
                    0.
                } else {
                    hits as f64 * 600_000_000. / report.player.damage.interval() as f64
                },
                stats.lowest_critical.unwrap_or(0) as f64,
            ];
            for (col, value) in values.into_iter().enumerate() {
                sheet.write_number(row, col as u16 + 2, value)?;
            }
            if let Some(icon) = group
                .variants
                .iter()
                .find(|variant| !variant.icon.is_empty())
            {
                let path = resources.join("icons").join(format!("{}.png", icon.icon));
                if path.exists() {
                    let image = Image::new(path)?.set_scale_width(0.4).set_scale_height(0.4);
                    sheet.insert_image(row, 0, &image)?;
                }
            }
            row += 1;
        }
        row += 2;
        for (col, label) in ["Buff", "Class", "Duration", "Interval", "Uptime"]
            .iter()
            .enumerate()
        {
            sheet.write_string_with_format(row, col as u16, *label, &header)?;
        }
        row += 1;
        for buff in &report.buffs {
            sheet.write_string(row, 0, &buff.name)?;
            sheet.write_string(row, 1, presentation::class_name(buff.caster_class))?;
            sheet.write_number(row, 2, buff.duration as f64 / 10_000_000.)?;
            sheet.write_number(row, 3, buff.interval as f64 / 10_000_000.)?;
            sheet.write_number(
                row,
                4,
                if buff.interval == 0 {
                    0.
                } else {
                    buff.duration as f64 * 100. / buff.interval as f64
                },
            )?;
            row += 1;
        }
        let counters: Vec<_> = report
            .groups
            .iter()
            .filter(|group| group.kind == DamageKind::Counter && group.stats.hits > 0)
            .collect();
        if !counters.is_empty() {
            row += 2;
            for (col, label) in ["Skill", "Casts"].iter().enumerate() {
                sheet.write_string_with_format(row, col as u16, *label, &header)?;
            }
            row += 1;
            for counter in counters {
                sheet.write_string(row, 0, &counter.name)?;
                sheet.write_number(row, 1, counter.stats.hits as f64)?;
                row += 1;
            }
        }
    }
    book.save(path)?;
    Ok(())
}
