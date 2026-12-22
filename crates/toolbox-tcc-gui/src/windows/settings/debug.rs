//! "Debug": the window that shows how much memory and processor time the app uses.
use super::common::*;
use gpui::prelude::*;
use toolbox_tcc::{Tcc, WindowId};
use Common::*;

pub fn page(t: &Tcc, _: &Scrolling) -> Page {
    let rows = [Visible, ShowAlways, AutoDim, ClickThrough, MaxOpacity, DimOpacity];
    Page { left: rows![group("Performance monitor widget settings", rows.map(|row| window_row(t, WindowId::PerfMonitor, row).into_any_element()))], right: vec![] }
}
