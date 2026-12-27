use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;

use image::RgbaImage;
use craft_primitives::NonNegativeF32;
use craft_primitives::geometry::Rectangle;
use craft_renderer::{GpuError, RenderList, RendererProxy, TextureHandle};
use craft_resource_manager::{ResourceId, ResourceManager, image::ImageResource, resource_type::ResourceType};
use craft_runtime::CraftRuntime;
#[cfg(target_arch = "wasm32")]
use web_time::Instant;

use crate::app::PENDING_RESOURCES;
use crate::elements::element_data::ElementData;
use crate::elements::internal_helpers::{apply_generic_container_layout, push_child_to_element};
use crate::elements::slider::time_label;
use crate::elements::traits::clone_element;
use crate::elements::{AsElement, Button, Container, DynElement, Element, ElementInternals, Slider, Text, TinyVg};
use crate::events::{ClickTrigger, Event, EventKind, Key, KeyboardEvent, NamedKey};
use crate::layout::GummyTree;
#[cfg(feature = "video")]
use crate::style::Position;
use crate::style::{AlignItems, Display, FlexDirection, JustifyContent, Unit};
use crate::text::text_context::TextContext;
use crate::{Brush, Color, pct, px, rgb, rgba};

cfg_select! {
    craft_gstreamer => {
        mod native;
        use native::Player;
        use craft_runtime::time::sleep;
    }
    all(feature = "video", target_arch = "wasm32") => {
        mod web;
        use web::{Player, sleep};
    }
    _ => {
        mod unavailable;
        use unavailable::Player;
        use craft_runtime::time::sleep;
    }
}

const CONTROLS_HEIGHT: f32 = 36.0;
const CONTROLS_TIMEOUT: Duration = Duration::from_secs(5);
const PLAY: ResourceId = ResourceId::StaticBytes(include_bytes!("../../../assets/play.tvg"));
const PAUSE: ResourceId = ResourceId::StaticBytes(include_bytes!("../../../assets/pause.tvg"));
const VOLUME: ResourceId = ResourceId::StaticBytes(include_bytes!("../../../assets/volume.tvg"));
const FULLSCREEN: ResourceId = ResourceId::StaticBytes(include_bytes!("../../../assets/fullscreen.tvg"));
const PLAYBACK_RATES: [f64; 8] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];
const NORMAL_RATE: usize = 3;

#[derive(Default)]
struct Playback {
    position: f64,
    duration: f64,
    playing: bool,
    pending: bool,
    frame: Option<RgbaImage>,
    frame_rate: Option<f64>,
}

/// Plays a video inside the Craft layout.
///
/// Desktop builds use statically linked GStreamer. Web builds use the browser's media decoder.
#[derive(Clone)]
pub struct Video {
    inner: Rc<RefCell<VideoInner>>,
}

/// Holds a non-owning reference to a [`Video`] element.
#[derive(Clone, Debug)]
pub struct WeakVideo {
    inner: Weak<RefCell<VideoInner>>,
}

impl WeakVideo {
    /// Attempts to upgrade to a [`Video`] element.
    ///
    /// Returns `None` if the element has already been dropped.
    pub fn upgrade(&self) -> Option<Video> {
        self.inner.upgrade().map(|inner| Video { inner })
    }
}

struct VideoInner {
    data: ElementData,
    me: Weak<RefCell<VideoInner>>,
    source: VideoSource,
    controls: Controls,
    show_controls: bool,
    fullscreen: bool,
    controls_deadline: Option<Instant>,
    controls_timer_running: bool,
    player: Option<Player>,
    // Retain just the newest decode, including while paused, for renderer replacement.
    frame: Option<Arc<ImageResource>>,
    texture: Option<TextureHandle>,
    frame_dirty: bool,
    last_upload: u64,
    thumbnail: Option<ResourceId>,
    show_thumbnail: bool,
    error: Option<String>,
    playing: bool,
    duration: f64,
    position: f64,
    seek_target: Option<f64>,
    frame_rate: Option<f64>,
    source_frame_rate: Option<f64>,
    rate: usize,
    muted_volume: Option<f64>,
    updating: bool,
}

#[derive(Clone)]
enum VideoSource {
    File(PathBuf),
    #[cfg(craft_gstreamer)]
    Temporary(Rc<tempfile::TempPath>),
    #[cfg(all(craft_gstreamer, feature = "http_client"))]
    Url(String),
    #[cfg(not(all(craft_gstreamer, feature = "http_client")))]
    Unavailable(&'static str),
}

#[derive(Clone)]
struct Controls {
    bar: Container,
    error_overlay: Container,
    button: Button,
    icon: TinyVg,
    track: Slider,
    volume: Slider,
    time: Text,
    fullscreen: Button,
}

impl Video {
    /// Creates a new [`WeakVideo`] reference to this element.
    pub fn downgrade(&self) -> WeakVideo {
        WeakVideo {
            inner: Rc::downgrade(&self.inner),
        }
    }

    pub fn new(path: &Path) -> Self {
        Self::from_source(VideoSource::File(path.to_owned()))
    }

    pub fn from_url(url: &str) -> Self {
        cfg_select! {
            target_arch = "wasm32" => Self::new(Path::new(url)),
            all(craft_gstreamer, feature = "http_client") => Self::from_source(VideoSource::Url(url.to_owned())),
            _ => {
                let _ = url;
                Self::from_source(VideoSource::Unavailable("Video URL playback is unavailable in this build"))
            }
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> std::io::Result<Self> {
        cfg_select! {
            craft_gstreamer => {
                let path = write_temp_video(bytes)?;
                Ok(Self::from_source(VideoSource::Temporary(Rc::new(path))))
            }
            _ => {
                let _ = bytes;
                Ok(Self::from_source(VideoSource::Unavailable("Playing video from bytes is unavailable in this build")))
            }
        }
    }

    fn from_source(source: VideoSource) -> Self {
        let (player, error) = source.open();
        let inner = Rc::new_cyclic(|me: &Weak<RefCell<VideoInner>>| {
            RefCell::new(VideoInner {
                data: ElementData::new(me.clone(), true),
                me: me.clone(),
                source,
                controls: Controls::new(me),
                show_controls: true,
                fullscreen: false,
                controls_deadline: None,
                controls_timer_running: false,
                player,
                frame: None,
                texture: None,
                frame_dirty: false,
                last_upload: 0,
                thumbnail: None,
                show_thumbnail: true,
                error,
                playing: false,
                duration: 0.0,
                position: 0.0,
                seek_target: None,
                frame_rate: None,
                source_frame_rate: None,
                rate: NORMAL_RATE,
                muted_volume: None,
                updating: false,
            })
        });
        {
            let mut element = inner.borrow_mut();
            element.set_width(Unit::Px(480.0));
            element.set_height(Unit::Px(306.0));
            element.set_max_width(pct(100));
            element.set_flex_direction(FlexDirection::Column);
            element.set_justify_content(JustifyContent::End);
            element.set_background_brush(craft_primitives::brush::Brush::Color(Color::BLACK));
            element.data.create_layout_node(None);
            element.data.set_accessibility_role(issho::Role::Group);
            element.data.set_accessibility_label("Video player");
            element.attach_controls();
            element.start_loading();
        }
        Self { inner }
    }

    pub fn set_controls(&self, visible: bool) {
        let mut video = self.inner.borrow_mut();
        video.show_controls = visible;
        if visible && video.fullscreen {
            video.reveal_fullscreen_controls();
        } else {
            video.controls_deadline = None;
            video.sync_controls_visibility();
        }
    }

    pub fn play(self) -> Self {
        self.inner.borrow_mut().set_playing(true);
        self
    }

    pub fn pause(self) -> Self {
        self.inner.borrow_mut().set_playing(false);
        self
    }

    pub fn toggle(self) -> Self {
        self.inner.borrow_mut().toggle_playback();
        self
    }

    pub fn is_playing(&self) -> bool {
        self.inner.borrow().playing
    }

    pub fn set_thumbnail(&self, thumbnail: Option<ResourceId>) {
        if let Some(resource) = &thumbnail {
            PENDING_RESOURCES.with_borrow_mut(|pending| {
                pending.push_back((resource.clone(), ResourceType::Image));
            });
        }
        let mut video = self.inner.borrow_mut();
        video.thumbnail = thumbnail;
        video.request_window_redraw();
    }

    pub fn set_frame_rate(&self, frames_per_second: Option<f64>) {
        let mut video = self.inner.borrow_mut();
        if !video.is_unavailable() {
            video.frame_rate = frames_per_second.filter(|rate| rate.is_finite() && *rate > 0.0);
        }
    }

    pub fn seek(&self, seconds: f64) {
        self.inner.borrow_mut().seek(seconds);
    }

    pub fn set_volume(&self, volume: f64) {
        self.inner.borrow_mut().set_volume(volume);
    }

    pub fn error(&self) -> Option<String> {
        self.inner.borrow().error.clone()
    }
}

impl Controls {
    fn new(owner: &Weak<RefCell<VideoInner>>) -> Self {
        let error = Text::new("Video unavailable");
        error.set_accessibility_role(issho::Role::Status);
        error.set_selectable(false);
        error.set_color(Color::WHITE);
        error.set_background_color(rgba(0, 0, 0, 204));
        error.set_border_radius_all((6.0, 6.0));
        error.set_padding(px(8), px(12), px(8), px(12));
        let error_overlay = Container::row();
        error_overlay.set_flex_grow(1.0);
        error_overlay.set_align_items(AlignItems::Center);
        error_overlay.set_justify_content(JustifyContent::Center);
        error_overlay.push_child(error);

        let bar = Container::row();
        bar.set_height(Unit::Px(CONTROLS_HEIGHT));
        bar.set_align_items(AlignItems::Center);
        bar.set_background_color(rgb(72, 72, 72));
        bar.set_flex_shrink(0.0);
        bar.set_padding_all(Unit::Px(6.0));
        bar.set_column_gap(Unit::Px(8.0));

        let icon = control_icon(PLAY);
        let button = Button::new();
        button.push_child(&icon);
        button.set_accessibility_label("Play");
        let video = owner.clone();
        button.add_click_listener(move |_| {
            if let Some(video) = video.upgrade() {
                video.borrow_mut().toggle_playback();
            }
        });

        let track = Slider::new(16.0);
        track.set_thumb_color(Brush::Color(Color::WHITE));
        track.set_width(Unit::Px(100.0));
        track.set_flex_grow(1.0);
        track.set_step(0.1);
        track.set_accessibility_label("Video time scrubber");
        track.set_accessibility_value_text_formatter(super::slider::seek_value_text);
        track.set_media_duration(0.0);
        let video = owner.clone();
        track.add_slider_value_changed_listener(move |event| {
            if let Some(video) = video.upgrade() {
                video.borrow_mut().seek(event.value);
            }
        });

        let time = Text::new("0:00 / 0:00");
        time.set_accessibility_hidden(true);
        time.set_color(Color::WHITE);
        time.set_selectable(false);

        let volume = Slider::new(16.0);
        volume.set_width(Unit::Px(64.0));
        volume.set_thumb_color(Brush::Color(Color::WHITE));
        volume.set_min(0.0);
        volume.set_max(1.0);
        volume.set_step(0.01);
        volume.set_value(1.0);
        volume.set_accessibility_label("Volume");
        let video = owner.clone();
        volume.add_slider_value_changed_listener(move |event| {
            if let Some(video) = video.upgrade() {
                video.borrow_mut().set_volume(event.value);
            }
        });
        let video = owner.clone();
        volume.add_keyboard_input_listener(move |key| {
            if matches!(key.key, Key::Named(NamedKey::ArrowUp | NamedKey::ArrowDown))
                && let Some(video) = video.upgrade()
            {
                video.borrow_mut().handle_shortcut(key);
            }
        });

        let fullscreen = Button::new();
        fullscreen.push_child(control_icon(FULLSCREEN));
        fullscreen.set_accessibility_label("Toggle fullscreen");
        let video = owner.clone();
        fullscreen.add_click_listener(move |_| {
            if let Some(video) = video.upgrade() {
                video.borrow_mut().toggle_fullscreen();
            }
        });

        bar.push_child(button.clone());
        bar.push_child(track.clone());
        bar.push_child(time.clone());
        bar.push_child(control_icon(VOLUME));
        bar.push_child(volume.clone());
        bar.push_child(fullscreen.clone());
        Self {
            bar,
            error_overlay,
            button,
            icon,
            track,
            volume,
            time,
            fullscreen,
        }
    }
}

fn control_icon(id: ResourceId) -> TinyVg {
    let icon = TinyVg::new(id);
    icon.set_decorative(true);
    icon.set_color(Color::WHITE);
    icon.set_width(Unit::Px(16.0));
    icon.set_height(Unit::Px(16.0));
    icon
}

impl VideoInner {
    fn is_unavailable(&self) -> bool {
        self.player.is_none() && self.error.is_some()
    }

    fn start_loading(&mut self) {
        #[cfg(all(craft_gstreamer, feature = "http_client"))]
        if let VideoSource::Url(url) = &self.source {
            let url = ResourceId::Url(url.clone());
            let owner = self.me.clone();
            self.controls.time.set_accessibility_hidden(false);
            self.controls.time.set_text("Loading…");
            CraftRuntime::spawn_local(async move {
                let result = download_video(url).await;
                let Some(video) = owner.upgrade() else { return };
                let mut video = video.borrow_mut();
                let result = result.and_then(|path| {
                    let player = Player::open(&path)?;
                    Ok((VideoSource::Temporary(Rc::new(path)), player))
                });
                match result {
                    Ok((source, player)) => {
                        player.volume(video.controls.volume.get_value());
                        video.source = source;
                        video.player = Some(player);
                        video.controls.time.set_accessibility_hidden(true);
                        video.controls.time.set_text("0:00 / 0:00");
                        if video.playing {
                            video.set_playing(true);
                        }
                        video.start_updates();
                    }
                    Err(error) => video.show_error(error),
                }
            });
            return;
        }
        self.start_updates();
    }

    #[cfg(not(feature = "video"))]
    fn toggle_fullscreen(&mut self) {}

    #[cfg(feature = "video")]
    fn toggle_fullscreen(&mut self) {
        if !self.fullscreen && self.is_unavailable() {
            return;
        }
        let Some(window) = self.data.window.as_ref().and_then(Weak::upgrade) else {
            return;
        };
        let Some(element) = self.data.me.upgrade() else {
            return;
        };
        let owner = self.me.clone();
        let entered = window.borrow_mut().toggle_fullscreen_content(element, move || {
            if let Some(video) = owner.upgrade() {
                video.borrow_mut().set_fullscreen(false);
            }
        });
        self.set_fullscreen(entered);
    }

    fn handle_shortcut(&mut self, key: &mut KeyboardEvent) {
        if (!self.fullscreen && self.is_unavailable())
            || !key.state.is_pressed()
            || key.is_composing
            || key.modifiers.control_key()
            || key.modifiers.alt_key()
            || key.modifiers.meta_key()
        {
            return;
        }
        if self.fullscreen {
            self.reveal_fullscreen_controls();
        }
        let position = self.seek_target.unwrap_or(self.position);
        match &key.key {
            Key::Named(NamedKey::MediaPlayPause) => {
                if !key.repeat {
                    self.toggle_playback();
                }
            }
            Key::Named(NamedKey::MediaStop) => {
                self.set_playing(false);
                self.seek(0.0);
            }
            Key::Named(NamedKey::ArrowLeft) => self.seek(position - 5.0),
            Key::Named(NamedKey::ArrowRight) => self.seek(position + 5.0),
            Key::Named(NamedKey::ArrowUp) => self.adjust_volume(0.05),
            Key::Named(NamedKey::ArrowDown) => self.adjust_volume(-0.05),
            Key::Named(NamedKey::Home) => self.seek(0.0),
            Key::Named(NamedKey::End) => self.seek(self.duration),
            Key::Character(character) => match character.as_str() {
                " " if key.target() != self.controls.button.as_dyn_element()
                    && key.target() != self.controls.fullscreen.as_dyn_element() =>
                {
                    if !key.repeat {
                        self.toggle_playback();
                    }
                }
                "k" | "K" if !key.repeat => self.toggle_playback(),
                "j" | "J" => self.seek(position - 10.0),
                "l" | "L" => self.seek(position + 10.0),
                "m" | "M" if !key.repeat => self.toggle_mute(),
                "f" | "F" if !key.repeat => self.toggle_fullscreen(),
                "," if !self.playing => self.step_frame(position, -1.0),
                "." if !self.playing => self.step_frame(position, 1.0),
                "<" => self.change_rate(self.rate.saturating_sub(1)),
                ">" => self.change_rate((self.rate + 1).min(PLAYBACK_RATES.len() - 1)),
                number if number.len() == 1 && number.as_bytes()[0].is_ascii_digit() => {
                    self.seek(self.duration * f64::from(number.as_bytes()[0] - b'0') / 10.0);
                }
                _ => return,
            },
            _ => return,
        }
        key.prevent_default();
        key.stop_propagation();
    }

    fn seek(&mut self, seconds: f64) {
        let Some(player) = &self.player else { return };
        if !seconds.is_finite() || self.duration <= 0.0 {
            return;
        }
        let seconds = seconds.clamp(0.0, self.duration);
        player.seek(seconds);
        // Keyboard shortcuts can also seek without going through the slider.
        if self.controls.track.get_value() != seconds {
            self.controls.track.set_value(seconds);
        }
        self.seek_target = Some(seconds);
        self.show_thumbnail = false;
        self.request_window_redraw();
        self.start_updates();
    }

    fn step_frame(&mut self, position: f64, offset: f64) {
        if let Some(rate) = self.frame_rate.or(self.source_frame_rate) {
            let current_frame = (position * rate + 1e-5).floor();
            self.seek((current_frame + offset + 1e-5) / rate);
        }
    }

    fn change_rate(&mut self, rate: usize) {
        if rate == self.rate || self.duration <= 0.0 {
            return;
        }
        if let Some(player) = &self.player
            && player.set_rate(PLAYBACK_RATES[rate], self.seek_target.unwrap_or(self.position))
        {
            self.rate = rate;
            self.start_updates();
        }
    }

    fn adjust_volume(&mut self, delta: f64) {
        self.set_volume(self.controls.volume.get_value() + delta);
    }

    fn set_volume(&mut self, volume: f64) {
        if self.is_unavailable() || !volume.is_finite() {
            return;
        }
        let volume = volume.clamp(0.0, 1.0);
        self.muted_volume = None;
        if let Some(player) = &self.player {
            player.volume(volume);
        }
        self.controls.volume.set_value(volume);
    }

    fn toggle_mute(&mut self) {
        if let Some(volume) = self.muted_volume {
            self.set_volume(volume);
        } else {
            let volume = self.controls.volume.get_value();
            self.set_volume(0.0);
            self.muted_volume = Some(volume);
        }
    }

    fn attach_controls(&mut self) {
        self.sync_controls_visibility();
        self.controls.error_overlay.set_display(if self.error.is_some() {
            Display::Flex
        } else {
            Display::None
        });
        let overlay = self.controls.error_overlay.as_dyn_element();
        push_child_to_element(self, overlay.inner);
        let bar = self.controls.bar.as_dyn_element();
        push_child_to_element(self, bar.inner);
    }

    #[cfg(feature = "video")]
    fn set_fullscreen(&mut self, fullscreen: bool) {
        self.fullscreen = fullscreen;
        let bar = &self.controls.bar;
        if fullscreen {
            let zero = Unit::Px(0.0);
            bar.set_position(Position::Absolute);
            bar.set_inset(Unit::Auto, zero, zero, zero);
            self.reveal_fullscreen_controls();
        } else {
            self.controls_deadline = None;
            bar.set_position(Position::Relative);
            bar.set_inset(Unit::Auto, Unit::Auto, Unit::Auto, Unit::Auto);
            self.sync_controls_visibility();
        }
    }

    fn sync_controls_visibility(&self) {
        let visible = self.show_controls && (!self.fullscreen || self.controls_deadline.is_some());
        self.controls
            .bar
            .set_display(if visible { Display::Flex } else { Display::None });
    }

    fn reveal_fullscreen_controls(&mut self) {
        if !self.show_controls {
            return;
        }
        if self
            .controls_deadline
            .replace(Instant::now() + CONTROLS_TIMEOUT)
            .is_none()
        {
            self.sync_controls_visibility();
        }
        if self.controls_timer_running {
            return;
        }
        self.controls_timer_running = true;
        let video = self.me.clone();
        CraftRuntime::spawn_local(async move {
            let mut delay = CONTROLS_TIMEOUT;
            loop {
                sleep(delay).await;
                let Some(video) = video.upgrade() else { return };
                let mut video = video.borrow_mut();
                match video.controls_time_remaining(Instant::now()) {
                    Some(remaining) => delay = remaining,
                    None => {
                        video.controls_timer_running = false;
                        return;
                    }
                }
            }
        });
    }

    fn controls_time_remaining(&mut self, now: Instant) -> Option<Duration> {
        let deadline = self.controls_deadline?;
        if now < deadline {
            return Some(deadline - now);
        }
        self.controls_deadline = None;
        self.sync_controls_visibility();
        None
    }

    fn toggle_playback(&mut self) {
        self.set_playing(!self.playing);
    }

    fn set_playing(&mut self, playing: bool) {
        let Some(player) = &self.player else {
            #[cfg(all(craft_gstreamer, feature = "http_client"))]
            if matches!(self.source, VideoSource::Url(_)) && self.error.is_none() {
                self.show_playing(playing);
            }
            return;
        };
        player.play(playing);
        if playing && self.show_thumbnail {
            self.show_thumbnail = false;
            self.request_window_redraw();
        }
        if playing && self.error.take().is_some() {
            self.controls.error_overlay.set_display(Display::None);
        }
        self.show_playing(playing);
        self.start_updates();
    }

    fn start_updates(&mut self) {
        if self.updating || self.player.is_none() {
            return;
        }
        self.updating = true;
        let video = self.me.clone();
        CraftRuntime::spawn_local(async move {
            loop {
                sleep(Duration::from_millis(16)).await;
                let Some(video) = video.upgrade() else { return };
                let mut video = video.borrow_mut();
                if !video.update() {
                    video.updating = false;
                    return;
                }
            }
        });
    }

    fn show_playing(&mut self, playing: bool) {
        if self.playing != playing {
            self.playing = playing;
            self.controls
                .button
                .set_accessibility_label(if playing { "Pause" } else { "Play" });
            self.controls.icon.set_resource_id(if playing { PAUSE } else { PLAY });
        }
    }

    fn update(&mut self) -> bool {
        let Some(player) = &mut self.player else { return false };
        let state = match player.poll() {
            Ok(state) => state,
            Err(error) => {
                self.show_error(error);
                return false;
            }
        };
        self.show_playing(state.playing);
        if let Some(rate) = state.frame_rate {
            self.source_frame_rate = Some(rate);
        }
        if !state.pending {
            self.seek_target = None;
        }
        let duration = finite_time(state.duration);
        let position = self.seek_target.unwrap_or_else(|| finite_time(state.position));
        let duration_changed = duration != self.duration;
        if duration_changed {
            self.controls.track.set_media_duration(duration);
        }
        if duration_changed || position as u64 != self.position as u64 {
            self.controls
                .time
                .set_text(&format!("{} / {}", time_label(position), time_label(duration)));
        }
        if (position - self.position).abs() >= 0.05 || !state.playing {
            self.controls.track.set_playback_position(position);
            self.position = position;
        }
        self.duration = duration;
        if let Some(image) = state.frame {
            self.decoded_frame(image);
        }
        state.playing || state.pending
    }

    fn decoded_frame(&mut self, image: RgbaImage) {
        self.frame = Some(Arc::new(ImageResource { image }));
        self.frame_dirty = true;
        let _ = self.upload_frame(&self.renderer_proxy());
        self.request_window_redraw();
    }

    fn upload_frame(&mut self, renderer: &RendererProxy) -> Result<(), GpuError> {
        let Some(frame) = &self.frame else { return Ok(()) };
        let submitted = renderer.submitted_frames();
        if let Some(texture) = &self.texture
            && renderer.owns(texture)
            && (!self.frame_dirty || self.last_upload == submitted)
        {
            return Ok(());
        }
        match &self.texture {
            Some(texture) if renderer.compatible(texture, frame) => renderer.write_image(texture, frame.clone())?,
            _ => self.texture = Some(renderer.create_texture_from_image(frame.clone())?),
        }
        self.last_upload = submitted;
        self.frame_dirty = false;
        Ok(())
    }

    fn show_error(&mut self, error: String) {
        self.error = Some(error);
        self.show_thumbnail = true;
        self.controls.error_overlay.set_display(Display::Flex);
        self.controls.time.set_accessibility_hidden(true);
        self.controls.time.set_text(&format!(
            "{} / {}",
            time_label(self.position),
            time_label(self.duration)
        ));
        self.show_playing(false);
        self.request_window_redraw();
    }
}

impl Clone for VideoInner {
    fn clone(&self) -> Self {
        let (player, error) = self.source.open();
        Self {
            data: self.data.clone(),
            me: Weak::new(),
            source: self.source.clone(),
            controls: self.controls.clone(),
            show_controls: self.show_controls,
            fullscreen: false,
            controls_deadline: None,
            controls_timer_running: false,
            player,
            frame: None,
            texture: None,
            frame_dirty: false,
            last_upload: 0,
            thumbnail: self.thumbnail.clone(),
            show_thumbnail: true,
            error,
            playing: false,
            duration: 0.0,
            position: 0.0,
            seek_target: None,
            frame_rate: self.frame_rate,
            source_frame_rate: None,
            rate: NORMAL_RATE,
            muted_volume: None,
            updating: false,
        }
    }
}

impl Element for Video {}

impl AsElement for Video {
    fn with<R>(&self, callback: impl FnOnce(&dyn ElementInternals) -> R) -> R {
        callback(&*self.inner.borrow())
    }

    fn with_mut<R>(&self, callback: impl FnOnce(&mut dyn ElementInternals) -> R) -> R {
        callback(&mut *self.inner.borrow_mut())
    }
}

impl crate::elements::ElementData for VideoInner {
    fn element_data(&self) -> &ElementData {
        &self.data
    }

    fn element_data_mut(&mut self) -> &mut ElementData {
        &mut self.data
    }
}

impl Drop for VideoInner {
    fn drop(&mut self) {
        ElementInternals::drop(self);
        // Close the decoder before the last owner removes a downloaded file.
        self.player = None;
    }
}

impl ElementInternals for VideoInner {
    fn deep_clone(&self) -> DynElement {
        let inner = clone_element(self, |_, _| None);
        {
            let mut clone = inner.borrow_mut();
            clone.remove_all_children();
            clone.me = Rc::downgrade(&inner);
            clone.controls = Controls::new(&Rc::downgrade(&inner));
            clone.attach_controls();
            clone.set_volume(self.muted_volume.unwrap_or_else(|| self.controls.volume.get_value()));
            if self.muted_volume.is_some() {
                clone.toggle_mute();
            }
            clone.start_loading();
        }
        DynElement::new(inner)
    }

    fn is_keyboard_focusable(&self) -> bool {
        self.fullscreen || !self.is_unavailable()
    }

    fn apply_layout(&mut self, tree: &mut GummyTree, z_index: &mut u32, _: &mut TextContext, scale: f64) {
        apply_generic_container_layout(self, tree, z_index, scale);
    }

    fn draw(
        &mut self,
        render_list: &mut RenderList,
        resources: Arc<ResourceManager>,
        scale: f64,
        text: &mut TextContext,
    ) {
        if !self.is_visible() {
            return;
        }
        self.maybe_start_overlay(render_list);
        self.add_hit_testable(render_list, true, scale);
        self.draw_borders(render_list, scale);
        self.maybe_start_layer(render_list, scale);
        if self.upload_frame(render_list.renderer()).is_ok() && self.frame_dirty {
            render_list.request_redraw();
        }
        let thumbnail = self
            .thumbnail
            .as_ref()
            .filter(|_| self.show_thumbnail)
            .and_then(|id| resources.get(id).map(|resource| (id, resource)));
        let thumbnail = thumbnail
            .as_ref()
            .and_then(|(id, resource)| resource.data.downcast_ref::<ImageResource>().map(|image| (*id, image)));
        let dimensions = thumbnail
            .map(|(_, image)| (image.get_width(), image.get_height()))
            .or_else(|| self.texture.as_ref().map(|tex| (tex.width(), tex.height())));
        if let Some((width, height)) = dimensions {
            let local_box = self.data.layout.local_box();
            let content = local_box.content_rectangle_size();
            let available_height = if self.show_controls && !self.fullscreen {
                content.height - CONTROLS_HEIGHT
            } else {
                content.height
            };
            if content.width > 0.0 && available_height > 0.0 {
                let origin = local_box.content_rectangle_position();
                let (image_width, image_height) = (width as f32, height as f32);
                let fit = (content.width / image_width).min(available_height / image_height);
                let width = image_width * fit;
                let height = image_height * fit;
                let rect = Rectangle::new(
                    origin.x as f32 + (content.width - width) * 0.5,
                    origin.y as f32 + (available_height - height) * 0.5,
                    NonNegativeF32::new(width).unwrap(),
                    NonNegativeF32::new(height).unwrap(),
                );
                if let Some((id, _)) = thumbnail {
                    render_list.draw_image(rect.scale(scale), id.clone());
                } else if let Some(texture) = &self.texture {
                    render_list.draw_texture(texture, rect.scale(scale));
                }
            }
        }
        self.draw_children(render_list, resources, scale, text);
        self.maybe_end_layer(render_list);
        self.maybe_end_overlay(render_list);
    }

    fn on_event(&mut self, event: &mut EventKind, _: &mut TextContext) {
        match event {
            EventKind::Click(click)
                if matches!(click.trigger, ClickTrigger::Pointer { .. })
                    && click.target() == click.current_target() =>
            {
                self.focus();
                self.toggle_playback();
            }
            EventKind::KeyDown(key) => self.handle_shortcut(key),
            EventKind::PointerMoved(_) | EventKind::PointerDown(_) if self.fullscreen => {
                self.reveal_fullscreen_controls();
            }
            _ => {}
        }
    }
}

impl VideoSource {
    fn open(&self) -> (Option<Player>, Option<String>) {
        let path = match self {
            Self::File(path) => path.as_path(),
            #[cfg(craft_gstreamer)]
            Self::Temporary(path) => path.as_ref().as_ref(),
            #[cfg(all(craft_gstreamer, feature = "http_client"))]
            Self::Url(_) => return (None, None),
            #[cfg(not(all(craft_gstreamer, feature = "http_client")))]
            Self::Unavailable(message) => return (None, Some((*message).to_owned())),
        };
        match Player::open(path) {
            Ok(player) => (Some(player), None),
            Err(error) => (None, Some(error)),
        }
    }
}

#[cfg(craft_gstreamer)]
fn write_temp_video(bytes: &[u8]) -> std::io::Result<tempfile::TempPath> {
    use std::io::Write;

    let mut file = tempfile::NamedTempFile::new()?;
    file.write_all(bytes)?;
    Ok(file.into_temp_path())
}

#[cfg(all(craft_gstreamer, feature = "http_client"))]
async fn download_video(url: ResourceId) -> Result<tempfile::TempPath, String> {
    let bytes = craft_runtime::time::timeout(Duration::from_secs(45), url.fetch_data_from_resource_id())
        .await
        .map_err(|_| format!("Download timed out for {url}"))?
        .ok_or_else(|| format!("Could not download {url}"))?;
    craft_runtime::task::spawn_blocking(move || write_temp_video(&bytes))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())
}

fn finite_time(time: f64) -> f64 {
    if time.is_finite() { time.max(0.0) } else { 0.0 }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::RendererType;
    use crate::drivers::headless::run;
    use crate::elements::Window;
    use crate::geometry::Size;

    #[cfg(not(craft_gstreamer))]
    #[test]
    fn unavailable_sources_never_start_playback() {
        for video in [
            Video::new(Path::new("clip.mp4")),
            Video::from_url("https://example.invalid/clip.mp4"),
            Video::from_bytes(b"clip").unwrap(),
        ] {
            video.set_thumbnail(Some(ResourceId::DUMMY));
            let video = video.play();
            assert!(!video.is_playing());
            video.seek(10.0);
            video.set_volume(0.5);
            video.set_frame_rate(Some(30.0));
            let video = video.pause().toggle();
            assert!(!video.is_playing());
            assert!(video.error().is_some());
            let inner = video.inner.borrow();
            assert!(!inner.updating);
            assert!(inner.show_thumbnail);
            assert_eq!(inner.thumbnail, Some(ResourceId::DUMMY));
            assert!(inner.controls.error_overlay.with(|overlay| overlay.is_visible()));
        }
    }

    #[cfg(not(all(craft_gstreamer, feature = "http_client")))]
    #[test]
    fn unavailable_video_centers_the_error_above_the_controls() {
        run("Unavailable video", |test| {
            let window = Window::new_with_renderer("Unavailable video", RendererType::Blank);
            let video = Video::from_url("https://example.invalid/clip.mp4");
            let controls = video.inner.borrow().controls.clone();
            window.push_child(&video);
            test.open(&window, Size::new(480.0, 306.0));

            test.click(&controls.button);
            test.click(&controls.fullscreen);
            assert!(!video.is_playing());
            assert!(!video.inner.borrow().fullscreen);
            let label = controls.error_overlay.get_first_child().unwrap();
            assert_eq!(label.get_accessibility_role(), issho::Role::Status);
            let label = label.get_computed_box_transformed().border_rectangle();
            let bar = controls.bar.get_computed_box_transformed().border_rectangle();
            assert!(label.width() > 0.0 && label.height() > 0.0);
            assert!((label.x() + label.width() / 2.0 - 240.0).abs() <= 1.0);
            assert!((label.y() + label.height() / 2.0 - bar.y() / 2.0).abs() <= 1.0);
            assert_eq!(bar.height(), CONTROLS_HEIGHT);

            video.set_controls(false);
            test.drive();
            assert!(!controls.bar.with(|bar| bar.is_visible()));
            assert!(controls.error_overlay.with(|overlay| overlay.is_visible()));
        });
    }

    #[cfg(craft_gstreamer)]
    #[test]
    fn fullscreen_can_exit_after_a_load_error() {
        run("Video error", |test| {
            let window = Window::new_with_renderer("Video error", RendererType::Blank);
            let video = Video::from_bytes(include_bytes!("../../../tests/assets/video-smoke.mp4")).unwrap();
            window.push_child(&video);
            test.open(&window, Size::new(480.0, 306.0));
            let mut inner = video.inner.borrow_mut();
            assert!(!inner.controls.error_overlay.with(|overlay| overlay.is_visible()));
            inner.toggle_fullscreen();
            assert!(inner.fullscreen);
            inner.player = None;
            inner.show_error("Could not load video".to_owned());
            assert!(inner.controls.error_overlay.with(|overlay| overlay.is_visible()));
            inner.toggle_fullscreen();
            assert!(!inner.fullscreen);
        });
    }
}
