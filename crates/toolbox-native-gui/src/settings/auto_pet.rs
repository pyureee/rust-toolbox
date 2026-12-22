use super::*;

/// Names of the characters that already have a pet saved. Saved pets are kept
/// under "server_player" and characters under "player_server".
fn saved_for(data: &Value) -> Vec<&str> {
    let mut names: Vec<_> = data["servantsList"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, _)| {
            let (server, player) = key.split_once('_')?;
            data["characters"][format!("{player}_{server}")]["name"].as_str()
        })
        .collect();
    names.sort_unstable();
    names
}

/// The food the mod looks for in the bag.
fn foods(data: &Value) -> String {
    data["petFood"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|food| food["name"].as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

impl SettingsWindow {
    pub(super) fn pet_section(&self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let p = self.colors;
        let names = saved_for(&self.data);
        let note = |text: String| div().text_sm().text_color(rgb(p.muted)).child(text);
        let foods = foods(&self.data);
        vec![
            self.pot_card(!names.is_empty())
                .child(self.pot_text(
                    "Choose Your Pet",
                    "Summon your pet in game, then type \"pet save\" in the Toolbox chat channel. Do this once on each character.",
                ))
                .child(note(if names.is_empty() {
                    "No pet saved yet. Your pet won't be summoned or fed until you save one.".into()
                } else {
                    format!("Saved for: {}", names.join(", "))
                }))
                .into_any_element(),
            self.dial_card(
                &camera::PET_FEED,
                "Your saved pet is fed when its stamina is this low and you are out of combat.",
                cx,
            )
            .when(!foods.is_empty(), |card| {
                card.child(note(format!("Keep pet food in your bag: {foods}")))
            })
            .children(self.pot_note(camera::PET_FEED.key, cx))
            .into_any_element(),
            self.pot_card(false)
                .child(self.pot_text(
                    "Pet Skill",
                    "Use your pet's skill once in game. After that, it is used again for you whenever it is ready.",
                ))
                .into_any_element(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn saved_pets_are_shown_by_character_name() {
        let data = json!({
            "servantsList": {"2800_2":{"name":"@servant:1"}, "2800_1":{"name":"Cat"}, "2800_9":{"name":"Dog"}},
            "characters": {"1_2800":{"name":"Zed"}, "2_2800":{"name":"Ann"}, "3_2800":{"name":"NoPet"}},
            "petFood": [{"id":1,"name":"Puppy Figurine"},{"id":2,"name":"Piglet Figurine"}],
        });
        assert_eq!(saved_for(&data), ["Ann", "Zed"]);
        assert_eq!(foods(&data), "Puppy Figurine, Piglet Figurine");
        assert!(saved_for(&json!({})).is_empty());
        assert!(camera::dial("camera-control", "feedWhenBelow").is_none());
        let dial = camera::dial("auto-pet", "feedWhenBelow").unwrap();
        assert_eq!(dial.parse("75%"), Ok(json!(75)));
        assert!(dial.parse("100").is_err());
        assert!(dial.parse("0").is_err());
    }
}
