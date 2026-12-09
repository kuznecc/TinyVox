//! TinyVox: hold the trigger key (right Option unless chosen otherwise), speak, let go: the text lands in the focused
//! field. A short tap does nothing; Esc cancels dictation.
//! Speech models come from the tinyasr repository: picked on first launch (or in the menu), downloaded once.

mod alloc;
mod audio;
mod engine;
mod hotkey;
mod hud;
mod login;
mod models;
mod paste;
mod tray;

use std::cell::RefCell;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchTime};
use objc2::MainThreadOnly;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSApplication, NSApplicationActivationPolicy, NSPopUpButton};
use objc2_foundation::{MainThreadMarker, NSBundle, NSPoint, NSRect, NSSize, NSString, NSTimer, ns_string};

use engine::{Cmd, Out};
use hotkey::{Key, Trigger};
use hud::Mode;
use models::Entry;
use tray::Tray;

#[global_allocator]
static ALLOC: alloc::Alloc = alloc::Alloc;

/// Held this long with no other key, the trigger starts a dictation: a shortcut (⌘C, ⌥-letters) never opens the
/// microphone or the island. Speech starts later than this anyway.
const START_DELAY: Duration = Duration::from_millis(180);
/// Without a model and without the catalog (offline): try again after this.
const CATALOG_RETRY: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Idle,
    /// Trigger down, not yet START_DELAY.
    Pending(Instant),
    Holding,
    Finishing,
}

#[derive(Debug, PartialEq, Eq)]
enum KeyAction {
    Arm,
    Stop,
    Cancel,
}

impl Phase {
    fn key_action(self, key: Key, trigger_down: &mut bool) -> Option<KeyAction> {
        match key {
            // A stream can stop before the trigger is released. Ignore repeated down events until then.
            Key::Down if std::mem::replace(trigger_down, true) => return None,
            Key::Up => *trigger_down = false,
            _ => {}
        }
        match (self, key) {
            (Self::Idle, Key::Down) => Some(KeyAction::Arm),
            (Self::Pending(_), Key::Up | Key::Other | Key::Esc) => Some(KeyAction::Cancel),
            (Self::Holding, Key::Up) => Some(KeyAction::Stop),
            (Self::Holding, Key::Esc | Key::Other) => Some(KeyAction::Cancel),
            _ => None,
        }
    }
}

struct App {
    phase: Phase,
    trigger_down: bool,
    id: u64,
    mic: Option<audio::Mic>,
    engine: Sender<Cmd>,
    tray: Tray,
    /// The model loaded (or loading).
    model: Option<String>,
    model_load_id: u64,
    downloading: Option<String>,
    /// Downloaded during a dictation: loaded once it ends.
    pending: Option<String>,
    /// "No connection" was shown already (offline retries stay quiet).
    offline_shown: bool,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn main() {
    let mtm = MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let res = PathBuf::from(NSBundle::mainBundle().resourcePath().expect("bundle resources").to_string());
    let engine = engine::start(res.join("silero_vad.onnx"), |out| main_async(move || on_engine(out)));
    let local = models::local();
    hud::init(mtm);
    let mut a = App {
        phase: Phase::Idle,
        trigger_down: false,
        id: 0,
        mic: None,
        engine,
        tray: Tray::new(mtm, local.clone(), Tray::saved_trigger()),
        model: None,
        model_load_id: 0,
        downloading: None,
        pending: None,
        offline_shown: false,
    };
    let names: Vec<&str> = local.iter().map(String::as_str).collect();
    if let Some(i) = Tray::preferred(&names) {
        a.load(&local[i]);
    }
    hotkey::set_trigger(Tray::saved_trigger());
    APP.set(Some(a));
    fetch_catalog();
    login::register_once();

    eprintln!("tinyvox: accessibility {}", paste::ensure_accessibility());
    if hotkey::install(on_key) {
        eprintln!("tinyvox: keyboard tap installed");
    } else {
        // Keeps trying until the permission is granted: no restart needed.
        let block = RcBlock::new(|t: NonNull<NSTimer>| {
            if hotkey::install(on_key) {
                eprintln!("tinyvox: keyboard tap installed");
                unsafe { t.as_ref() }.invalidate();
            }
        });
        unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0, true, &block) };
    }
    app.run();
}

fn main_async(f: impl FnOnce() + Send + 'static) {
    DispatchQueue::main().exec_async(f);
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> R {
    APP.with_borrow_mut(|a| f(a.as_mut().expect("app not set up")))
}

fn on_key(key: Key) {
    with_app(|a| match a.phase.key_action(key, &mut a.trigger_down) {
        Some(KeyAction::Arm) => {
            let t0 = Instant::now();
            a.phase = Phase::Pending(t0);
            let when = DispatchTime::try_from(START_DELAY).unwrap();
            let _ = DispatchQueue::main().after(when, move || {
                with_app(|a| {
                    if a.phase == Phase::Pending(t0) {
                        a.start();
                    }
                })
            });
        }
        Some(KeyAction::Stop) => a.stop(),
        Some(KeyAction::Cancel) => a.cancel(),
        None => {}
    });
}

pub fn on_pick_key(t: Trigger) {
    with_app(|a| {
        a.cancel();
        if Tray::saved_trigger() != t {
            a.trigger_down = false;
        }
        hotkey::set_trigger(t);
        a.tray.set_trigger(t);
    });
}

pub fn on_pick_language(i: usize, exclusive: bool) {
    with_app(|a| a.tray.pick_language(i, exclusive));
}

pub fn on_pick_microphone(i: usize) {
    with_app(|a| a.tray.pick_microphone(i));
}

pub fn on_refresh_microphones() {
    // AppKit can request an update during menu setup or while another app callback is running.
    APP.with(|app| {
        if let Ok(mut app) = app.try_borrow_mut() && let Some(a) = app.as_mut() {
            a.tray.refresh_microphones();
        }
    });
}

fn on_input_ended(id: u64) {
    with_app(|a| {
        if a.id == id && a.phase == Phase::Holding {
            a.stop();
        }
    });
}

fn on_engine(out: Out) {
    with_app(|a| match out {
        Out::Live { id, stable, tail } if id == a.id && a.phase != Phase::Idle => hud::set_text(&stable, &tail),
        Out::Final { id, text } if id == a.id && a.phase != Phase::Idle => {
            a.close();
            hud::hide();
            if !text.is_empty() {
                paste::paste(&text);
            }
        }
        Out::Loaded { id, languages } if id == a.model_load_id => a.tray.set_languages(languages),
        Out::Failed { id, model, error } if id == a.model_load_id => {
            eprintln!("tinyvox: {}: {error}", model.display());
            let _ = std::fs::remove_file(&model);
            if let Some(name) = model.file_stem().and_then(|s| s.to_str()) {
                a.tray.set_local(name, false);
            }
            a.model = None;
            a.tray.set_model(None);
            hud::error("The model is damaged: download it again from the TinyVox menu");
        }
        _ => {}
    });
}

fn fetch_catalog() {
    models::fetch_catalog(|r| main_async(move || on_catalog(r)));
}

fn on_catalog(r: Result<Vec<Entry>, String>) {
    let catalog = match r {
        Ok(c) => c,
        Err(e) => {
            eprintln!("tinyvox: catalog: {e}");
            // With a model there is nothing to wait for: offline is fine. Without one, keep trying.
            let (no_model, warn) = with_app(|a| {
                let none = a.model.is_none();
                (none, none && !std::mem::replace(&mut a.offline_shown, true))
            });
            if warn {
                hud::error("No connection to GitHub: could not get the model list");
            }
            if no_model {
                let when = DispatchTime::try_from(CATALOG_RETRY).unwrap();
                let _ = DispatchQueue::main().after(when, fetch_catalog);
            }
            return;
        }
    };
    let first_run = with_app(|a| {
        a.tray.merge_catalog(catalog.clone());
        a.model.is_none() && a.downloading.is_none()
    });
    // Outside the app borrow: the dialog runs a nested event loop.
    if first_run && let Some(i) = pick_model(&catalog) {
        with_app(|a| a.download(catalog[i].clone()));
    }
}

/// First launch: which model to download. None: later (from the menu).
fn pick_model(catalog: &[Entry]) -> Option<usize> {
    let mtm = MainThreadMarker::new().unwrap();
    let alert = NSAlert::new(mtm);
    alert.setMessageText(ns_string!("Choose a speech model"));
    alert.setInformativeText(ns_string!(
        "The model downloads once from the TinyASR repository and then works offline. \
         You can switch it later in the TinyVox menu in the menu bar."
    ));
    let popup = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(320.0, 28.0)),
        false,
    );
    for e in catalog {
        popup.addItemWithTitle(&NSString::from_str(&format!("{} — {:.0} MB", tray::title(&e.name), e.size as f64 / 1e6)));
    }
    let names: Vec<&str> = catalog.iter().map(|e| e.name.as_str()).collect();
    popup.selectItemAtIndex(Tray::preferred(&names).unwrap_or(0) as isize);
    alert.setAccessoryView(Some(&popup));
    alert.addButtonWithTitle(ns_string!("Download"));
    alert.addButtonWithTitle(ns_string!("Later"));
    #[allow(deprecated)]
    NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    (alert.runModal() == NSAlertFirstButtonReturn).then(|| popup.indexOfSelectedItem() as usize)
}

pub fn on_pick_model(i: usize) {
    with_app(|a| {
        let m = &a.tray.models[i];
        if m.local {
            let name = m.name.clone();
            if a.model.as_deref() != Some(name.as_str()) {
                a.cancel();
                a.load(&name);
            }
        } else if a.downloading.is_none()
            && let Some(e) = m.entry.clone()
        {
            a.download(e);
        }
    });
}

impl App {
    fn load(&mut self, name: &str) {
        self.model = Some(name.to_string());
        self.tray.set_model(Some(name));
        self.model_load_id += 1;
        let _ = self.engine.send(Cmd::Load { id: self.model_load_id, model: models::path(name) });
    }

    fn download(&mut self, e: Entry) {
        let name = e.name.clone();
        let title = tray::title(&name);
        self.downloading = Some(name.clone());
        self.tray.set_downloading(Some(&name));
        if self.phase == Phase::Idle {
            hud::progress(&title, 0.0);
        }
        let done_name = name.clone();
        models::download(
            e,
            move |f| {
                let title = title.clone();
                main_async(move || with_app(|a| if a.phase == Phase::Idle { hud::progress(&title, f) }));
            },
            move |r| main_async(move || on_downloaded(done_name, r)),
        );
    }

    fn start(&mut self) {
        self.phase = Phase::Idle;
        if self.model.is_none() {
            let msg = match &self.downloading {
                Some(_) => "The model is still downloading",
                None => "Choose a model in the TinyVox menu first",
            };
            hud::error(msg);
            return;
        }
        self.id += 1;
        let _ = self.engine.send(Cmd::Start { id: self.id, language: self.tray.language() });
        let id = self.id;
        let on_ended = move || main_async(move || on_input_ended(id));
        match audio::Mic::start(self.tray.microphone(), self.engine.clone(), on_ended) {
            Ok(mic) => {
                self.mic = Some(mic);
                self.phase = Phase::Holding;
                hotkey::set_dictating(true);
                hud::show(Mode::Rec);
                self.tray.set_recording(true);
            }
            Err(e) => {
                eprintln!("tinyvox: {e}");
                let _ = self.engine.send(Cmd::Cancel);
                hud::error(&e);
            }
        }
    }

    fn stop(&mut self) {
        self.mic = None;
        let _ = self.engine.send(Cmd::Stop);
        self.phase = Phase::Finishing;
        hotkey::set_dictating(false);
        hud::set_mode(Mode::Busy);
        self.tray.set_recording(false);
    }

    fn cancel(&mut self) {
        match self.phase {
            Phase::Idle => return,
            Phase::Pending(_) => {
                self.close();
                return;
            }
            _ => {}
        }
        let _ = self.engine.send(Cmd::Cancel);
        self.close();
        hud::hide();
    }

    /// Back to idle: microphone off, Esc back to the apps.
    fn close(&mut self) {
        self.mic = None;
        self.phase = Phase::Idle;
        hotkey::set_dictating(false);
        self.tray.set_recording(false);
        if let Some(name) = self.pending.take() {
            self.load(&name);
        }
    }
}

fn on_downloaded(name: String, r: Result<(), String>) {
    with_app(|a| {
        a.downloading = None;
        a.tray.set_downloading(None);
        match r {
            Ok(()) => {
                a.tray.set_local(&name, true);
                if a.phase == Phase::Idle {
                    a.load(&name);
                    hud::hint(&format!("Hold {} and speak", Tray::saved_trigger().name()));
                } else {
                    a.pending = Some(name);
                }
            }
            Err(e) => {
                eprintln!("tinyvox: download {name}: {e}");
                if a.phase == Phase::Idle {
                    hud::error(&e);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{Instant, Key, KeyAction, Phase};

    #[test]
    fn press_arms_and_release_before_start_disarms() {
        let mut held = false;
        assert_eq!(Phase::Idle.key_action(Key::Down, &mut held), Some(KeyAction::Arm));
        assert_eq!(Phase::Pending(Instant::now()).key_action(Key::Up, &mut held), Some(KeyAction::Cancel));
        assert_eq!(Phase::Idle.key_action(Key::Up, &mut held), None);
    }

    #[test]
    fn release_during_recording_always_finishes() {
        let mut held = true;
        assert_eq!(Phase::Holding.key_action(Key::Down, &mut held), None);
        assert_eq!(Phase::Holding.key_action(Key::Up, &mut held), Some(KeyAction::Stop));
    }

    #[test]
    fn escape_and_other_keys_cancel() {
        for phase in [Phase::Pending(Instant::now()), Phase::Holding] {
            let mut held = true;
            assert_eq!(phase.key_action(Key::Esc, &mut held), Some(KeyAction::Cancel));
            assert_eq!(phase.key_action(Key::Other, &mut held), Some(KeyAction::Cancel));
        }
    }

    #[test]
    fn key_events_do_not_interrupt_the_final_pass() {
        let mut held = true;
        for key in [Key::Down, Key::Up, Key::Esc, Key::Other] {
            assert_eq!(Phase::Finishing.key_action(key, &mut held), None);
        }
    }

    #[test]
    fn ending_a_recording_while_held_requires_release_before_rearming() {
        let mut held = true;
        assert_eq!(Phase::Finishing.key_action(Key::Down, &mut held), None);
        assert_eq!(Phase::Idle.key_action(Key::Down, &mut held), None);
        assert_eq!(Phase::Idle.key_action(Key::Up, &mut held), None);
        assert_eq!(Phase::Idle.key_action(Key::Down, &mut held), Some(KeyAction::Arm));
    }
}
