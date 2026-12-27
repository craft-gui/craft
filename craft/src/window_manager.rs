use std::rc::Rc;

use smallvec::SmallVec;

use winit::window::WindowId;

use crate::app::{App, GUMMY_TREE};
use crate::elements::{ElementData, WeakWindow, Window};

pub(crate) struct WindowManager {
    windows: SmallVec<[Window; 4]>,
}

impl WindowManager {
    pub(crate) fn new() -> Self {
        Self {
            windows: SmallVec::new(),
        }
    }

    pub(crate) fn add_window(&mut self, window: Window) {
        self.windows.push(window);
    }

    pub(crate) fn windows(&self) -> &[Window] {
        &self.windows
    }

    pub(crate) fn clone_windows(&self) -> SmallVec<[Window; 4]> {
        self.windows.clone()
    }

    pub(crate) fn get_window_by_id(&self, window_id: WindowId) -> Option<Window> {
        for window in &self.windows {
            if let Some(winit_window) = window.winit_window()
                && winit_window.id() == window_id
            {
                return Some(window.clone());
            }
        }
        None
    }

    /// Dirties all gummy nodes and redraws each window.
    pub(crate) fn dirty_and_redraw_all_windows(&mut self, craft_app: &mut App) {
        if !craft_app.active {
            return;
        }

        // Create windows that were created during the program run.
        for window_element in &self.windows {
            let id = window_element
                .inner
                .borrow_mut()
                .element_data()
                .layout
                .gummy_node_id
                .unwrap();
            GUMMY_TREE.with_borrow_mut(|gummy_tree| {
                gummy_tree.mark_node_and_leaves_dirty(id);
            });
            window_element.request_redraw();
        }
    }

    pub fn close_window(&mut self, window: &Window) {
        let popups = window.popups().to_vec();
        for popup in popups.iter().filter_map(WeakWindow::upgrade) {
            self.close_window(&popup);
        }
        self.windows.retain(|w| {
            let is_target = Rc::ptr_eq(&w.inner, &window.inner);
            if is_target {
                window.inner.borrow_mut().close_internal();
            }
            !is_target
        });
    }

    pub fn len(&self) -> usize {
        self.windows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub(crate) fn clear(&mut self) {
        self.windows.clear();
    }
}
