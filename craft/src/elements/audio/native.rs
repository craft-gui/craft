use std::cell::RefCell;
use std::path::Path;
use std::rc::{Rc, Weak};
use std::time::Duration;

use maudio::engine::Engine;
use maudio::sound::Sound;

use craft_runtime::CraftRuntime;
use craft_runtime::time::sleep;

use super::{AudioInner, PlaybackTimes};

thread_local! {
    // WASAPI needs its worker thread during shutdown. Keep ownership with the
    // players so the engine is released before Windows runs TLS destructors.
    static ENGINE: RefCell<Weak<Engine>> = {
        #[cfg(target_os = "windows")]
        {
            // Initialize COM in winit's apartment before MiniAudio chooses its threading model.
            use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
            unsafe {
                CoInitializeEx(None, COINIT_APARTMENTTHREADED).unwrap();
            }
        }
        RefCell::new(Weak::new())
    };
}

pub(super) struct Player {
    sound: Sound,
    _engine: Rc<Engine>,
    owner: Weak<RefCell<AudioInner>>,
    updating: bool,
}

impl Player {
    pub fn open(path: &Path, owner: Weak<RefCell<AudioInner>>) -> Option<Self> {
        let engine = ENGINE.with_borrow_mut(|cached| {
            if let Some(engine) = cached.upgrade() {
                return Some(engine);
            }
            let engine = Rc::new(Engine::new().ok()?);
            *cached = Rc::downgrade(&engine);
            Some(engine)
        })?;
        let sound = engine.new_sound_from_file(path).ok()?;
        Some(Self {
            sound,
            _engine: engine,
            owner,
            updating: false,
        })
    }

    pub fn is_playing(&self) -> bool {
        self.sound.is_playing() && !self.sound.ended()
    }

    pub fn play(&mut self) {
        if self.sound.play_sound().is_err() || self.updating {
            return;
        }
        self.updating = true;
        let owner = self.owner.clone();
        CraftRuntime::spawn_local(async move {
            loop {
                sleep(Duration::from_millis(250)).await;
                let Some(owner) = owner.upgrade() else { return };
                let mut audio = owner.borrow_mut();
                if !audio.update() {
                    if let Some(player) = &mut audio.player {
                        player.updating = false;
                    }
                    return;
                }
            }
        });
    }

    pub fn pause(&mut self) {
        let _ = self.sound.stop_sound();
    }

    pub fn seek(&mut self, seconds: f64) {
        let _ = self.sound.seek_to_second(seconds as f32);
    }

    pub fn set_volume(&mut self, volume: f64) {
        self.sound.set_volume(volume as f32);
    }

    pub fn times(&self) -> Option<PlaybackTimes> {
        Some(PlaybackTimes {
            position: f64::from(self.sound.cursor_seconds().ok()?),
            duration: f64::from(self.sound.length_seconds().unwrap_or_default()),
        })
    }
}
