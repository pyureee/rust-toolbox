use crate::slate::{self, Kind};
use crate::text_field::{TextEvent, TextField};
use gpui::{
    div, prelude::*, px, rgb, uniform_list, AnyElement, Context, Div, Entity, FontWeight,
    ScrollStrategy, SharedString, UniformListScrollHandle, Window,
};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
};
use toolbox_native::{frontend::Controller, logger::View};
#[derive(Clone, Copy)]
enum Effect {
    None,
    Detail(u64),
    Presets,
    Logs,
    RefreshPresets,
    RefreshLogs,
    Clear,
}
#[derive(Clone)]
struct Node {
    path: String,
    label: String,
    text: String,
    depth: usize,
    branch: bool,
    open: bool,
}
pub struct Panel {
    controller: Arc<Mutex<Controller>>,
    sessions: Arc<[View]>,
    session: Option<u64>,
    selected: Option<u64>,
    detail: Option<Value>,
    detail_hex: std::cell::OnceCell<SharedString>,
    expanded: HashSet<String>,
    nodes: Vec<Node>,
    busy: bool,
    generation: u64,
    message: String,
    presets: Vec<String>,
    logs: Vec<String>,
    name: Entity<TextField>,
    hex: Entity<TextField>,
    hex_value: Value,
    show_hex: bool,
    show_definition: bool,
    compact: bool,
    auto_scroll: bool,
    scroll: UniformListScrollHandle,
    /// Shows samples for a picture, so the real sessions stay out.
    #[cfg(feature = "ui-verify")]
    sample: bool,
}
impl Panel {
    pub fn new(controller: Arc<Mutex<Controller>>, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| TextField::new("Preset or log name", cx));
        let hex = cx.new(|cx| TextField::new("Little-endian hex bytes", cx));
        cx.subscribe(&hex, |view, _, event, cx| {
            if let TextEvent::Changed(text) = event {
                view.hex_value = toolbox_native::logger::hex::read(text).value;
                cx.notify();
            }
        })
        .detach();
        Self {
            controller,
            sessions: Arc::default(),
            session: None,
            selected: None,
            detail: None,
            detail_hex: std::cell::OnceCell::new(),
            expanded: HashSet::from(["$".into()]),
            nodes: vec![],
            busy: false,
            generation: 0,
            message: "Select a connected Packet Logger session.".into(),
            presets: vec![],
            logs: vec![],
            name,
            hex,
            hex_value: Value::Null,
            show_hex: false,
            show_definition: false,
            compact: false,
            auto_scroll: true,
            scroll: UniformListScrollHandle::new(),
            #[cfg(feature = "ui-verify")]
            sample: false,
        }
    }
    fn switch(&mut self, id: u64) {
        if self.session == Some(id) {
            return;
        }
        self.session = Some(id);
        self.clear_detail();
        self.presets.clear();
        self.logs.clear();
        self.generation = self.generation.wrapping_add(1);
        self.busy = false;
    }
    pub fn update(&mut self, sessions: Arc<[View]>, cx: &mut Context<Self>) -> bool {
        #[cfg(feature = "ui-verify")]
        if self.sample {
            return false;
        }
        let open = sessions
            .iter()
            .find(|view| view.state.open_requested)
            .map(|view| view.id);
        let previous = self
            .sessions
            .iter()
            .find(|view| Some(view.id) == self.session)
            .and_then(|view| view.state.rows.last().map(|row| row.id));
        if let Some(id) = open {
            self.switch(id);
        }
        if self
            .session
            .is_none_or(|id| !sessions.iter().any(|view| view.id == id))
        {
            self.session = None;
            self.clear_detail();
            self.generation = self.generation.wrapping_add(1);
            self.busy = false;
            if let Some(view) = sessions.last() {
                self.switch(view.id);
            }
        }
        self.sessions = sessions;
        if self.auto_scroll {
            if let Some(state) = self.current() {
                if state.state.rows.last().map(|row| row.id) != previous
                    && !state.state.rows.is_empty()
                {
                    self.scroll
                        .scroll_to_item(state.state.rows.len() - 1, ScrollStrategy::Bottom);
                }
            }
        }
        if open.is_some() && !self.busy {
            self.request("acknowledgeOpen", Value::Null, Effect::None, cx);
        }
        cx.notify();
        open.is_some()
    }
    fn current(&self) -> Option<&View> {
        self.sessions
            .iter()
            .find(|view| Some(view.id) == self.session)
    }
    fn request(&mut self, action: &str, args: Value, effect: Effect, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(session) = self.session else {
            self.message = "Connect a client with Packet Logger enabled.".into();
            cx.notify();
            return;
        };
        let generation = self.generation;
        let controller = self.controller.clone();
        let action = action.to_owned();
        self.busy = true;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let (result, sessions) = cx
                .background_executor()
                .spawn(async move {
                    let controller = controller.lock().unwrap();
                    let result =
                        controller
                            .logger(session, &action, args)
                            .and_then(|value| match effect {
                                Effect::RefreshPresets => {
                                    controller.logger(session, "savedFilters", Value::Null)
                                }
                                Effect::RefreshLogs => {
                                    controller.logger(session, "savedLogs", Value::Null)
                                }
                                _ => Ok(value),
                            });
                    (result, controller.snapshot().loggers)
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                if view.generation != generation || view.session != Some(session) {
                    return;
                }
                view.busy = false;
                match result {
                    Ok(value) => {
                        view.message.clear();
                        match effect {
                            Effect::Detail(id) => {
                                view.selected = Some(id);
                                view.detail = Some(value);
                                view.detail_hex.take();
                                view.expanded = HashSet::from(["$".into()]);
                                view.rebuild();
                            }
                            Effect::Presets | Effect::RefreshPresets => {
                                view.presets = value
                                    .as_array()
                                    .map(|values| {
                                        values
                                            .iter()
                                            .filter_map(Value::as_str)
                                            .map(str::to_owned)
                                            .collect()
                                    })
                                    .unwrap_or_default()
                            }
                            Effect::Logs | Effect::RefreshLogs => {
                                view.logs = value
                                    .as_array()
                                    .map(|values| {
                                        values
                                            .iter()
                                            .filter_map(Value::as_str)
                                            .map(str::to_owned)
                                            .collect()
                                    })
                                    .unwrap_or_default()
                            }
                            Effect::Clear => {
                                view.clear_detail();
                            }
                            Effect::None => {}
                        }
                    }
                    Err(error) => view.message = format!("{error:#}"),
                };
                view.update(sessions, cx);
            });
        })
        .detach();
    }
    fn clear_detail(&mut self) {
        self.selected = None;
        self.detail = None;
        self.detail_hex.take();
        self.nodes = Vec::new();
        self.expanded = HashSet::new();
    }
    fn rebuild(&mut self) {
        fn flatten(
            value: &Value,
            path: String,
            label: String,
            depth: usize,
            expanded: &HashSet<String>,
            nodes: &mut Vec<Node>,
        ) {
            let branch = value.is_array() || value.is_object();
            let open = expanded.contains(&path);
            let text = match value {
                Value::Object(values) => format!("{{ {} fields }}", values.len()),
                Value::Array(values) => format!("[ {} items ]", values.len()),
                value => value.to_string(),
            };
            nodes.push(Node {
                path: path.clone(),
                label,
                text,
                depth,
                branch,
                open,
            });
            if branch && open {
                match value {
                    Value::Object(values) => {
                        for (key, value) in values {
                            let child =
                                format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"));
                            flatten(value, child, key.clone(), depth + 1, expanded, nodes);
                        }
                    }
                    Value::Array(values) => {
                        for (index, value) in values.iter().enumerate() {
                            flatten(
                                value,
                                format!("{path}/{index}"),
                                index.to_string(),
                                depth + 1,
                                expanded,
                                nodes,
                            );
                        }
                    }
                    _ => {}
                }
            }
        }
        self.nodes.clear();
        if let Some(detail) = &self.detail {
            flatten(
                &detail["data"],
                "$".into(),
                "Data".into(),
                0,
                &self.expanded,
                &mut self.nodes,
            );
            if self.nodes.capacity() > self.nodes.len().saturating_mul(4).max(1024) {
                self.nodes.shrink_to(128);
            }
        }
    }
    fn button(
        cx: &mut Context<Self>,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        enabled: bool,
        callback: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        Self::pick(cx, id, label, enabled, false, callback)
    }
    /// A button that is dark while what it stands for is picked or open.
    fn pick(
        cx: &mut Context<Self>,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        enabled: bool,
        picked: bool,
        callback: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let kind = if picked { Kind::Primary } else { Kind::Outline };
        slate::button(id.into(), kind, enabled)
            .h(px(30.))
            .px(px(12.))
            .text_size(px(13.))
            .child(label.into())
            .on_click(cx.listener(move |view, _, window, cx| {
                if enabled {
                    callback(view, window, cx);
                }
            }))
            .into_any_element()
    }
    /// The small cross that takes away what it stands beside.
    fn cross(
        cx: &mut Context<Self>,
        id: String,
        tip: &'static str,
        enabled: bool,
        callback: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        slate::icon_button(SharedString::from(id), "close", 14., slate::wash())
            .size(px(28.))
            .when(!enabled, |b| b.opacity(0.4).cursor_default())
            .tooltip(crate::meter_tooltip::text(tip))
            .on_click(cx.listener(move |view, _, window, cx| {
                if enabled {
                    callback(view, window, cx);
                }
            }))
            .into_any_element()
    }
    fn switch_row(
        cx: &mut Context<Self>,
        id: impl Into<SharedString>,
        label: &'static str,
        on: bool,
        enabled: bool,
        callback: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Div {
        div().h(px(30.)).pr(px(6.)).flex().flex_shrink_0().items_center().justify_between().child(label).child(
            slate::switch_button(id, on, !enabled).h(px(30.)).on_click(cx.listener(move |view, _, window, cx| {
                if enabled {
                    callback(view, window, cx);
                }
            })),
        )
    }
    fn title(text: impl Into<SharedString>) -> Div {
        div().flex_shrink_0().font_weight(FontWeight::SEMIBOLD).child(text.into())
    }
    /// The box around a list or a long text.
    fn well() -> Div {
        div()
            .p(px(6.))
            .rounded(px(11.))
            .border_1()
            .border_color(rgb(slate::input_edge()))
            .bg(rgb(slate::input_bg()))
            .text_size(px(13.))
            .line_height(px(19.))
    }
    fn filter_list(
        &self,
        kind: &'static str,
        values: Vec<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = !self.busy && self.session.is_some();
        let mut list = div().flex().flex_col().gap_1().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(if kind == "allowlist" {
                    "Allow only"
                } else {
                    "Blocklist"
                })
                .child(Self::button(
                    cx,
                    format!("clear-{kind}"),
                    "Clear",
                    active,
                    move |view, _, cx| {
                        view.request("clearFilters", json!({"type":kind}), Effect::None, cx)
                    },
                )),
        );
        for (index, name) in values.into_iter().enumerate() {
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .child(SharedString::from(name)),
                    )
                    .child(Self::cross(
                        cx,
                        format!("remove-{kind}-{index}"),
                        "Remove from the list",
                        active,
                        move |view, _, cx| {
                            view.request(
                                "changeFilters",
                                json!({"type":kind,"index":index}),
                                Effect::None,
                                cx,
                            )
                        },
                    )),
            );
        }
        div()
            .id(SharedString::from(format!("{kind}-scroll")))
            .flex_shrink_0()
            .max_h(px(130.))
            .overflow_y_scroll()
            .child(list)
            .into_any_element()
    }
}
impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Without room for three columns the filters go below the packet.
        let narrow = window.viewport_size().width < px(1100.);
        let active = !self.busy && self.session.is_some();
        let state = self.current().map(|view| &view.state);
        let mut sessions = div().flex().flex_wrap().gap_2();
        for view in self.sessions.iter() {
            let id = view.id;
            let label = format!(
                "{} · client {}",
                if view.label.is_empty() {
                    "Session"
                } else {
                    &view.label
                },
                view.client
            );
            sessions = sessions.child(Self::pick(
                cx,
                format!("session-{id}"),
                label,
                !self.busy,
                self.session == Some(id),
                move |view, _, cx| {
                    view.switch(id);
                    cx.notify();
                },
            ));
        }
        // Capture the same immutable session list for layout and paint. Scrolling
        // should never copy the whole packet history or bind to another session.
        let snapshot = self.sessions.clone();
        let session = self.session;
        let selected = self.selected;
        let row_count = state.map_or(0, |state| state.rows.len());
        let packets = uniform_list(
            "logger-packets",
            row_count,
            cx.processor(move |_view, range: std::ops::Range<usize>, _, cx| {
                let rows = snapshot.iter()
                    .find(|view| Some(view.id) == session)
                    .map_or(&[][..], |view| view.state.rows.as_slice());
                range
                    .filter_map(|index| rows.get(index))
                    .map(|row| {
                        let id = row.id;
                        let label = if row.fake {
                            format!("{} *", row.name)
                        } else {
                            row.name.clone()
                        };
                        div()
                            .id(SharedString::from(format!("packet-{id}")))
                            .h(px(27.))
                            .w_full()
                            .px_2()
                            .flex()
                            .items_center()
                            .rounded(px(7.))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .map(|d| if selected == Some(id) {
                                d.bg(rgb(slate::peach())).text_color(rgb(slate::peach_ink()))
                            } else {
                                d.hover(|s| s.bg(slate::wash()))
                            })
                            .child(SharedString::from(label))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.request(
                                    "getPacketById",
                                    json!({"id":id}),
                                    Effect::Detail(id),
                                    cx,
                                )
                            }))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .with_horizontal_sizing_behavior(gpui::ListHorizontalSizingBehavior::Unconstrained)
        .track_scroll(&self.scroll)
        .size_full();
        let list = div()
            .w(px(match (self.compact, narrow) {
                (true, _) => 320.,
                (_, true) => 190.,
                _ => 220.,
            }))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(Self::title(format!(
                "Packets ({row_count}){}",
                if self.busy { " · working" } else { "" }
            )))
            .child(Self::well().flex_1().min_h_0().child(packets))
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(Self::button(
                        cx,
                        "logger-pause",
                        if state.as_ref().is_some_and(|s| s.paused) {
                            "Resume"
                        } else {
                            "Pause"
                        },
                        active,
                        |view, _, cx| view.request("pause", Value::Null, Effect::None, cx),
                    ))
                    .child(Self::button(
                        cx,
                        "logger-clear",
                        "Clear",
                        active,
                        |view, _, cx| view.request("clearLog", Value::Null, Effect::Clear, cx),
                    )),
            )
            .child(Self::switch_row(
                cx,
                "logger-autoscroll",
                "Autoscroll",
                self.auto_scroll,
                true,
                |view, _, cx| {
                    view.auto_scroll = !view.auto_scroll;
                    cx.notify();
                },
            ));
        let mut body = div().flex().gap_3().flex_1().min_h_0().child(list);
        if !self.compact {
            let mut inspector = div()
                .id("logger-inspector")
                .min_w_0()
                .flex()
                .flex_col()
                .gap_2()
                .map(|d| if narrow { d.h(px(440.)).flex_shrink_0() } else { d.flex_1().h_full().overflow_y_scroll() });
            let title = self
                .detail
                .as_ref()
                .map(|data| {
                    format!(
                        "[{}] {} · v{}{}{}",
                        toolbox_native::logger::local_time(data["timestamp"].as_u64().unwrap_or(0)),
                        data["name"].as_str().unwrap_or(""),
                        data["version"],
                        if data["fake"] == true {
                            " · modified / synthetic"
                        } else {
                            ""
                        },
                        if data["badDef"] == true {
                            " · bad definition"
                        } else {
                            ""
                        }
                    )
                })
                .unwrap_or_else(|| "Select a packet".into());
            inspector = inspector.child(Self::title(title));
            inspector = inspector.child(Self::well().flex_1().min_h(px(110.)).child(
                uniform_list(
                    "logger-defined-tree",
                    self.nodes.len(),
                    cx.processor(move |view, range: std::ops::Range<usize>, _, cx| {
                        let nodes = &view.nodes;
                        range
                            .filter_map(|index| nodes.get(index))
                            .map(|node| {
                                let path = node.path.clone();
                                let branch = node.branch;
                                div()
                                    .id(SharedString::from(path.clone()))
                                    .h(px(24.))
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .rounded(px(7.))
                                    .whitespace_nowrap()
                                    .pl(px((node.depth * 14) as f32))
                                    .when(branch, |d| d.cursor_pointer().hover(|s| s.bg(slate::wash())))
                                    .child(SharedString::from(format!(
                                        "{}{}: {}",
                                        if branch {
                                            if node.open {
                                                "▾ "
                                            } else {
                                                "▸ "
                                            }
                                        } else {
                                            "  "
                                        },
                                        node.label,
                                        node.text
                                    )))
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        if branch {
                                            if !view.expanded.remove(&path) {
                                                view.expanded.insert(path.clone());
                                            }
                                            view.rebuild();
                                            cx.notify();
                                        }
                                    }))
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .with_horizontal_sizing_behavior(gpui::ListHorizontalSizingBehavior::Unconstrained)
                .font_family(slate::MONO)
                .size_full(),
            ));
            let selected_name = self
                .detail
                .as_ref()
                .and_then(|data| data["name"].as_str())
                .map(str::to_owned);
            let filtered = selected_name.as_ref().is_some_and(|name| {
                state.as_ref().is_some_and(|state| {
                    state.filters.allowlist.contains(name) || state.filters.blocklist.contains(name)
                })
            });
            let allow = selected_name.clone();
            let block = selected_name;
            inspector = inspector.child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .flex_wrap()
                    .gap(px(6.))
                    .child(Self::button(
                        cx,
                        "logger-allow",
                        "Allow only",
                        active && !filtered && allow.is_some(),
                        move |view, _, cx| {
                            view.request(
                                "changeFilters",
                                json!({"type":"allowlist","entry":allow}),
                                Effect::None,
                                cx,
                            )
                        },
                    ))
                    .child(Self::button(
                        cx,
                        "logger-block",
                        "Block",
                        active && !filtered && block.is_some(),
                        move |view, _, cx| {
                            view.request(
                                "changeFilters",
                                json!({"type":"blocklist","entry":block}),
                                Effect::None,
                                cx,
                            )
                        },
                    ))
                    .child(Self::pick(
                        cx,
                        "logger-def",
                        "Definition",
                        self.detail.is_some(),
                        self.show_definition,
                        |view, _, cx| {
                            view.show_definition = !view.show_definition;
                            cx.notify();
                        },
                    ))
                    .child(Self::pick(
                        cx,
                        "logger-hex-tool",
                        "Hex tool",
                        true,
                        self.show_hex,
                        |view, _, cx| {
                            view.show_hex = !view.show_hex;
                            cx.notify();
                        },
                    ))
                    .child(Self::button(
                        cx,
                        "logger-copy-hex",
                        "Copy hex",
                        self.detail.is_some(),
                        |view, _, cx| {
                            if let Some(text) =
                                view.detail.as_ref().and_then(|data| data["hex"].as_str())
                            {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    text.to_owned(),
                                ));
                            }
                        },
                    ))
                    .child(Self::button(
                        cx,
                        "logger-copy-data",
                        "Copy data",
                        self.detail.is_some(),
                        |view, _, cx| {
                            if let Some(data) = &view.detail {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    serde_json::to_string_pretty(&data["data"]).unwrap(),
                                ));
                            }
                        },
                    ))
                    .child(Self::button(
                        cx,
                        "logger-copy-definition",
                        "Copy def",
                        self.detail.is_some(),
                        |view, _, cx| {
                            if let Some(text) =
                                view.detail.as_ref().and_then(|data| data["def"].as_str())
                            {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    text.to_owned(),
                                ));
                            }
                        },
                    )),
            );
            let text = if self.show_definition {
                SharedString::from(self.detail.as_ref()
                    .and_then(|data| data["def"].as_str())
                    .unwrap_or("")
                    .to_owned())
            } else {
                self.detail_hex.get_or_init(|| {
                    let raw = self.detail.as_ref()
                        .and_then(|data| data["hex"].as_str())
                        .unwrap_or("");
                    let bytes: Vec<_> = (0..raw.len())
                        .step_by(2)
                        .filter_map(|at| u8::from_str_radix(&raw[at..(at + 2).min(raw.len())], 16).ok())
                        .collect();
                    let (hex, ascii) = toolbox_native::logger::hex::view(&bytes);
                    SharedString::from(format!("{hex}\n\n{ascii}"))
                }).clone()
            };
            inspector = inspector.child(
                Self::well()
                    .id("logger-hex-definition")
                    .h(px(130.))
                    .flex_shrink_0()
                    .overflow_scroll()
                    .font_family(slate::MONO)
                    .child(text),
            );
            if self.show_hex {
                let converted = match &self.hex_value {
                    Value::Object(values) => values
                        .iter()
                        .map(|(name, value)| format!("{name}: {}", value.as_str().unwrap_or("")))
                        .collect::<Vec<_>>()
                        .join("\n"),
                    value => value.as_str().unwrap_or("").to_owned(),
                };
                inspector = inspector.child(slate::input().flex_shrink_0().child(self.hex.clone())).child(
                    Self::well()
                        .id("logger-hex-output")
                        .max_h(px(130.))
                        .flex_shrink_0()
                        .overflow_scroll()
                        .font_family(slate::MONO)
                        .child(SharedString::from(converted)),
                );
            }
            let mut filters = div()
                .id("logger-saved-scroll")
                .flex()
                .flex_col()
                .flex_shrink_0()
                .gap_2()
                .when(!narrow, |d| d.w(px(236.)).h_full().overflow_y_scroll())
                .child(Self::title("Filters and saved logs"));
            if let Some(state) = &state {
                filters = filters
                    .child(self.filter_list("allowlist", state.filters.allowlist.clone(), cx))
                    .child(self.filter_list("blocklist", state.filters.blocklist.clone(), cx));
                for (key, label, current) in [
                    ("logServer", "Server packets", state.log_server),
                    ("logClient", "Client packets", state.log_client),
                ] {
                    filters = filters.child(Self::switch_row(
                        cx,
                        format!("logger-{key}"),
                        label,
                        current,
                        active,
                        move |view, _, cx| {
                            let mut args = json!({});
                            args[key] = json!(!current);
                            view.request("filterGroup", args, Effect::None, cx);
                        },
                    ));
                }
            }
            let mut sizes = slate::segments().when(!active, |d| d.opacity(0.4));
            for (size, label) in [(200, "200"), (500, "500"), (1000, "1000"), (0, "None")] {
                let picked = state.is_some_and(|state| state.max_log_size == size);
                sizes = sizes.child(
                    slate::segment(SharedString::from(format!("logger-size-{size}")), picked)
                        .h(px(28.))
                        .px(px(11.))
                        .text_size(px(13.))
                        .child(label)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if active {
                                view.request("setMaxLogSize", json!({"size":size}), Effect::None, cx);
                            }
                        })),
                );
            }
            filters = filters
                .child(format!(
                    "Max log size: {}",
                    state
                        .as_ref()
                        .map(|s| if s.max_log_size == 0 {
                            "None".into()
                        } else {
                            s.max_log_size.to_string()
                        })
                        .unwrap_or_else(|| "—".into())
                ))
                .child(div().flex().flex_shrink_0().child(sizes))
                .child(slate::input().flex_shrink_0().child(self.name.clone()))
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(Self::button(
                            cx,
                            "logger-save-preset",
                            "Save preset",
                            active,
                            |view, _, cx| {
                                let name = view.name.read(cx).text.clone();
                                if !name.trim().is_empty() {
                                    view.request(
                                        "saveFilters",
                                        json!({"name":name}),
                                        Effect::RefreshPresets,
                                        cx,
                                    );
                                }
                            },
                        ))
                        .child(Self::button(
                            cx,
                            "logger-save-log",
                            "Save log",
                            active,
                            |view, _, cx| {
                                let name = view.name.read(cx).text.clone();
                                if !name.trim().is_empty() {
                                    view.request(
                                        "saveLogs",
                                        json!({"name":name}),
                                        Effect::RefreshLogs,
                                        cx,
                                    );
                                }
                            },
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(Self::button(
                            cx,
                            "logger-list-presets",
                            "List presets",
                            active,
                            |view, _, cx| {
                                view.request("savedFilters", Value::Null, Effect::Presets, cx)
                            },
                        ))
                        .child(Self::button(
                            cx,
                            "logger-list-logs",
                            "List logs",
                            active,
                            |view, _, cx| view.request("savedLogs", Value::Null, Effect::Logs, cx),
                        )),
                );
            let mut saved = div().flex().flex_col().gap_1();
            for name in self.presets.iter().cloned() {
                let load = name.clone();
                let delete = name.clone();
                saved = saved.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(Self::button(
                            cx,
                            format!("load-preset-{name}"),
                            format!("Preset: {name}"),
                            active,
                            move |view, _, cx| {
                                view.request(
                                    "loadFilters",
                                    json!({"selectedTemplate":load}),
                                    Effect::None,
                                    cx,
                                )
                            },
                        ))
                        .child(Self::cross(
                            cx,
                            format!("delete-preset-{name}"),
                            "Delete this preset",
                            active,
                            move |view, _, cx| {
                                view.request(
                                    "deleteFromSaved",
                                    json!({"type":"savedFilters","name":delete}),
                                    Effect::Presets,
                                    cx,
                                )
                            },
                        )),
                );
            }
            for name in self.logs.iter().cloned() {
                let load = name.clone();
                let delete = name.clone();
                saved = saved.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(Self::button(
                            cx,
                            format!("load-log-{name}"),
                            format!("Log: {name}"),
                            active,
                            move |view, _, cx| {
                                view.request("loadLogs", json!({"logname":load}), Effect::Clear, cx)
                            },
                        ))
                        .child(Self::cross(
                            cx,
                            format!("delete-log-{name}"),
                            "Delete this log",
                            active,
                            move |view, _, cx| {
                                view.request(
                                    "deleteFromSaved",
                                    json!({"type":"savedLogs","name":delete}),
                                    Effect::Logs,
                                    cx,
                                )
                            },
                        )),
                );
            }
            filters = filters.child(saved);
            body = if narrow {
                let both = div().id("logger-packet-and-filters").flex_1().min_w_0().h_full().flex().flex_col();
                body.child(both.gap_4().overflow_y_scroll().child(inspector).child(filters))
            } else {
                body.child(inspector).child(filters)
            };
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .justify_between()
                    .gap_2()
                    .child(sessions)
                    .child(Self::button(
                        cx,
                        "logger-compact",
                        if self.compact { "Expand" } else { "Compact" },
                        true,
                        |view, _, cx| {
                            view.compact = !view.compact;
                            cx.notify();
                        },
                    )),
            )
            .child(body)
            .when(!self.message.is_empty(), |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(13.))
                        .text_color(rgb(slate::warn()))
                        .child(SharedString::from(self.message.clone())),
                )
            })
    }
}
#[cfg(feature = "ui-verify")]
impl Panel {
    /// Sample packets for a picture of this page. `:hex` opens the hex tool, `:compact`
    /// leaves only the list, `:empty` has no session.
    pub fn preview(&mut self, what: &str, cx: &mut Context<Self>) {
        use toolbox_plugin::inspector::{Filters, Row, Snapshot};
        self.sample = true;
        if what == ":empty" {
            return;
        }
        let names = ["S_ACTION_STAGE", "C_START_SKILL", "S_EACH_SKILL_RESULT", "S_PLAYER_STAT_UPDATE"];
        let rows = (0..40)
            .map(|id| Row { id, name: names[id as usize % 4].into(), fake: id % 7 == 3, timestamp: 1_700_000_000 + id })
            .collect();
        let state = Snapshot {
            packets: vec![],
            rows,
            filters: Filters {
                allowlist: vec!["S_ACTION_STAGE".into()],
                blocklist: vec!["C_PLAYER_LOCATION".into(), "S_SPAWN_PROJECTILE".into()],
            },
            paused: false,
            log_server: true,
            log_client: false,
            max_log_size: 500,
            revision: 1,
            active: true,
            open_requested: false,
        };
        let view = |id, label: &str| View { id, client: id, label: label.into(), state: state.clone() };
        self.sessions = [view(1, "Asura"), view(2, "")].into();
        self.session = Some(1);
        self.message = "The definition of this packet is newer than the client.".into();
        self.presets = vec!["Dungeon".into()];
        self.logs = vec!["Evening run".into()];
        self.selected = Some(3);
        self.detail = Some(json!({
            "name":"S_PLAYER_STAT_UPDATE","version":14,"timestamp":1_700_000_003_u64,"fake":true,"hex":"1c00a5f30100000048656c6c6f00000080ff",
            "def":"int64 gameId\nint32 hp","data":{"gameId":"81064793292668931","hp":120000,"stats":[1,2,3]}
        }));
        self.rebuild();
        self.show_hex = what == ":hex";
        self.compact = what == ":compact";
        if self.show_hex {
            self.hex.update(cx, |field, cx| field.set_text("0a000000".into(), cx));
        }
        cx.notify();
    }
}
