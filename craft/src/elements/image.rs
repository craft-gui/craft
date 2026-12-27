//! Displays an image.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::Weak as WeakArc;

use craft_renderer::{RenderList, RendererProxy, TextureHandle};

use craft_resource_manager::image::ImageResource;
use craft_resource_manager::resource::Resource;
use craft_resource_manager::resource_type::ResourceType;
use craft_resource_manager::{ResourceId, ResourceManager};

use crate::app::{GUMMY_TREE, PENDING_RESOURCES};
use crate::elements::element_data::ElementData;
use crate::elements::internal_helpers::apply_generic_leaf_layout;
use crate::elements::traits::clone_element;
use crate::elements::{AsElement, DynElement, Element, ElementInternals};
use crate::layout::GummyTree;
use crate::layout::layout_context::{ImageContext, LayoutContext};
use crate::text::text_context::TextContext;

/// Displays an image.
#[derive(Clone)]
pub struct Image {
    pub(crate) inner: Rc<RefCell<ImageInner>>,
}

/// Holds a non-owning reference to an [`Image`] element.
#[derive(Clone, Debug)]
pub struct WeakImage {
    inner: Weak<RefCell<ImageInner>>,
}

impl WeakImage {
    /// Attempts to upgrade to an [`Image`] element.
    ///
    /// Returns `None` if the element has already been dropped.
    pub fn upgrade(&self) -> Option<Image> {
        self.inner.upgrade().map(|inner| Image { inner })
    }
}

#[derive(Clone)]
pub(crate) struct ImageInner {
    texture: ImageTexture,
    resource_id: ResourceId,
    element_data: ElementData,
}

/// The resource can be replaced under the same ID, including by an image of the same size.
#[derive(Clone, Default)]
pub(super) struct ImageTexture {
    source: WeakArc<Resource>,
    handle: Option<TextureHandle>,
}

impl ImageTexture {
    pub(super) fn resolve(
        &mut self,
        renderer: &RendererProxy,
        resources: &ResourceManager,
        id: &ResourceId,
    ) -> Option<&TextureHandle> {
        let resource = resources.get(id)?;
        if self.source.as_ptr() != Arc::as_ptr(&resource)
            || self.handle.as_ref().is_none_or(|texture| !renderer.owns(texture))
        {
            let image = resource.data.downcast_ref::<ImageResource>()?;
            self.handle = renderer.create_texture_from_image(Arc::new(image.clone())).ok();
            self.source = Arc::downgrade(&resource);
        }
        self.handle.as_ref()
    }
}

impl crate::elements::ElementData for ImageInner {
    fn element_data(&self) -> &ElementData {
        &self.element_data
    }

    fn element_data_mut(&mut self) -> &mut ElementData {
        &mut self.element_data
    }
}

impl Element for Image {}

impl Drop for ImageInner {
    fn drop(&mut self) {
        ElementInternals::drop(self)
    }
}

impl AsElement for Image {
    fn with<R>(&self, callback: impl FnOnce(&dyn ElementInternals) -> R) -> R {
        callback(&*self.inner.borrow())
    }

    fn with_mut<R>(&self, callback: impl FnOnce(&mut dyn ElementInternals) -> R) -> R {
        callback(&mut *self.inner.borrow_mut())
    }
}

impl ElementInternals for ImageInner {
    fn deep_clone(&self) -> DynElement {
        DynElement::new(clone_element::<Self, _>(self, |_, _| None))
    }

    fn apply_layout(
        &mut self,
        gummy_tree: &mut GummyTree,
        z_index: &mut u32,
        _text_context: &mut TextContext,
        scale_factor: f64,
    ) {
        apply_generic_leaf_layout(self, gummy_tree, z_index, scale_factor);
    }

    fn draw(
        &mut self,
        render_list: &mut RenderList,
        resources: Arc<ResourceManager>,
        scale_factor: f64,
        _text_context: &mut TextContext,
    ) {
        if !self.is_visible() {
            return;
        }
        self.maybe_start_overlay(render_list);
        self.add_hit_testable(render_list, true, scale_factor);
        self.draw_borders(render_list, scale_factor);
        let rect = self.element_data.layout.local_box().content_rectangle().scale(scale_factor);
        if let Some(texture) = self.texture.resolve(render_list.renderer(), &resources, &self.resource_id) {
            render_list.draw_texture(texture, rect);
        }
        self.maybe_end_overlay(render_list);
    }
}

impl Image {
    /// Creates a new [`WeakImage`] reference to this element.
    pub fn downgrade(&self) -> WeakImage {
        WeakImage {
            inner: Rc::downgrade(&self.inner),
        }
    }

    /// Creates a new image element with the given resource id.
    ///
    /// If the resource is not yet loaded, it will be loaded asynchronously.
    pub fn new(resource_id: ResourceId) -> Self {
        let inner = Rc::new_cyclic(|me: &Weak<RefCell<ImageInner>>| {
            RefCell::new(ImageInner {
                texture: ImageTexture::default(),
                resource_id: resource_id.clone(),
                element_data: ElementData::new(me.clone(), false),
            })
        });
        let layout_context = Some(LayoutContext::Image(ImageContext::new(resource_id.clone())));
        inner.borrow_mut().element_data.create_layout_node(layout_context);
        inner.borrow_mut().element_data.set_accessibility_role(issho::Role::Image);

        PENDING_RESOURCES.with_borrow_mut(|pending_resources| {
            pending_resources.push_back((resource_id, ResourceType::Image));
        });

        Self { inner }
    }

    /// Create an image element with a dummy resource id.
    ///
    /// This is useful for creating a placeholder image element before the actual resource is loaded.
    pub fn dummy() -> Self {
        let inner = Rc::new_cyclic(|me: &Weak<RefCell<ImageInner>>| {
            RefCell::new(ImageInner {
                texture: ImageTexture::default(),
                resource_id: ResourceId::DUMMY,
                element_data: ElementData::new(me.clone(), false),
            })
        });
        let layout_context = Some(LayoutContext::Image(ImageContext::new(ResourceId::DUMMY)));
        inner.borrow_mut().element_data.create_layout_node(layout_context);
        inner.borrow_mut().element_data.set_accessibility_role(issho::Role::Image);

        Self { inner }
    }

    pub fn set_decorative(&self, decorative: bool) {
        self.set_accessibility_hidden(decorative);
    }

    pub fn is_decorative(&self) -> bool {
        self.is_accessibility_hidden()
    }

    /// Sets the resource id.
    pub fn set_resource(&self, resource_id: ResourceId) {
        self.inner.borrow_mut().set_resource(resource_id);
    }

    /// Sets the resource. If the resource is not yet loaded, it will be loaded asynchronously.
    pub fn resource(&self) -> ResourceId {
        self.inner.borrow().get_resource_id().clone()
    }
}

impl ImageInner {
    /// Sets the resource. If the resource is not yet loaded, it will be loaded asynchronously.
    pub fn set_resource(&mut self, resource_id: ResourceId) {
        if self.resource_id != resource_id {
            self.texture = ImageTexture::default();
        }
        self.resource_id = resource_id.clone();

        PENDING_RESOURCES.with_borrow_mut(|pending_resources| {
            pending_resources.push_back((self.resource_id.clone(), ResourceType::Image));
        });

        GUMMY_TREE.with_borrow_mut(|gummy_tree| {
            let context = LayoutContext::Image(ImageContext::new(resource_id));
            let node = self
                .element_data
                .layout
                .gummy_node_id
                .expect("Failed to get Image node");
            gummy_tree.set_node_context(node, Some(context));
        });
        self.request_window_redraw();
    }

    /// Returns the resource id.
    pub fn get_resource_id(&self) -> &ResourceId {
        &self.resource_id
    }
}
