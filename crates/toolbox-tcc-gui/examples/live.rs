//! `live <folder> <x> <y> [icons]`: opens TCC's windows for real on the screen at that place and checks that they show up.
fn main() {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    let [folder, x, y, icons @ ..] = &arguments[..] else { panic!("live <folder> <x> <y> [icons]") };
    toolbox_tcc_gui::live::check(folder.into(), icons.first().map(Into::into), (x.parse().unwrap(), y.parse().unwrap()));
}
