//! `picture <folder> <window>[:<scene>]... [--scale 1.5] [--icons <folder>]`
//! Draws TCC's windows into PNG files, e.g. `picture target/pictures Boss:dragons Chat0:whispers`.
fn main() {
    let mut arguments = std::env::args().skip(1);
    let folder = std::path::PathBuf::from(arguments.next().expect("a folder for the pictures"));
    std::fs::create_dir_all(&folder).unwrap();
    let (mut wanted, mut scale) = (vec![], None);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--scale" => scale = arguments.next().and_then(|v| v.parse().ok()),
            "--icons" => toolbox_tcc_gui::assets::set_icon_folder(arguments.next().map(Into::into)),
            window => {
                let (name, scene) = window.split_once(':').unwrap_or((window, "default"));
                wanted.push((toolbox_tcc_gui::windows::by_name(name).unwrap_or_else(|| panic!("no window {name}")), scene.to_owned()));
            }
        }
    }
    toolbox_tcc_gui::picture::take(folder, wanted, scale);
}
