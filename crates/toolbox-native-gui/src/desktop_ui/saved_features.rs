pub(super) use toolbox_native::frontend::saved_features::{read, Flag, Flags};

pub(super) fn explanation(flag: &Flag, loaded: bool) -> &'static str {
    match flag {
        Flag::Unknown => "Cannot read the feature setting. Check the configuration before switching.",
        Flag::Off if loaded => "The module is loaded with its feature off. Switch on to enable both.",
        Flag::On if !loaded => "The module is disabled. Its saved preference takes effect when you switch it on.",
        _ => "This switch controls both the module and its feature. In-game requirements still apply.",
    }
}
