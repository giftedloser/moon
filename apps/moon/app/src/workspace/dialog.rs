//! Confirmation dialogs: a title, a sentence, and a few buttons. Escape
//! cancels; Enter takes the first (primary) button.

use super::Workspace;
use crate::actions::*;
use gpui::{div, prelude::*, px, AnyElement, Context, FocusHandle, SharedString, Window};
use std::rc::Rc;
use univrs_ui::{self as ui, ButtonKind};

pub type Run = Rc<dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>)>;

pub struct Button {
    pub label: SharedString,
    pub kind: ButtonKind,
    pub run: Run,
}

pub fn button(
    label: impl Into<SharedString>,
    kind: ButtonKind,
    run: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
) -> Button {
    Button {
        label: label.into(),
        kind,
        run: Rc::new(run),
    }
}

pub struct Dialog {
    pub title: SharedString,
    pub body: SharedString,
    /// Primary first; Cancel is always added at the end.
    pub buttons: Vec<Button>,
    focus: FocusHandle,
}

impl Workspace {
    pub fn show_dialog(
        &mut self,
        title: impl Into<SharedString>,
        body: impl Into<SharedString>,
        buttons: Vec<Button>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = cx.focus_handle();
        window.focus(&focus);
        self.dialog = Some(Dialog {
            title: title.into(),
            body: body.into(),
            buttons,
            focus,
        });
        cx.notify();
    }

    pub fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.take().is_some() {
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    fn press(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(run) = self
            .dialog
            .as_ref()
            .and_then(|d| d.buttons.get(i))
            .map(|b| b.run.clone())
        else {
            return;
        };
        self.close_dialog(window, cx);
        run(self, window, cx);
    }

    pub fn render_dialog(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.dialog.as_ref()?;
        let p = ui::palette(cx);
        // Orbit's dialog: the title in the display face, the body, and a
        // footer bar with the buttons and their keys.
        let mut buttons: Vec<AnyElement> =
            vec![ui::button("dlg-cancel", "Cancel", ButtonKind::Ghost, cx)
                .child(ui::kbd("esc", cx))
                .on_click(cx.listener(|this, _, w, cx| this.close_dialog(w, cx)))
                .into_any_element()];
        for (i, b) in d.buttons.iter().enumerate().rev() {
            let mut btn = ui::button(
                SharedString::from(format!("dlg-{i}")),
                b.label.clone(),
                b.kind,
                cx,
            );
            if i == 0 {
                btn = if matches!(b.kind, ButtonKind::Primary) {
                    btn.child(ui::kbd_on_primary("↵", cx))
                } else {
                    btn.child(ui::kbd("↵", cx))
                };
            }
            buttons.push(
                btn.on_click(cx.listener(move |this, _, w, cx| this.press(i, w, cx)))
                    .into_any_element(),
            );
        }
        let card = ui::modal_card(440., cx)
            .child(ui::dialog::head(d.title.clone(), vec![], None, cx))
            .child(
                div()
                    .px(px(16.))
                    .pb(px(18.))
                    .text_size(px(12.5))
                    .line_height(px(19.))
                    .text_color(p.fg_muted)
                    .child(d.body.clone()),
            )
            .child(
                div()
                    .px(px(14.))
                    .py(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .border_t_1()
                    .border_color(p.line)
                    .bg(p.bg)
                    .child(div().flex_1())
                    .children(buttons),
            );
        Some(
            div()
                .id("dialog-scrim")
                .key_context("Overlay Dialog")
                .track_focus(&d.focus)
                .absolute()
                .inset_0()
                .occlude()
                .bg(p.backdrop)
                .flex()
                .items_center()
                .justify_center()
                .on_action(cx.listener(|this, _: &Dismiss, w, cx| this.close_dialog(w, cx)))
                .on_action(cx.listener(|this, _: &Confirm, w, cx| this.press(0, w, cx)))
                .child(ui::animate_in(
                    div().id("dialog-content").relative().child(card),
                    "dialog-in",
                    160,
                    |d, t| d.opacity(t).top(px(10. * (1. - t))),
                ))
                .into_any_element(),
        )
    }
}
