//! Lets a window take the size of what it shows (`SizeToContent`).
use gpui::*;
/// Lays its content out at its natural size and reports that size.
pub struct AutoSize { content: AnyElement, report: Option<Box<dyn FnOnce(Size<Pixels>, &mut Window, &mut App)>> }
pub fn auto_size(content: impl IntoElement, report: impl FnOnce(Size<Pixels>, &mut Window, &mut App) + 'static) -> AutoSize {
    AutoSize { content: content.into_any_element(), report: Some(Box::new(report)) }
}
impl IntoElement for AutoSize { type Element = Self; fn into_element(self) -> Self { self } }
impl Element for AutoSize {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size = size(relative(1.).into(), relative(1.).into());
        (window.request_layout(style, [], cx), ())
    }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        let natural = self.content.layout_as_root(size(AvailableSpace::MaxContent, AvailableSpace::MaxContent), window, cx);
        self.content.prepaint_at(bounds.origin, window, cx);
        if let Some(report) = self.report.take() { report(natural, window, cx); }
    }
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        self.content.paint(window, cx);
    }
}
