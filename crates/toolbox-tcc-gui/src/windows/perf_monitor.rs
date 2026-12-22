//! The performance window (`PerfMonitorWindow`): processor time and memory of the app itself.
use crate::{frame::*, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use std::time::Instant;
use toolbox_tcc::{perf::{self, Memory}, Tcc, WindowId};
use windows_sys::Win32::{Foundation::FILETIME, System::{ProcessStatus::*, Threading::*}};

pub struct View { last: Option<(Instant, u64)> }
impl Widget for View {
    const TITLE: &'static str = "PerfMonitorWindow";
    const BUTTONS: Buttons = Buttons::NONE;
    fn new(_: WindowId, _: &mut Context<Frame<Self>>) -> Self { Self { last: None } }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, cx: &mut Context<Frame<Self>>) -> AnyElement {
        if !crate::hub::is_fixture(cx) { self.measure(t); }
        let (cpu, memory) = (format!("{:.2}", t.perf.cpu_percent), thousands(t.perf.memory_mb));
        let color = match t.perf.memory() { Memory::Fine => theme::WHITE, Memory::Warning => Color::rgb(0xFFFF00), Memory::Critical => Color::rgb(0xFFA500), Memory::Extreme => Color::rgb(0xFF0000) };
        let line = |name: &'static str, value: String, unit: &'static str, color: Color| div().flex().h(u(16.)).child(div().w(u(30.)).child(name))
            .child(div().flex().gap(u(3.)).whitespace_nowrap().child(div().text_color(color).when(t.perf.memory() == Memory::Extreme && name == "RAM", |s| s.font_weight(FontWeight::SEMIBOLD)).child(value)).child(unit));
        div().id("perf").flex().rounded(u(5.)).bg(theme::REVAMP_BACKGROUND.a(0.7)).opacity(0.95).text_size(u(12.)).line_height(u(16.)).text_color(theme::WHITE.a(0.33))
            .on_hover(|inside, _, cx| { let inside = *inside; crate::hub::with(cx, |t| perf::hover(t, inside)); })
            .child(div().m(u(5.)).col().justify_center().child(line("CPU", cpu, "%", theme::WHITE)).child(line("RAM", memory, "MB", color)))
            .when(t.perf.dump_button(), |s| s.child(div().id("dump").center().w(u(40.)).cursor_pointer().rounded(u(5.)).hover(|s| s.bg(theme::WHITE.a(0.1)))
                .text_size(u(10.)).line_height(u(13.)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(act(perf::dump)).child(div().w(u(40.)).text_center().child("Dump details"))))
            .into_any_element()
    }
    fn animating(&self, _: &Tcc) -> Option<u64> { Some(1000) }
    fn scene(t: &mut Tcc, name: &str) { perf::measured(t, 3.46, match name { "warning" => 612.4, "critical" => 1280., "extreme" => 3125., _ => 214.7 }); }
}
impl View {
    fn measure(&mut self, t: &mut Tcc) {
        if self.last.is_some_and(|(at, _)| at.elapsed().as_millis() < 950) { return; }
        let (now, used) = (Instant::now(), processor_time());
        if let Some((at, before)) = self.last {
            let share = used.saturating_sub(before) as f64 / 1e7 / at.elapsed().as_secs_f64().max(0.001);
            let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
            perf::measured(t, share / cores * 100., memory_in_use() as f64 / (1024. * 1024.));
        } else { perf::measured(t, 0., memory_in_use() as f64 / (1024. * 1024.)); }
        self.last = Some((now, used));
    }
}
/// `N0`: a whole number with commas.
fn thousands(value: f64) -> String {
    let digits = format!("{value:.0}");
    digits.char_indices().fold(String::new(), |mut text, (at, digit)| { if at > 0 && (digits.len() - at) % 3 == 0 { text.push(','); } text.push(digit); text })
}
/// Processor time this app used since it started, in units of 100 ns.
fn processor_time() -> u64 {
    let mut times = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
    let [created, exited, kernel, user] = &mut times;
    // SAFETY: the pseudo handle of the own process is always valid and the four places live until the call returns.
    let ok = unsafe { GetProcessTimes(GetCurrentProcess(), created, exited, kernel, user) };
    let ticks = |time: &FILETIME| (time.dwHighDateTime as u64) << 32 | time.dwLowDateTime as u64;
    if ok != 0 { ticks(&times[2]) + ticks(&times[3]) } else { 0 }
}
/// RAM only this app uses now, as the toolbox's own window and Task Manager show it. TCC counted all the memory it
/// had asked for, used or not.
fn memory_in_use() -> usize {
    // SAFETY: plain numbers, for which all zeros is a valid value.
    let mut counters: PROCESS_MEMORY_COUNTERS_EX2 = unsafe { std::mem::zeroed() };
    let mut read = |size: usize| {
        counters.cb = size as u32;
        // SAFETY: Windows writes at most `cb` bytes, which is never more than the structure has.
        unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut counters).cast(), counters.cb) != 0 }
    };
    // Older Windows only knows the shorter form, which starts with the same fields.
    if read(std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>()) { return counters.PrivateWorkingSetSize; }
    if read(std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>()) { counters.WorkingSetSize } else { 0 }
}
#[cfg(test)]
mod tests {
    use super::{memory_in_use, processor_time, thousands, Instant};
    #[test]
    fn numbers_come_from_windows() {
        assert!(memory_in_use() > 100_000);
        let before = processor_time();
        let mut x = 1u64;
        let start = Instant::now();
        // The clock moves in steps of about 16 ms, and only while this test has a processor to itself.
        while processor_time() <= before {
            assert!(start.elapsed().as_secs() < 20, "the processor time stands still");
            for _ in 0..100_000 { x = std::hint::black_box(x.wrapping_mul(31)); }
        }
        // Memory counts once it is used, not when it is asked for.
        const SIZE: usize = 256 << 20;
        let start = memory_in_use();
        let mut block = Vec::<u8>::with_capacity(SIZE);
        assert!(memory_in_use() < start + SIZE / 2);
        block.resize(SIZE, 1);
        assert!(memory_in_use() > start + SIZE / 2);
        std::hint::black_box(&block);
        assert_eq!([thousands(7.), thousands(999.6), thousands(1234567.)], ["7", "1,000", "1,234,567"]);
    }
}
