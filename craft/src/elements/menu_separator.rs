use crate::elements::{AsElement, Container, Element, ElementInternals, WeakContainer};
use crate::theme::ColorRole;
use crate::{Role, px, rgb};

#[derive(Clone)]
pub struct MenuSeparator {
    inner: Container,
}

#[derive(Clone, Debug)]
pub struct WeakMenuSeparator {
    inner: WeakContainer,
}

impl WeakMenuSeparator {
    pub fn upgrade(&self) -> Option<MenuSeparator> {
        self.inner.upgrade().map(|inner| MenuSeparator { inner })
    }
}

impl Default for MenuSeparator {
    fn default() -> Self {
        Self::new()
    }
}

impl MenuSeparator {
    pub fn new() -> Self {
        let inner = Container::new();
        inner.set_accessibility_role(Role::Separator);
        inner.set_height(px(1));
        inner.set_margin_vertical(px(4));
        inner.set_background_color(rgb(212, 212, 216));
        inner.set_background_role(ColorRole::OutlineVariant);
        Self { inner }
    }

    pub fn downgrade(&self) -> WeakMenuSeparator {
        WeakMenuSeparator {
            inner: self.inner.downgrade(),
        }
    }
}

impl Element for MenuSeparator {}

impl AsElement for MenuSeparator {
    fn with<R>(&self, callback: impl FnOnce(&dyn ElementInternals) -> R) -> R {
        self.inner.with(callback)
    }

    fn with_mut<R>(&self, callback: impl FnOnce(&mut dyn ElementInternals) -> R) -> R {
        self.inner.with_mut(callback)
    }
}
