use super::{
    core::Task,
    runtime::{Context, Host, V},
};
use anyhow::{bail, Result};
use serde_json::json;
impl Context {
    pub fn shape(
        &mut self,
        host: &mut Host<'_>,
        instance: V,
        name: &str,
        args: Vec<V>,
    ) -> Result<()> {
        let delay_index = match name {
            "item" | "point" => 3,
            "marker" => 3,
            "vector" => 5,
            "circle" => 6,
            "semicircle" | "semi" => 7,
            _ => bail!("Unknown native guide shape {name}"),
        };
        let delay = args.get(delay_index).map_or(0., V::number);
        if delay.is_finite() && delay > 0. {
            self.schedule_task(host, delay as u64, Task::Shape(instance, name.into(), args))?;
        } else {
            self.shape_now(host, instance, name, args)?;
        }
        Ok(())
    }
    pub fn shape_now(
        &mut self,
        host: &mut Host<'_>,
        instance: V,
        name: &str,
        args: Vec<V>,
    ) -> Result<()> {
        let entity = self.own(&instance, "entity");
        let event = self.own(&instance, "event");
        let n = |i: usize| args.get(i).map_or(f64::NAN, V::number);
        let yes = |i: usize| args.get(i).is_some_and(V::truthy);
        let mut points: Vec<(f64, f64)> = vec![];
        let (item, kind, use_dest, offset_angle, offset_distance, duration, label, highlight) =
            match name {
                "item" | "point" => {
                    points.push((n(1).to_radians(), n(2)));
                    (
                        n(0),
                        if name == "item" { "item" } else { "collection" },
                        false,
                        0.,
                        0.,
                        n(4),
                        None,
                        None,
                    )
                }
                "marker" => {
                    points.push((n(1).to_radians(), n(2)));
                    (
                        1.,
                        "build_object",
                        yes(0),
                        0.,
                        0.,
                        n(4),
                        Some(args.get(6).cloned().unwrap_or_else(|| V::Undefined)),
                        Some(args.get(5).cloned().unwrap_or(V::Bool(false))),
                    )
                }
                "vector" => {
                    let mut radius = 50.;
                    while radius <= n(4).max(0.) {
                        self.step()?;
                        points.push((n(3).to_radians(), radius));
                        radius += 50.;
                    }
                    (n(0), "collection", false, n(1), n(2), n(6), None, None)
                }
                "circle" => {
                    let distance = n(5).max(0.);
                    let interval = n(4).max(0.);
                    let step = if interval == 0. {
                        (16. - distance / 100.).max(5.)
                    } else {
                        interval
                    };
                    let mut angle = -std::f64::consts::PI;
                    while angle <= std::f64::consts::PI {
                        self.step()?;
                        points.push((angle, distance));
                        angle += step.to_radians();
                    }
                    (n(1), "collection", yes(0), n(2), n(3), n(7), None, None)
                }
                "semicircle" | "semi" => {
                    let distance = n(6).max(0.);
                    let interval = n(5).max(0.);
                    let step = if interval == 0. {
                        (20. - distance / 100.).max(6.)
                    } else {
                        interval
                    }
                    .to_radians();
                    let ranges = if (n(0) <= 180. && n(1) <= 180.) || (n(0) > 180. && n(1) > 180.) {
                        vec![(n(0).to_radians(), n(1).to_radians())]
                    } else {
                        vec![
                            (n(0).to_radians(), std::f64::consts::PI),
                            (std::f64::consts::PI, n(1).to_radians()),
                        ]
                    };
                    for (start, end) in ranges {
                        let mut angle = start;
                        while angle <= end {
                            self.step()?;
                            points.push((angle, distance));
                            angle += step;
                        }
                    }
                    (n(2), "collection", false, n(3), n(4), n(8), None, None)
                }
                _ => bail!("Unknown native guide shape {name}"),
            };
        for (angle, distance) in points {
            let base = self.own(&entity, "loc");
            let dest = self.own(&entity, "dest");
            let anchor = if use_dest && !dest.undefined() {
                dest
            } else {
                base.clone()
            };
            if anchor.nullish() {
                continue;
            }
            let mut location = self.json(&anchor);
            let heading = self.own(&base, "w").number();
            let direction = heading - (360. - offset_angle).to_radians();
            location["w"] = json!(heading);
            location["x"] =
                json!(location["x"].as_f64().unwrap_or(0.) + direction.cos() * offset_distance);
            location["y"] =
                json!(location["y"].as_f64().unwrap_or(0.) + direction.sin() * offset_distance);
            let mut action = json!({"type":"spawn","id":item,"sub_type":kind,"offset":angle,"distance":distance,"angle":0,"sub_delay":duration});
            let tag = self.own(&event, "tag");
            if !tag.undefined() {
                action["tag"] = self.json(&tag);
            }
            if let Some(label) = &label {
                let label = if label.truthy() {
                    self.json(label)
                } else {
                    json!(["SAFE SPOT", "SAFE"])
                };
                action["ownerName"] = label[0].clone();
                action["message"] = label[1].clone();
            }
            let action_value = self.from_json(&action);
            let entity_value = self.from_json(&json!({"loc":location}));
            self.trigger_action(host, action_value, entity_value.clone(), V::Null)?;
            if let Some(highlight) = &highlight {
                if highlight.truthy() {
                    let color = highlight.string();
                    let id = match color.as_str() {
                        "purple" => 89141,
                        "red" => 102064,
                        _ => 110684,
                    };
                    action["id"] = json!(id);
                    action["sub_type"] = json!("item");
                    let action = self.from_json(&action);
                    self.trigger_action(host, action, entity_value, V::Null)?;
                }
            }
        }
        Ok(())
    }
}
