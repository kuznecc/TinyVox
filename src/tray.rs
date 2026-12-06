//! Menu bar icon and its menu: trigger key, speech model, preferred language, about and quit.
//! The choices persist in NSUserDefaults.

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSAlertSecondButtonReturn, NSApplication, NSControlStateValueOff, NSControlStateValueOn, NSImage,
    NSWorkspace, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem,
};
use objc2_foundation::{MainThreadMarker, NSString, NSURL, NSUserDefaults, ns_string};

use crate::hotkey::Trigger;
use crate::models::Entry;

/// A model the menu offers: downloaded (`local`) or in the repository catalog (`entry`), or both.
pub struct Model {
    pub name: String,
    pub local: bool,
    pub entry: Option<Entry>,
}

pub struct Tray {
    item: Retained<NSStatusItem>,
    hint: Retained<NSMenuItem>,
    key_menu: Retained<NSMenu>,
    model_menu: Retained<NSMenu>,
    language_menu: Retained<NSMenu>,
    target: Retained<Target>,
    pub models: Vec<Model>,
    current: Option<String>,
    downloading: Option<String>,
    languages: Vec<String>,
    preferred_language: Option<String>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct Target;

    impl Target {
        #[unsafe(method(pickModel:))]
        fn pick_model(&self, item: &NSMenuItem) {
            crate::on_pick_model(item.tag() as usize);
        }

        #[unsafe(method(pickLanguage:))]
        fn pick_language(&self, item: &NSMenuItem) {
            crate::on_pick_language(item.tag() as usize);
        }

        #[unsafe(method(pickKey:))]
        fn pick_key(&self, item: &NSMenuItem) {
            crate::on_pick_key(Trigger::ALL[item.tag() as usize]);
        }

        #[unsafe(method(about:))]
        fn about(&self, _item: &NSMenuItem) {
            about();
        }
    }
);

impl Tray {
    /// `local`: names of the downloaded models.
    pub fn new(mtm: MainThreadMarker, local: Vec<String>, trigger: Trigger) -> Tray {
        let target: Retained<Target> = unsafe { msg_send![Target::alloc(mtm), init] };
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(-1.0);
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        let hint = label(mtm, "");
        menu.addItem(&hint);
        menu.addItem(&label(mtm, "Esc: cancel"));
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let key_menu = NSMenu::new(mtm);
        key_menu.setAutoenablesItems(false);
        for (i, t) in Trigger::ALL.iter().enumerate() {
            key_menu.addItem(&choice(mtm, t.title(), i, sel!(pickKey:), &target));
        }
        menu.addItem(&submenu(mtm, "Key", &key_menu));
        let model_menu = NSMenu::new(mtm);
        model_menu.setAutoenablesItems(false);
        menu.addItem(&submenu(mtm, "Model", &model_menu));
        let language_menu = NSMenu::new(mtm);
        language_menu.setAutoenablesItems(false);
        menu.addItem(&submenu(mtm, "Preferred language", &language_menu));
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        menu.addItem(&choice(mtm, "About TinyVox", 0, sel!(about:), &target));
        let quit = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                ns_string!("Quit TinyVox"),
                Some(sel!(terminate:)),
                ns_string!("q"),
            )
        };
        menu.addItem(&quit);
        item.setMenu(Some(&menu));

        let models = local.into_iter().map(|name| Model { name, local: true, entry: None }).collect();
        let tray = Tray {
            item, hint, key_menu, model_menu, language_menu, target, models,
            current: None, downloading: None, languages: Vec::new(), preferred_language: None,
        };
        tray.set_recording(false);
        tray.set_trigger(trigger);
        tray.rebuild();
        tray.rebuild_languages();
        tray
    }

    /// The saved trigger key, else right Option.
    pub fn saved_trigger() -> Trigger {
        defaults()
            .stringForKey(ns_string!("hotkey"))
            .and_then(|s| Trigger::from_id(&s.to_string()))
            .unwrap_or(Trigger::RightOption)
    }

    pub fn set_trigger(&self, t: Trigger) {
        save("hotkey", t.id());
        self.hint.setTitle(&NSString::from_str(&format!("Hold {} and speak", t.name())));
        for (i, item) in self.key_menu.itemArray().iter().enumerate() {
            item.setState(if Trigger::ALL[i] == t { NSControlStateValueOn } else { NSControlStateValueOff });
        }
    }

    /// Adds the repository's models to the menu.
    pub fn merge_catalog(&mut self, catalog: Vec<Entry>) {
        for e in catalog {
            match self.models.iter_mut().find(|m| m.name == e.name) {
                Some(m) => m.entry = Some(e),
                None => self.models.push(Model { name: e.name.clone(), local: false, entry: Some(e) }),
            }
        }
        self.models.sort_by(|a, b| a.name.cmp(&b.name));
        self.rebuild();
    }

    pub fn set_local(&mut self, name: &str, local: bool) {
        if let Some(m) = self.models.iter_mut().find(|m| m.name == name) {
            m.local = local;
        }
        self.models.retain(|m| m.local || m.entry.is_some());
        self.rebuild();
    }

    pub fn set_downloading(&mut self, name: Option<&str>) {
        self.downloading = name.map(String::from);
        self.rebuild();
    }

    pub fn set_model(&mut self, name: Option<&str>) {
        self.current = name.map(String::from);
        self.languages.clear();
        self.preferred_language = name.and_then(|n| {
            save("model", n);
            defaults().stringForKey(&NSString::from_str(&language_key(n))).map(|s| s.to_string())
        });
        self.rebuild();
        self.rebuild_languages();
    }

    pub fn set_languages(&mut self, languages: Vec<String>) {
        self.preferred_language = self.preferred_language.take().filter(|c| languages.contains(c));
        self.languages = languages;
        self.rebuild_languages();
    }

    pub fn preferred_language(&self) -> Option<&str> {
        self.preferred_language.as_deref()
    }

    pub fn pick_language(&mut self, i: usize) {
        let Some(model) = self.current.as_deref().filter(|_| !self.languages.is_empty()) else { return };
        let key = language_key(model);
        self.preferred_language = if i == 0 {
            defaults().removeObjectForKey(&NSString::from_str(&key));
            None
        } else {
            let Some(code) = self.languages.get(i - 1) else { return };
            save(&key, code);
            Some(code.clone())
        };
        self.rebuild_languages();
    }

    fn rebuild_languages(&self) {
        let mtm = MainThreadMarker::new().unwrap();
        let menu = &self.language_menu;
        menu.removeAllItems();
        if self.languages.is_empty() {
            let message = if self.current.is_some() { "Loading model…" } else { "Choose a model first" };
            menu.addItem(&label(mtm, message));
            return;
        }

        let none = choice(mtm, "None", 0, sel!(pickLanguage:), &self.target);
        if self.preferred_language.is_none() {
            none.setState(NSControlStateValueOn);
        }
        menu.addItem(&none);
        for (i, code) in self.languages.iter().enumerate() {
            let item = choice(mtm, &language_title(code), i + 1, sel!(pickLanguage:), &self.target);
            if self.preferred_language.as_ref() == Some(code) {
                item.setState(NSControlStateValueOn);
            }
            menu.addItem(&item);
        }
    }

    /// Among `names`: the saved model, else the first.
    pub fn preferred(names: &[&str]) -> Option<usize> {
        let saved = defaults().stringForKey(ns_string!("model")).map(|s| s.to_string());
        names
            .iter()
            .position(|n| Some(*n) == saved.as_deref())
            .or((!names.is_empty()).then_some(0))
    }

    /// Downloaded models first (the current one checked), then the ones to download, with their size.
    fn rebuild(&self) {
        let mtm = MainThreadMarker::new().unwrap();
        let menu = &self.model_menu;
        menu.removeAllItems();
        for (i, m) in self.models.iter().enumerate().filter(|(_, m)| m.local) {
            let item = choice(mtm, &title(&m.name), i, sel!(pickModel:), &self.target);
            if self.current.as_deref() == Some(m.name.as_str()) {
                item.setState(NSControlStateValueOn);
            }
            menu.addItem(&item);
        }
        let remote: Vec<_> = self.models.iter().enumerate().filter(|(_, m)| !m.local).collect();
        if !remote.is_empty() {
            if menu.numberOfItems() > 0 {
                menu.addItem(&NSMenuItem::separatorItem(mtm));
            }
            menu.addItem(&label(mtm, "Download from TinyASR"));
            for (i, m) in remote {
                let size = m.entry.as_ref().map_or(0, |e| e.size) as f64 / 1e6;
                let note = if self.downloading.as_deref() == Some(m.name.as_str()) {
                    "downloading…".to_string()
                } else {
                    format!("{size:.0} MB")
                };
                menu.addItem(&choice(mtm, &format!("{} — {note}", title(&m.name)), i, sel!(pickModel:), &self.target));
            }
        }
        if menu.numberOfItems() == 0 {
            menu.addItem(&label(mtm, "Loading the model list…"));
        }
    }

    pub fn set_recording(&self, recording: bool) {
        let mtm = MainThreadMarker::new().unwrap();
        let name = if recording { "waveform.circle.fill" } else { "waveform" };
        let img = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), Some(ns_string!("TinyVox")));
        if let (Some(button), Some(img)) = (self.item.button(mtm), img) {
            img.setTemplate(true);
            button.setImage(Some(&img));
        }
    }
}

/// Version, licence and credits (GPL-3.0 asks interactive programs to show them), with a link to the source.
fn about() {
    let mtm = MainThreadMarker::new().unwrap();
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(&format!("TinyVox {}", env!("CARGO_PKG_VERSION"))));
    alert.setInformativeText(&NSString::from_str(
        "Offline dictation for macOS: speech is recognized right on this Mac and never leaves it.\n\n\
         © 2026 Eugene Surkov. Free software under the GNU GPL 3.0 or later, with absolutely no warranty.\n\n\
         Recognition: TinyASR by dkaraush (GPL-3.0). Models trained on YODAS (ESPnet, CC BY 3.0). \
         Voice activity detection: Silero VAD (MIT).",
    ));
    alert.addButtonWithTitle(ns_string!("Close"));
    alert.addButtonWithTitle(ns_string!("Source Code"));
    #[allow(deprecated)]
    NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    if alert.runModal() == NSAlertSecondButtonReturn
        && let Some(url) = NSURL::URLWithString(&NSString::from_str(env!("CARGO_PKG_REPOSITORY")))
    {
        NSWorkspace::sharedWorkspace().openURL(&url);
    }
}

/// "en-ru-uk" -> "English · Russian · Ukrainian".
pub fn title(name: &str) -> String {
    name.split('-').map(lang_name).collect::<Vec<_>>().join(" · ")
}

fn language_title(code: &str) -> String {
    match code.split_once(['-', '_']) {
        Some((base, variant)) => format!("{} ({variant})", lang_name(base)),
        None => lang_name(code).to_owned(),
    }
}

fn language_key(model: &str) -> String {
    format!("preferred-language.{model}")
}

fn defaults() -> Retained<NSUserDefaults> {
    NSUserDefaults::standardUserDefaults()
}

fn save(key: &str, value: &str) {
    let v = NSString::from_str(value);
    unsafe { defaults().setObject_forKey(Some(&*v as &AnyObject), &NSString::from_str(key)) };
}

fn label(mtm: MainThreadMarker, title: &str) -> Retained<NSMenuItem> {
    let item = NSMenuItem::new(mtm);
    item.setTitle(&NSString::from_str(title));
    item.setEnabled(false);
    item
}

fn choice(mtm: MainThreadMarker, title: &str, tag: usize, action: objc2::runtime::Sel, target: &Target) -> Retained<NSMenuItem> {
    let item = NSMenuItem::new(mtm);
    item.setTitle(&NSString::from_str(title));
    item.setTag(tag as isize);
    unsafe {
        item.setAction(Some(action));
        item.setTarget(Some(target));
    }
    item
}

fn submenu(mtm: MainThreadMarker, title: &str, menu: &NSMenu) -> Retained<NSMenuItem> {
    let item = NSMenuItem::new(mtm);
    item.setTitle(&NSString::from_str(title));
    item.setSubmenu(Some(menu));
    item
}

fn lang_name(code: &str) -> &str {
    match code {
        "en" => "English",
        "ru" => "Russian",
        "uk" => "Ukrainian",
        "es" => "Spanish",
        "it" => "Italian",
        "pt" => "Portuguese",
        "fa" => "Persian",
        "km" => "Khmer",
        "ar" => "Arabic",
        "fr" => "French",
        "de" => "German",
        "hi" => "Hindi",
        "mr" => "Marathi",
        "ur" => "Urdu",
        "id" => "Indonesian",
        "ms" => "Malay",
        "tr" => "Turkish",
        "az" => "Azerbaijani",
        "uz" => "Uzbek",
        "zh" => "Chinese",
        other => other,
    }
}
