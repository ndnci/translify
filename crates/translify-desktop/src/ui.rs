//! Components, drawn with GPUI primitives only.
//!
//! Every interactive component is focusable, reachable with Tab, activated with Enter or
//! Space, has a visible focus ring and an accessible role and label.

use std::rc::Rc;

use gpui::{
    AnyView, App, AppContext, ClickEvent, Context, Div, ElementId, FontWeight, Hsla, IntoElement, ParentElement, Render, Role,
    SharedString, Stateful, Styled, Svg, Toggled, Window, div, prelude::*, px, relative, rems, svg,
};

use crate::theme::{Theme, Tone, size};

pub type Handler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

pub fn theme(cx: &App) -> &Theme {
    cx.global::<Theme>()
}

/// A monochrome icon from `assets/icons`, tinted with `color`.
pub fn icon(name: &str, size: f32, color: Hsla) -> Svg {
    svg().path(SharedString::from(format!("icons/{name}.svg"))).size(rems(size)).flex_none().text_color(color)
}

/// The text shown when the pointer rests on an element.
pub struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        div()
            .max_w(rems(24.))
            .px(rems(0.6))
            .py(rems(0.35))
            .rounded(px(7.))
            .bg(t.text)
            .text_color(t.bg)
            .text_size(rems(size::SMALL))
            .line_height(relative(1.4))
            .shadow_md()
            .child(self.0.clone())
    }
}

/// A tooltip builder for `.tooltip(...)`.
pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

pub fn heading(text: impl Into<SharedString>, level: usize, cx: &App) -> Stateful<Div> {
    let text = text.into();
    let size = match level {
        1 => size::TITLE + 0.2,
        2 => size::TITLE - 0.13,
        _ => size::LEAD,
    };
    div()
        .id(ElementId::Name(SharedString::from(format!("heading-{level}-{text}"))))
        .role(Role::Heading)
        .aria_level(level)
        .aria_label(text.clone())
        .text_size(rems(size))
        .font_weight(if level == 1 { FontWeight::BOLD } else { FontWeight::SEMIBOLD })
        .text_color(theme(cx).text)
        .child(text)
}

pub fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_size(rems(size::BODY)).text_color(theme(cx).text_muted).line_height(relative(1.45)).child(text.into())
}

pub fn small(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_size(rems(size::SMALL)).text_color(theme(cx).text_faint).child(text.into())
}

/// A label above a form control.
pub fn label(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_size(rems(size::SMALL)).font_weight(FontWeight::MEDIUM).text_color(theme(cx).text_muted).child(text.into())
}

pub fn card(cx: &App) -> Div {
    let t = theme(cx);
    div().flex().flex_col().gap(rems(0.75)).p(rems(1.1)).rounded(px(10.)).bg(t.surface).border_1().border_color(t.border)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

/// A button. Disabled buttons stay focusable so screen readers can explain why.
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    icon: Option<&'static str>,
    variant: Variant,
    disabled: bool,
    /// Only the icon shows; the label is the tooltip and what screen readers say.
    icon_only: bool,
    description: Option<SharedString>,
    on_click: Option<Handler>,
}

pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button {
        id: id.into(),
        label: label.into(),
        icon: None,
        variant: Variant::Secondary,
        disabled: false,
        icon_only: false,
        description: None,
        on_click: None,
    }
}

/// A square button with only an icon: `label` shows on hover and is read by screen readers.
pub fn icon_button(id: impl Into<ElementId>, name: &'static str, label: impl Into<SharedString>) -> Button {
    let mut button = button(id, label).icon(name).ghost();
    button.icon_only = true;
    button
}

impl Button {
    pub fn primary(mut self) -> Self {
        self.variant = Variant::Primary;
        self
    }

    pub fn ghost(mut self) -> Self {
        self.variant = Variant::Ghost;
        self
    }

    pub fn danger(mut self) -> Self {
        self.variant = Variant::Danger;
        self
    }

    pub fn icon(mut self, name: &'static str) -> Self {
        self.icon = Some(name);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn description(mut self, text: impl Into<SharedString>) -> Self {
        self.description = Some(text.into());
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = theme(cx).clone();
        let (bg, fg, hover, border) = match self.variant {
            Variant::Primary => (t.accent, t.on_accent, t.accent_hover, t.accent),
            Variant::Secondary => (t.surface, t.text, t.hover, t.border_strong),
            Variant::Ghost => (gpui::transparent_black(), t.text_muted, t.hover, gpui::transparent_black()),
            Variant::Danger => (t.surface, t.danger.fg, t.danger.bg, t.danger.fg),
        };
        div()
            .id(self.id)
            .role(Role::Button)
            .aria_label(self.label.clone())
            .when_some(self.description.clone(), |el, d| el.aria_description(d))
            .when_some(self.description.or_else(|| self.icon_only.then(|| self.label.clone())), |el, d| el.tooltip(tip(d)))
            .focusable()
            .tab_stop(true)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(rems(0.45))
            .when(self.icon_only, |el| el.w(rems(2.15)))
            .when(!self.icon_only, |el| el.px(rems(0.85)))
            .h(rems(2.15))
            .rounded(px(8.))
            .border_1()
            .border_color(border)
            .bg(bg)
            .text_color(fg)
            .text_size(rems(size::BODY))
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .focus_visible(|s| s.border_2().border_color(t.focus))
            .when(self.disabled, |el| el.opacity(0.5))
            .when(!self.disabled, |el| el.cursor_pointer().hover(|s| s.bg(hover)))
            .children(self.icon.map(|name| icon(name, 1.0, fg)))
            .when(!self.icon_only, |el| el.child(self.label))
            .when_some(self.on_click.filter(|_| !self.disabled), |el, f| el.on_click(move |e, w, cx| f(e, w, cx)))
    }
}

/// A pill: icon and word on a soft background.
pub fn badge(tone: Tone, icon_name: &str, text: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(rems(0.3))
        .px(rems(0.5))
        .py(rems(0.12))
        .rounded(px(999.))
        .bg(tone.bg)
        .text_color(tone.fg)
        .text_size(rems(size::SMALL))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(icon(icon_name, 0.85, tone.fg))
        .child(text.into())
}

/// A choice that is on or off, shown as a chip with a check mark when on.
pub fn chip(
    id: impl Into<ElementId>,
    on: bool,
    text: impl Into<SharedString>,
    f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let t = theme(cx).clone();
    let text = text.into();
    div()
        .id(id)
        .role(Role::CheckBox)
        .aria_label(text.clone())
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .focusable()
        .tab_stop(true)
        .flex()
        .items_center()
        .gap(rems(0.35))
        .h(rems(2.))
        .px(rems(0.75))
        .rounded(px(999.))
        .border_1()
        .border_color(if on { t.accent } else { t.border_strong })
        .bg(if on { t.selection } else { t.surface })
        .text_color(t.text)
        .text_size(rems(size::BODY))
        .cursor_pointer()
        .hover(|s| s.bg(t.hover))
        .focus_visible(|s| s.border_2().border_color(t.focus))
        .child(icon(if on { "check" } else { "plus" }, 0.9, if on { t.accent_text } else { t.text_faint }))
        .child(text)
        .on_click(f)
}

/// A tab of a tab bar.
pub fn tab(
    id: impl Into<ElementId>,
    selected: bool,
    text: impl Into<SharedString>,
    f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let t = theme(cx).clone();
    let text = text.into();
    div()
        .id(id)
        .role(Role::Tab)
        .aria_label(text.clone())
        .aria_selected(selected)
        .focusable()
        .tab_stop(true)
        .px(rems(0.8))
        .py(rems(0.45))
        .border_b_2()
        .border_color(if selected { t.accent } else { gpui::transparent_black() })
        .text_size(rems(size::BODY))
        .font_weight(if selected { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
        .text_color(if selected { t.text } else { t.text_muted })
        .cursor_pointer()
        .hover(|s| s.text_color(t.text))
        .focus_visible(|s| s.bg(t.hover))
        .child(text)
        .on_click(f)
}
