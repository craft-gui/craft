use crate::elements::element_data::ElementData;
use crate::elements::{ContextMenu, ContextMenuItem, Element, ElementInternals, Text, Window};
use crate::events::{ContextRequestedEvent, Event, PointerButton, PointerButtonEvent};
use crate::px;

#[derive(Clone, Copy)]
pub(super) enum TextAction {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Delete,
    SelectAll,
}

pub(super) fn starts_selection(event: &PointerButtonEvent, data: &ElementData) -> bool {
    // On macOS, winit sends a left press before the context request for Control-click.
    let control_click = cfg!(target_os = "macos")
        && data
            .window
            .as_ref()
            .and_then(|window| window.upgrade())
            .is_some_and(|window| window.borrow().modifiers.control_key());
    event.button == Some(PointerButton::Left) && !control_click
}

pub(super) fn show_text_menu(
    host: &mut dyn ElementInternals,
    request: &mut ContextRequestedEvent,
    actions: &[TextAction],
) -> bool {
    // Leave explicit menus to the usual context request dispatch.
    if actions.is_empty()
        || host.element_data().context_menu.is_some()
        || std::iter::successors(host.parent(), |parent| parent.get_parent().ok())
            .any(|parent| parent.get_context_menu().is_some())
    {
        return false;
    }
    let Some(inner) = host.element_data().window.as_ref().and_then(|window| window.upgrade()) else {
        return false;
    };

    let target = host.to_dyn_element().downgrade();
    let menu = ContextMenu::column();
    menu.set_accessibility_label("Text");
    menu.set_min_width(px(144));
    for &action in actions {
        let label = match action {
            TextAction::Undo => "Undo",
            TextAction::Redo => "Redo",
            TextAction::Cut => "Cut",
            TextAction::Copy => "Copy",
            TextAction::Paste => "Paste",
            TextAction::Delete => "Delete",
            TextAction::SelectAll => "Select All",
        };
        let item = ContextMenuItem::row();
        item.set_accessibility_label(label);
        let text = Text::new(label);
        text.set_selectable(false);
        item.push_child(text);
        let target = target.clone();
        item.add_click_listener(move |_| {
            if let Some(target) = target.upgrade() {
                target.emit_custom_event(action);
            }
        });
        menu.push_child(item);
    }
    let position = request.position.unwrap_or_else(|| host.get_computed_box_transformed().position);
    host.focus();
    menu.show(&Window { inner }, Some(position));
    request.prevent_default();
    true
}
