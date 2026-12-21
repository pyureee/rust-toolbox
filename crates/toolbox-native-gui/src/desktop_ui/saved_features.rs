pub(super) use toolbox_native::frontend::saved_features::{read, Flag, Flags};

pub(super) fn explanation(flag: &Flag, loaded: bool) -> Option<&'static str> {
    match flag {
        Flag::Unknown => Some("Cannot read the feature setting. Check the configuration before switching."),
        Flag::Off if loaded => Some("The module is loaded with its feature off. Switch on to enable both."),
        Flag::On if !loaded => Some("The module is disabled. Its saved preference takes effect when you switch it on."),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_redundant_note_when_module_and_feature_match() {
        assert_eq!(explanation(&Flag::On, true), None);
        assert_eq!(explanation(&Flag::Off, false), None);
        assert!(explanation(&Flag::Off, true).is_some());
        assert!(explanation(&Flag::On, false).is_some());
        assert!(explanation(&Flag::Unknown, true).is_some());
    }
}
