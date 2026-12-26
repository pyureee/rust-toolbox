use super::*;
use gpui::{
    canvas, fill, point, size, Bounds, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels,
};

const THUMB: f32 = 42.;

fn thumb_top(height: f32, offset: f32, max: f32) -> f32 {
    (height - THUMB).max(0.) * (-offset / max).clamp(0., 1.)
}

fn scroll_offset(height: f32, top: f32, max: f32) -> f32 {
    -max * (top / (height - THUMB).max(1.)).clamp(0., 1.)
}

impl SettingsWindow {
    fn move_thumb(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let Some(grab) = self.thumb_grab else { return };
        let bounds = self.scroll.bounds();
        let offset = scroll_offset(
            bounds.size.height.into(),
            (y - bounds.top() - grab).into(),
            self.scroll.max_offset().y.into(),
        );
        self.scroll.set_offset(point(px(0.), px(offset)));
        cx.notify();
    }

    pub(super) fn scrollable_macros(
        &self,
        list: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let scroll = self.scroll.clone();
        let colors = self.colors;
        let entity = cx.entity();
        let rail = div()
            .id("macro-scrollbar")
            .w(px(16.))
            .flex_shrink_0()
            .h_full()
            .cursor_pointer()
            .child(
                canvas(
                    move |bounds, _, cx| {
                        entity.update(cx, |view, _| {
                            view.scrollbar_bounds = bounds;
                        });
                    },
                    move |bounds, _, window, _| {
                        // Read after layout so wheel scrolling and class changes paint in the same frame.
                        let max = f32::from(scroll.max_offset().y);
                        let height = f32::from(bounds.size.height);
                        if max <= 0. || height <= THUMB {
                            return;
                        }
                        let y = thumb_top(height, scroll.offset().y.into(), max);
                        let x = bounds.center().x;
                        let track = Bounds::new(
                            point(x - px(1.), bounds.top()),
                            size(px(2.), bounds.size.height),
                        );
                        let thumb = Bounds::new(
                            point(x - px(4.), bounds.top() + px(y)),
                            size(px(8.), px(THUMB)),
                        );
                        if !colors.slate {
                            window
                                .paint_quad(fill(track, tint(colors.muted, 0x40)).corner_radii(px(1.)));
                        }
                        let ink = colors.pick(colors.accent, slate::off());
                        window.paint_quad(fill(thumb, rgb(ink)).corner_radii(px(4.)));
                    },
                )
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, event: &MouseDownEvent, _, cx| {
                    let bounds = view.scroll.bounds();
                    let max = f32::from(view.scroll.max_offset().y);
                    if max <= 0. || bounds.size.height <= px(THUMB) {
                        return;
                    }
                    let top = thumb_top(
                        bounds.size.height.into(),
                        view.scroll.offset().y.into(),
                        max,
                    );
                    let grab = event.position.y - bounds.top() - px(top);
                    view.thumb_grab = Some(if (px(0.)..=px(THUMB)).contains(&grab) {
                        grab
                    } else {
                        px(THUMB / 2.)
                    });
                    view.move_thumb(event.position.y, cx);
                    cx.stop_propagation();
                }),
            );
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .gap(px(colors.pick(4., 2.)))
            // In the launcher it stands in the space beside the page.
            .when(colors.slate, |d| d.mr(px(-18.)))
            .child(list)
            .child(rail)
            .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, cx| {
                if event.dragging() {
                    view.move_thumb(event.position.y, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, _, _, _| view.thumb_grab = None),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|view, _, _, _| view.thumb_grab = None),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_tracks_scroll_and_clamps_drag_to_both_ends() {
        for (position, offset) in [(0., 0.), (144., -600.), (288., -1200.)] {
            assert_eq!(thumb_top(330., offset, 1200.), position);
            assert_eq!(scroll_offset(330., position, 1200.), offset);
        }
        assert_eq!(scroll_offset(330., -25., 1200.), 0.);
        assert_eq!(scroll_offset(330., 400., 1200.), -1200.);
    }
}
