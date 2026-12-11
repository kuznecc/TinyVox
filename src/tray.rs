//! Menu bar icon and its menu: trigger key, microphone, speech model, language settings, about, restart and quit.
//! The choices persist in NSUserDefaults.

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSAlertSecondButtonReturn, NSApplication, NSColor, NSControlStateValueOff, NSControlStateValueOn,
    NSFont, NSFontAttributeName, NSFontDescriptorSymbolicTraits, NSForegroundColorAttributeName, NSImage,
    NSMenu, NSMenuDelegate, NSMenuItem, NSStatusBar, NSStatusItem, NSWorkspace,
};
use objc2_foundation::{MainThreadMarker, NSAttributedString, NSDictionary, NSString, NSURL, NSUserDefaults, ns_string};

use crate::audio::{self, Input};
use crate::engine::LanguageMode;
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
    microphone_menu: Retained<NSMenu>,
    microphones: Vec<Input>,
    microphone: Option<Input>,
    model_menu: Retained<NSMenu>,
    preferred_language_item: Retained<NSMenuItem>,
    exclusive_language_item: Retained<NSMenuItem>,
    target: Retained<Target>,
    pub models: Vec<Model>,
    current: Option<String>,
    downloading: Option<String>,
    languages: Vec<String>,
    language: LanguageMode,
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
            crate::on_pick_language(item.tag() as usize, false);
        }

        #[unsafe(method(pickExclusiveLanguage:))]
        fn pick_exclusive_language(&self, item: &NSMenuItem) {
            crate::on_pick_language(item.tag() as usize, true);
        }

        #[unsafe(method(pickKey:))]
        fn pick_key(&self, item: &NSMenuItem) {
            crate::on_pick_key(Trigger::ALL[item.tag() as usize]);
        }

        #[unsafe(method(pickMicrophone:))]
        fn pick_microphone(&self, item: &NSMenuItem) {
            crate::on_pick_microphone(item.tag() as usize);
        }

        #[unsafe(method(restart:))]
        fn restart(&self, _item: &NSMenuItem) {
            let mtm = self.mtm();
            match std::env::current_exe().and_then(|exe| std::process::Command::new(exe).spawn()) {
                Ok(_) => NSApplication::sharedApplication(mtm).terminate(None),
                Err(error) => {
                    let alert = NSAlert::new(mtm);
                    alert.setMessageText(ns_string!("Could not restart TinyVox"));
                    alert.setInformativeText(&NSString::from_str(&error.to_string()));
                    alert.runModal();
                }
            }
        }

        #[unsafe(method(about:))]
        fn about(&self, _item: &NSMenuItem) {
            about();
        }
    }

    unsafe impl NSObjectProtocol for Target {}

    unsafe impl NSMenuDelegate for Target {
        #[allow(non_snake_case)]
        #[unsafe(method(menuNeedsUpdate:))]
        fn menuNeedsUpdate(&self, _menu: &NSMenu) {
            crate::on_refresh_microphones();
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
        let microphone_menu = NSMenu::new(mtm);
        microphone_menu.setAutoenablesItems(false);
        menu.addItem(&submenu(mtm, "Microphone", &microphone_menu));
        let model_menu = NSMenu::new(mtm);
        model_menu.setAutoenablesItems(false);
        menu.addItem(&submenu(mtm, "Model", &model_menu));
        let preferred_language_menu = NSMenu::new(mtm);
        preferred_language_menu.setAutoenablesItems(false);
        let preferred_language_item = submenu(mtm, "Preferred language", &preferred_language_menu);
        menu.addItem(&preferred_language_item);
        let exclusive_language_menu = NSMenu::new(mtm);
        exclusive_language_menu.setAutoenablesItems(false);
        let exclusive_language_item = submenu(mtm, "Exclusive Language", &exclusive_language_menu);
        menu.addItem(&exclusive_language_item);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        menu.addItem(&choice(mtm, "About TinyVox", 0, sel!(about:), &target));
        menu.addItem(&choice(mtm, "Restart", 0, sel!(restart:), &target));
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
        let mut tray = Tray {
            item, hint, key_menu, microphone_menu, model_menu, preferred_language_item, exclusive_language_item, target, models,
            microphones: Vec::new(), microphone: saved_microphone(),
            current: None, downloading: None, languages: Vec::new(), language: LanguageMode::Auto,
        };
        tray.set_recording(false);
        tray.set_trigger(trigger);
        tray.refresh_microphones();
        tray.microphone_menu.setDelegate(Some(ProtocolObject::from_ref(&*tray.target)));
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

    pub fn microphone(&self) -> Option<&cpal::DeviceId> {
        self.microphone.as_ref().map(|input| &input.id)
    }

    pub fn pick_microphone(&mut self, i: usize) {
        self.microphone = if i == 0 {
            defaults().removeObjectForKey(ns_string!("microphone"));
            None
        } else {
            let Some(input) = self.microphones.get(i - 1) else { return };
            let preference = serde_json::json!([input.id.to_string(), input.name]);
            save("microphone", &preference.to_string());
            Some(input.clone())
        };
    }

    pub fn refresh_microphones(&mut self) {
        match audio::inputs() {
            Ok(inputs) => self.microphones = inputs,
            Err(e) => eprintln!("tinyvox: could not list microphones: {e}"),
        }
        let mtm = MainThreadMarker::new().unwrap();
        let menu = &self.microphone_menu;
        let selected = self.microphone();
        let missing = missing_microphone(self.microphone.as_ref(), &self.microphones);
        menu.removeAllItems();

        let system_title = if missing.is_some() { "System (fallback)" } else { "System" };
        let system = choice(mtm, system_title, 0, sel!(pickMicrophone:), &self.target);
        if missing.is_some() {
            style_title(&system, NSFontDescriptorSymbolicTraits::TraitBold, None);
        } else if selected.is_none() {
            system.setState(NSControlStateValueOn);
        }
        menu.addItem(&system);
        for (i, input) in self.microphones.iter().enumerate() {
            let item = choice(mtm, &input.name, i + 1, sel!(pickMicrophone:), &self.target);
            if Some(&input.id) == selected {
                item.setState(NSControlStateValueOn);
            }
            menu.addItem(&item);
        }
        if let Some(input) = missing {
            let item = label(mtm, &input.name);
            item.setState(NSControlStateValueOn);
            style_title(&item, NSFontDescriptorSymbolicTraits::TraitItalic, Some(&NSColor::disabledControlTextColor()));
            menu.addItem(&item);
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
        self.language = name.map_or(LanguageMode::Auto, |model| {
            save("model", model);
            let saved = |exclusive| defaults().stringForKey(&NSString::from_str(&language_key(model, exclusive)));
            if let Some(code) = saved(true) {
                LanguageMode::Exclusive(code.to_string())
            } else if let Some(code) = saved(false) {
                LanguageMode::Preferred(code.to_string())
            } else {
                LanguageMode::Auto
            }
        });
        self.rebuild();
        self.rebuild_languages();
    }

    pub fn set_languages(&mut self, languages: Vec<String>) {
        if let LanguageMode::Preferred(code) | LanguageMode::Exclusive(code) = &self.language
            && !languages.contains(code)
        {
            self.language = LanguageMode::Auto;
        }
        self.languages = languages;
        self.rebuild_languages();
    }

    pub fn language(&self) -> LanguageMode {
        self.language.clone()
    }

    pub fn pick_language(&mut self, i: usize, exclusive: bool) {
        let Some(model) = self.current.as_deref().filter(|_| !self.languages.is_empty()) else { return };
        self.language = if i == 0 && !exclusive {
            LanguageMode::Auto
        } else {
            let Some(code) = i.checked_sub(1).and_then(|i| self.languages.get(i)) else { return };
            if exclusive { LanguageMode::Exclusive(code.clone()) } else { LanguageMode::Preferred(code.clone()) }
        };
        for exclusive in [false, true] {
            let key = language_key(model, exclusive);
            if let Some(code) = selected_language(&self.language, exclusive) {
                save(&key, code);
            } else {
                defaults().removeObjectForKey(&NSString::from_str(&key));
            }
        }
        self.rebuild_languages();
    }

    fn rebuild_languages(&self) {
        let mtm = MainThreadMarker::new().unwrap();
        for (exclusive, parent, action) in [
            (false, &self.preferred_language_item, sel!(pickLanguage:)),
            (true, &self.exclusive_language_item, sel!(pickExclusiveLanguage:)),
        ] {
            let selected = selected_language(&self.language, exclusive);
            let none_selected = !exclusive && matches!(self.language, LanguageMode::Auto);
            if !self.languages.is_empty() && (selected.is_some() || none_selected) {
                style_title(parent, NSFontDescriptorSymbolicTraits::TraitBold, None);
            } else {
                parent.setAttributedTitle(None);
            }
            let menu = parent.submenu().unwrap();
            menu.removeAllItems();
            if self.languages.is_empty() {
                let message = if self.current.is_some() { "Loading model…" } else { "Choose a model first" };
                menu.addItem(&label(mtm, message));
                continue;
            }
            if !exclusive {
                let none = choice(mtm, "None", 0, action, &self.target);
                if none_selected {
                    none.setState(NSControlStateValueOn);
                }
                menu.addItem(&none);
            }
            for (i, code) in self.languages.iter().enumerate() {
                let item = choice(mtm, &language_title(code), i + 1, action, &self.target);
                if selected == Some(code.as_str()) {
                    item.setState(NSControlStateValueOn);
                }
                menu.addItem(&item);
            }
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

fn language_key(model: &str, exclusive: bool) -> String {
    let mode = if exclusive { "exclusive" } else { "preferred" };
    format!("{mode}-language.{model}")
}

fn selected_language(mode: &LanguageMode, exclusive: bool) -> Option<&str> {
    match (mode, exclusive) {
        (LanguageMode::Preferred(code), false) | (LanguageMode::Exclusive(code), true) => Some(code),
        _ => None,
    }
}

fn defaults() -> Retained<NSUserDefaults> {
    NSUserDefaults::standardUserDefaults()
}

fn save(key: &str, value: &str) {
    let v = NSString::from_str(value);
    unsafe { defaults().setObject_forKey(Some(&*v as &AnyObject), &NSString::from_str(key)) };
}

fn saved_microphone() -> Option<Input> {
    let saved = defaults().stringForKey(ns_string!("microphone"))?;
    let [id, name]: [String; 2] = serde_json::from_str(&saved.to_string()).ok()?;
    Some(Input { id: id.parse().ok()?, name })
}

fn missing_microphone<'a>(selected: Option<&'a Input>, available: &[Input]) -> Option<&'a Input> {
    selected.filter(|input| !available.iter().any(|other| other.id == input.id))
}

#[cfg(test)]
mod tests {
    use super::{Input, LanguageMode, missing_microphone, selected_language};

    #[test]
    fn language_is_selected_in_only_one_menu() {
        for (mode, preferred, exclusive) in [
            (LanguageMode::Preferred("uk".into()), Some("uk"), None),
            (LanguageMode::Exclusive("en".into()), None, Some("en")),
            (LanguageMode::Auto, None, None),
        ] {
            assert_eq!(selected_language(&mode, false), preferred);
            assert_eq!(selected_language(&mode, true), exclusive);
        }
    }

    fn microphone(uid: &str, name: &str) -> Input {
        Input { id: format!("coreaudio:{uid}").parse().unwrap(), name: name.to_owned() }
    }

    #[test]
    fn fallback_keeps_only_the_saved_microphone_when_it_disappears() {
        let selected = microphone("selected", "USB Microphone");
        let other = microphone("other", "USB Microphone");
        assert!(missing_microphone(None, &[]).is_none());
        assert_eq!(missing_microphone(Some(&selected), &[other]).map(|input| &input.id), Some(&selected.id));

        let reconnected = microphone("selected", "Renamed Microphone");
        assert!(missing_microphone(Some(&selected), &[reconnected]).is_none());
    }
}

fn style_title(item: &NSMenuItem, traits: NSFontDescriptorSymbolicTraits, color: Option<&NSColor>) {
    let base = NSFont::menuFontOfSize(0.0);
    let desc = base.fontDescriptor().fontDescriptorWithSymbolicTraits(traits);
    let font = NSFont::fontWithDescriptor_size(&desc, base.pointSize()).unwrap_or(base);
    // AppKit expects NSFont and NSColor objects for these attribute keys.
    let attrs = match color {
        Some(color) => NSDictionary::from_slices(
            &[unsafe { NSFontAttributeName }, unsafe { NSForegroundColorAttributeName }],
            &[&*font as &AnyObject, color],
        ),
        None => NSDictionary::from_slices(&[unsafe { NSFontAttributeName }], &[&*font as &AnyObject]),
    };
    let title = unsafe {
        NSAttributedString::initWithString_attributes(NSAttributedString::alloc(), &item.title(), Some(&attrs))
    };
    item.setAttributedTitle(Some(&title));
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
