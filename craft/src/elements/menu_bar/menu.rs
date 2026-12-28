use crate::elements::{AsElement, Container, Element, WindowType};
use crate::events::{Event, Key, KeyboardEvent, NamedKey};
use crate::theme::ColorRole;
use crate::{Role, px};

pub(super) fn new() -> Container {
    let menu = Container::column();
    menu.set_accessibility_role(Role::Menu);
    menu.set_min_width(px(144));
    menu.set_padding_all(px(4));
    menu.set_background_role(ColorRole::SurfaceContainer);
    menu.add_keyboard_input_listener(handle_key);
    menu
}

pub(super) fn focus(menu: &impl Element, action: NamedKey) {
    let mut items = menu.get_children();
    items.retain(|item| {
        let item = item.borrow();
        item.is_visible() && !item.element_data().accessibility_hidden && item.is_keyboard_focusable()
    });
    if items.is_empty() {
        menu.focus_element();
        return;
    }
    let current = items.iter().position(Element::is_focused);
    let last = items.len() - 1;
    let next = match action {
        NamedKey::ArrowDown => current.filter(|&i| i < last).map_or(0, |i| i + 1),
        NamedKey::ArrowUp => current.and_then(|i| i.checked_sub(1)).unwrap_or(last),
        NamedKey::End => last,
        _ => 0,
    };
    items[next].focus_element();
}

fn handle_key(key: &mut KeyboardEvent) {
    if !key.state.is_pressed() || key.is_default_prevented() {
        return;
    }
    let Key::Named(mut action) = key.key else { return };
    let menu = key.current_target();
    let Some(window) = menu.with(|menu| menu.element_data().window()) else {
        return;
    };
    if window.window_type() != WindowType::Flyout {
        return;
    }
    if action == NamedKey::Tab {
        action = if key.modifiers.shift_key() {
            NamedKey::ArrowUp
        } else {
            NamedKey::ArrowDown
        };
    }
    match action {
        NamedKey::Escape | NamedKey::ArrowLeft if window.dismiss_popup() => {}
        NamedKey::Escape => window.close(),
        NamedKey::ArrowLeft if window.parent_flyout().is_some() => window.close(),
        NamedKey::ArrowRight if key.target().get_first_child().is_ok() || window.parent_flyout().is_some() => {
            return;
        }
        NamedKey::ArrowLeft | NamedKey::ArrowRight if key.modifiers.is_empty() => {
            let Some(item) = window.inner.borrow().popup_trigger() else {
                return;
            };
            if let Some(next) = super::adjacent_item(&item, action) {
                window.close();
                next.focus_element();
            }
        }
        NamedKey::ArrowDown | NamedKey::ArrowUp | NamedKey::Home | NamedKey::End => {
            window.dismiss_popup();
            focus(&menu, action);
        }
        _ => return,
    }
    key.prevent_default();
}
