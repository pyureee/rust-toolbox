//! TCC's questions and messages (`TccMessageBox`), one after the other.
use crate::{dialog::*, draw, hub, theme::{self, Color}, ui::*};
use gpui::{prelude::*, *};
use toolbox_tcc::{Answer, MessageBoxType, Question, Tcc, WindowId};

pub struct View {
    focus: FocusHandle,
    /// The question on screen, kept while the window fades out after its answer.
    question: Option<Question>,
    /// The button that Enter presses. As in TCC the careful answer comes first.
    chosen: usize,
}
fn answers(kind: MessageBoxType) -> &'static [(Answer, &'static str)] {
    match kind {
        MessageBoxType::ConfirmationWithYesNo => &[(Answer::Yes, "Yes"), (Answer::No, "No")],
        MessageBoxType::ConfirmationWithYesNoCancel => &[(Answer::Yes, "Yes"), (Answer::No, "No"), (Answer::Cancel, "Cancel")],
        MessageBoxType::Information | MessageBoxType::Error | MessageBoxType::Warning => &[(Answer::Ok, "Ok")],
    }
}
impl View {
    fn key(&mut self, event: &KeyDownEvent, cx: &mut Context<Sheet<Self>>) {
        let Some(choices) = self.question.as_ref().map(|q| answers(q.kind)) else { return };
        match event.keystroke.key.as_str() {
            "enter" | "space" => if let Some((answer, _)) = choices.get(self.chosen) { let answer = *answer; hub::with(cx, |t| t.answer(answer)); },
            "left" => self.chosen = self.chosen.checked_sub(1).unwrap_or(choices.len() - 1),
            "right" | "tab" => self.chosen = (self.chosen + 1) % choices.len(),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}
impl Dialog for View {
    const TITLE: &'static str = "TCC";
    fn new(_: WindowId, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> Self { Self { focus: cx.focus_handle(), question: None, chosen: 0 } }
    fn shown(&mut self, window: &mut Window, cx: &mut Context<Sheet<Self>>) { window.focus(&self.focus, cx); }
    /// Closed without a button, as with Alt+F4: whoever asked still gets the careful answer.
    fn closed(&mut self, cx: &mut Context<Sheet<Self>>) {
        self.question = None;
        hub::with(cx, |t| while let Some((answer, _)) = t.questions.front().and_then(|q| answers(q.kind).last()) { t.answer(*answer); });
    }
    fn render(&mut self, t: &mut Tcc, _: &mut Window, cx: &mut Context<Sheet<Self>>) -> AnyElement {
        if let Some(next) = t.questions.front().filter(|next| self.question.as_ref() != Some(*next)) {
            self.chosen = answers(next.kind).len() - 1;
            self.question = Some(next.clone());
        }
        let Some(question) = &self.question else { return div().size(px(1.)).into_any_element() };
        let (from, to) = match question.kind {
            MessageBoxType::Error => (theme::TCC_RED_GRADIENT0, theme::TCC_RED_GRADIENT1),
            MessageBoxType::Information => (theme::TCC_NORMAL_GRADIENT0, theme::TCC_NORMAL_GRADIENT1),
            _ => (theme::TCC_YELLOW_GRADIENT0, theme::TCC_YELLOW_GRADIENT1),
        };
        let buttons = answers(question.kind).iter().enumerate().map(|(index, (answer, text))| {
            let answer = *answer;
            div().id(*text).flex_1().center().m(u(10.)).px(u(10.)).py(u(5.)).rounded(u(5.)).border_1().cursor_pointer().text_size(u(14.)).text_color(theme::WHITE.a(0.8))
                .border_color(if index == self.chosen { theme::WHITE.a(0.4) } else { theme::REVAMP_BORDER }).bg(theme::REVAMP_DARKER_BACKGROUND.a(0.95))
                .hover(|s| s.bg(theme::REVAMP_DARKER_BACKGROUND.mix(theme::WHITE, 0.13)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(act(move |t| t.answer(answer))).child(*text)
        });
        div().m(u(20.)).w(u(380.)).relative().col().rounded(u(5.)).border_1().border_color(theme::REVAMP_BORDER).bg(theme::REVAMP_BACKGROUND.a(0.97)).glow(theme::BLACK.a(0.6), 15.)
            .track_focus(&self.focus).on_key_down(cx.listener(|this, event, _, cx| this.dialog.key(event, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.start_drag()))
            .child(div().h(u(36.)))
            .child(div().mx(u(10.)).min_h(u(60.)).px(u(30.)).py(u(20.)).center().rounded(u(5.)).border_1().border_color(theme::REVAMP_BORDER).bg(theme::REVAMP_DARKER_BACKGROUND.a(0.7)).drop_shadow()
                .child(div().w_full().text_center().text_size(u(14.)).text_color(theme::WHITE.a(0.73)).child(question.text.clone())))
            .child(div().flex().children(buttons))
            .child(light(from, to).absolute().left(u(20.)).right(u(20.)).top(u(6.)).h(u(60.)))
            .child(div().absolute().top_0().left_0().right_0().h(u(36.)).center().text_size(u(20.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::WHITE.a(0.8)).child(question.title.clone()))
            .into_any_element()
    }
    fn scene(t: &mut Tcc, name: &str) {
        let (title, text, kind) = match name {
            "error" => ("TCC", "An error occured and TCC will now close. Check error.log for more info.", MessageBoxType::Error),
            "info" => ("Information", "Data restored.", MessageBoxType::Information),
            "cancel" => ("Warning", "Do you want to keep your changes?\nThey can not be brought back later, and this text is so long that it needs several lines.", MessageBoxType::ConfirmationWithYesNoCancel),
            _ => ("Disband group", "Are you sure you want to disband the group?", MessageBoxType::ConfirmationWithYesNo),
        };
        t.ask("test", 0, title, text, kind);
    }
}
/// The glowing line under the title, which fades out to both sides.
fn light(from: Color, to: Color) -> Canvas<()> {
    draw::shape(move |bounds, window| {
        const PARTS: usize = 64;
        let (width, half, unit) = (f32::from(bounds.size.width) / PARTS as f32, f32::from(bounds.size.height) / 2., unit(window));
        for part in 0..PARTS {
            let place = (part as f32 + 0.5) / PARTS as f32;
            let visible = ((place.min(1. - place) - 0.1) / 0.3).clamp(0., 1.);
            if visible == 0. { continue; }
            let (color, x) = (from.mix(to, place), f32::from(bounds.left()) + part as f32 * width);
            let middle = f32::from(bounds.top()) + half;
            let mut band = |y: f32, height: f32, top: f32, bottom: f32| window.paint_quad(fill(Bounds::new(point(px(x), px(y)), size(px(width), px(height))),
                linear_gradient(180., linear_color_stop(color.a(top * visible), 0.), linear_color_stop(color.a(bottom * visible), 1.))));
            band(middle - half, half * 0.6, 0., 0.09);
            band(middle - half * 0.4, half * 0.4, 0.09, 0.2);
            band(middle, half * 0.4, 0.2, 0.09);
            band(middle + half * 0.4, half * 0.6, 0.09, 0.);
            band(middle - unit, unit, 1., 1.);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::answers;
    use toolbox_tcc::{Answer, MessageBoxType};
    #[test]
    fn the_careful_answer_is_the_last_one() {
        let last = |kind| answers(kind).last().unwrap().0;
        assert_eq!(last(MessageBoxType::ConfirmationWithYesNo), Answer::No);
        assert_eq!(last(MessageBoxType::ConfirmationWithYesNoCancel), Answer::Cancel);
        assert_eq!(last(MessageBoxType::Error), Answer::Ok);
    }
}
