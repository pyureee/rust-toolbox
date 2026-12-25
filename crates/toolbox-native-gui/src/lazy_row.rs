//! Rows of a long list that are only built while they can be seen.
use gpui::{
    relative, size, AnyElement, App, AvailableSpace, Bounds, DispatchPhase, Element, ElementId,
    GlobalElementId, InspectorElementId, IntoElement, LayoutId, MouseDownEvent, Pixels,
    SharedString, Size, Style, Window,
};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

/// What one list remembers about its rows between frames.
#[derive(Default)]
struct Seen {
    /// The window size and scale the row sizes belong to.
    view: Option<(Size<Pixels>, f32, Pixels)>,
    sizes: HashMap<SharedString, Size<Pixels>>,
    /// Rows that stay in the window while scrolled away: the one with the keyboard
    /// focus, and the one pressed last.
    focused: Option<SharedString>,
    pressed: Option<SharedString>,
    #[cfg(all(test, feature = "ui-verify"))]
    built: usize,
}
#[derive(Clone, Default)]
pub struct Rows(Rc<RefCell<Seen>>);
impl Rows {
    /// `key` names everything that decides the height of the row. A row with a new key is
    /// laid out in full once, and one without a key always is. `build` must fill the width.
    pub fn row(
        &self,
        key: Option<SharedString>,
        build: impl FnOnce(&mut App) -> AnyElement + 'static,
    ) -> LazyRow {
        LazyRow { seen: self.0.clone(), key, build: Some(Box::new(build)) }
    }
    /// Releases cached row measurements while the launcher window is hidden to tray.
    pub fn clear(&self) {
        let mut seen = self.0.borrow_mut();
        seen.sizes.clear();
        seen.sizes.shrink_to_fit();
        seen.view = None;
    }
    /// How many rows were built since the last call.
    #[cfg(all(test, feature = "ui-verify"))]
    pub fn take_built(&self) -> usize {
        std::mem::take(&mut self.0.borrow_mut().built)
    }
    #[cfg(all(test, feature = "ui-verify"))]
    pub fn heights(&self) -> Vec<Pixels> {
        self.0.borrow().sizes.values().map(|size| size.height).collect()
    }
}

pub struct LazyRow {
    seen: Rc<RefCell<Seen>>,
    key: Option<SharedString>,
    build: Option<Box<dyn FnOnce(&mut App) -> AnyElement>>,
}
impl LazyRow {
    fn build(&mut self, cx: &mut App) -> AnyElement {
        #[cfg(all(test, feature = "ui-verify"))]
        {
            self.seen.borrow_mut().built += 1;
        }
        (self.build.take().expect("A row is built once"))(cx)
    }
}
impl IntoElement for LazyRow {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}
impl Element for LazyRow {
    /// The row, once it is built.
    type RequestLayoutState = Option<AnyElement>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Option<AnyElement>) {
        let known = {
            let mut seen = self.seen.borrow_mut();
            let view = Some((window.viewport_size(), window.scale_factor(), window.rem_size()));
            if seen.view != view || seen.sizes.len() > 2000 {
                seen.view = view;
                seen.sizes.clear();
            }
            // Screen readers get the whole list.
            let known = self.key.as_ref().filter(|_| !window.is_a11y_active());
            known.and_then(|key| seen.sizes.get(key).copied())
        };
        if let Some(known) = known {
            let mut style = Style { flex_shrink: 0., ..Default::default() };
            style.size.width = relative(1.).into();
            style.size.height = known.height.into();
            return (window.request_layout(style, None, cx), None);
        }
        let mut row = self.build(cx);
        (row.request_layout(window, cx), Some(row))
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        row: &mut Option<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = if let Some(row) = row {
            let focus = row.prepaint(window, cx);
            if let Some(key) = &self.key {
                self.seen.borrow_mut().sizes.insert(key.clone(), bounds.size);
            }
            focus
        } else {
            let mut fits;
            let kept = {
                let seen = self.seen.borrow();
                let known = self.key.as_ref().and_then(|key| seen.sizes.get(key));
                fits = known.is_some_and(|size| size.width == bounds.size.width);
                seen.focused == self.key || seen.pressed == self.key
            };
            let focus = if kept || window.content_mask().bounds.intersects(&bounds) {
                let mut built = self.build(cx);
                let space = size(AvailableSpace::Definite(bounds.size.width), AvailableSpace::MaxContent);
                let drawn = built.layout_as_root(space, window, cx);
                fits &= (drawn.height - bounds.size.height).abs() * window.scale_factor() < gpui::px(0.5);
                let focus = built.prepaint_at(bounds.origin, window, cx);
                *row = Some(built);
                focus
            } else {
                None
            };
            if !fits {
                // Cannot happen while the key says it all. Lay it out in full next time.
                if let Some(key) = &self.key {
                    self.seen.borrow_mut().sizes.remove(key);
                }
                window.request_animation_frame();
            }
            focus
        };
        let mut seen = self.seen.borrow_mut();
        if focus.is_some() {
            seen.focused = self.key.clone();
        } else if seen.focused == self.key {
            seen.focused = None;
        }
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        row: &mut Option<AnyElement>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(row) = row else { return };
        row.paint(window, cx);
        if let Some(key) = self.key.clone() {
            let seen = self.seen.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, _, _| {
                if phase == DispatchPhase::Capture && bounds.contains(&event.position) {
                    seen.borrow_mut().pressed = Some(key.clone());
                }
            });
        }
    }
}
