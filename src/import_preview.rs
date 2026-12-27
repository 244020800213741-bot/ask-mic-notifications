//! A file with settings, from the moment it is read until the person says yes. The page gets a summary
//! of what would change, and nothing changes before that answer: whoever made the file could have
//! chosen where searches go, which protections are off, and scripts for the person's sites.

use serde_json::{Value, json};

use crate::config::Config;
use crate::navigation::{redact_url_for_log, without_credentials};
use crate::userscripts::UserScriptRule;
use crate::{customization, migration, tabs};

/// Settings that protect while they are on, by their names in the file. The page has a switch for each.
const PROTECTIONS: [&str; 23] = [
    "privacy.resistFingerprinting",
    "privacy.blockWebgl",
    "privacy.blockWebgpu",
    "privacy.webrtcIpProtection",
    "privacy.webrtcRelayOnly",
    "privacy.blockHardwareSensors",
    "privacy.blockBeaconPing",
    "privacy.clipboardPermissionsGuard",
    "privacy.httpsOnly",
    "privacy.stripTrackingParams",
    "privacy.strictReferrer",
    "privacy.globalPrivacyControl",
    "privacy.doNotTrack",
    "privacy.blockThirdPartyCookies",
    "privacy.smartScreen",
    "adblock.enabled",
    "adblock.blockAds",
    "adblock.blockTrackers",
    "adblock.blockAnnoyances",
    "adblock.cosmeticHiding",
    "adblock.autoUpdateLists",
    "updates.autoCheck",
    "updates.autoInstall",
];

/// What a file brings.
#[derive(Debug, PartialEq)]
pub struct Import {
    /// The settings as they would be.
    pub config: Config,
    pub picture: Option<String>,
    pub scripts: Vec<UserScriptRule>,
}

/// Reads a file. `whole` takes everything of a backup; otherwise only the customization in it, which a
/// file of its own can hold too. `None` when there are no settings in it.
pub fn read(text: &str, now: &Config, whole: bool) -> Option<Import> {
    if whole && let Ok((mut config, scripts)) = migration::import_portable_json(text) {
        // What belongs to this computer, and not to the choices of the person.
        config.start_with_os = now.start_with_os;
        config.onboarding_completed = now.onboarding_completed;
        config.adblock.last_updated = now.adblock.last_updated;
        config.adblock.lists_etag.clone_from(&now.adblock.lists_etag);
        let chosen = std::mem::replace(&mut config.updates, now.updates.clone());
        config.updates.auto_check = chosen.auto_check;
        config.updates.auto_install = chosen.auto_install;
        config.updates.channel = chosen.channel;
        config.updates.channel_chosen = chosen.channel_chosen;
        return Some(Import { config, picture: None, scripts: scripts_of(scripts) });
    }
    let found = customization::read(text, now)?;
    Some(Import { config: found.config, picture: found.picture, scripts: Vec::new() })
}

fn scripts_of(list: Value) -> Vec<UserScriptRule> {
    let Value::Array(list) = list else { return Vec::new() };
    list.into_iter().filter_map(|rule| serde_json::from_value(rule).ok()).collect()
}

/// The scripts of now and the ones of a file after them. Those are always off: the person turns each one
/// on after a look at it. One that is here already is not doubled.
pub fn with_imported(now: &[UserScriptRule], imported: Vec<UserScriptRule>) -> Vec<UserScriptRule> {
    let mut all = now.to_vec();
    for rule in imported {
        if !all.iter().any(|known| is_same(known, &rule)) {
            all.push(UserScriptRule { id: String::new(), enabled: false, ..rule });
        }
    }
    all
}

fn is_same(a: &UserScriptRule, b: &UserScriptRule) -> bool {
    a.pattern.trim() == b.pattern.trim() && a.css == b.css && a.js == b.js
}

/// What the person sees before anything changes.
pub fn summary(now: &Config, scripts: &[UserScriptRule], import: &Import) -> Value {
    let (old, new) = (json!(now), json!(import.config));
    let changes = |parts: &[&str]| parts.iter().map(|part| differences(&old[part], &new[part])).sum::<usize>();
    let mut notes = Vec::new();
    let mut note = |what: &str, from: String, to: String| {
        notes.push(json!({ "what": what, "from": from, "to": to }));
    };

    let engine = |c: &Config| {
        let name = c.search.engine_name().into_owned();
        let host = crate::navigation::host_of(&c.search.custom_url).filter(|host| *host != name);
        host.map_or(name.clone(), |host| format!("{name} ({host})"))
    };
    if (now.search.engine, &now.search.custom_url) != (import.config.search.engine, &import.config.search.custom_url) {
        note("search", engine(now), engine(&import.config));
    }
    let keywords = |c: &Config| {
        let named = |e: &crate::config::KeywordEngine| format!("{} ({})", e.keyword, address(&e.url));
        c.search.engines.iter().filter(|e| !e.keyword.is_empty()).map(named).collect::<Vec<_>>().join(", ")
    };
    if keywords(now) != keywords(&import.config) {
        note("keywords", keywords(now), keywords(&import.config));
    }
    if now.downloads.folder != import.config.downloads.folder {
        note("downloads", now.downloads.folder.clone(), import.config.downloads.folder.clone());
    }
    let start = |c: &Config| match c.startup_behavior {
        crate::config::StartupBehavior::Pages => c.startup_pages.iter().map(|p| address(p)).collect::<Vec<_>>().join(", "),
        _ => String::new(),
    };
    if start(now) != start(&import.config) {
        note("startup", start(now), start(&import.config));
    }
    if now.home_page != import.config.home_page {
        note("home", address(&now.home_page), address(&import.config.home_page));
    }
    let new_tab = |c: &Config| c.new_tab.address().map(address).unwrap_or_default();
    if new_tab(now) != new_tab(&import.config) {
        note("newTab", new_tab(now), new_tab(&import.config));
    }
    if now.adblock.custom_rules.trim() != import.config.adblock.custom_rules.trim() {
        let lines = |c: &Config| c.adblock.custom_rules.lines().filter(|l| !l.trim().is_empty()).count().to_string();
        note("rules", lines(now), lines(&import.config));
    }
    let exceptions = |c: &Config| {
        let mut sites: Vec<&str> =
            c.privacy.paused_sites.iter().chain(c.privacy.site_exceptions.keys()).map(String::as_str).collect();
        sites.sort_unstable();
        sites.dedup();
        sites.join(", ")
    };
    if exceptions(now) != exceptions(&import.config) {
        note("exceptions", exceptions(now), exceptions(&import.config));
    }

    let at = |all: &Value, path: &str| path.split('.').fold(all.clone(), |value, name| value[name].clone());
    let mut weaker: Vec<&str> =
        PROTECTIONS.into_iter().filter(|path| at(&old, path) == true && at(&new, path) == false).collect();
    if (import.config.adblock.tier as u8) < now.adblock.tier as u8 {
        weaker.push("adblock.tier");
    }

    let rules: Vec<Value> = import
        .scripts
        .iter()
        .take(crate::userscripts::MAX_RULES)
        .map(|rule| {
            json!({
                "name": tabs::cut(rule.name.trim(), 80),
                "pattern": tabs::cut(rule.pattern.trim(), 200),
                "js": !rule.js.trim().is_empty(),
                "css": !rule.css.trim().is_empty(),
                "here": scripts.iter().any(|known| is_same(known, rule)),
            })
        })
        .collect();
    json!({
        "look": changes(&["appearance", "defaultZoom", "newTab", "quickLinks"]) + usize::from(import.picture.is_some()),
        "use": changes(&["tabs", "shortcuts", "language", "performance", "autofill", "downloads", "startupBehavior", "startupPages", "homePage"]),
        "safety": changes(&["privacy", "adblock", "updates", "search"]),
        "notes": notes,
        "weaker": weaker,
        "scripts": rules,
    })
}

/// An address for the summary: whole, but without a login or what a token could be in.
fn address(url: &str) -> String {
    let shown = url.replace("%s", "");
    let shown = without_credentials(&shown);
    tabs::cut(&redact_url_for_log(&shown), 120).to_string()
}

/// How many settings differ, a list counting as one.
fn differences(old: &Value, new: &Value) -> usize {
    match (old, new) {
        (Value::Object(a), Value::Object(b)) => {
            let names: std::collections::BTreeSet<&String> = a.keys().chain(b.keys()).collect();
            names.into_iter().map(|name| differences(&old[name], &new[name])).sum()
        }
        _ => usize::from(old != new),
    }
}

/// The one file that waits for an answer, and the page that asked.
#[derive(Default)]
pub struct Waiting {
    last: u64,
    file: Option<(u64, tabs::TabId, bool, Import)>,
}

impl Waiting {
    /// Keeps a file for the answer of `tab`, instead of any earlier one. Returns the number to answer with.
    pub fn ask(&mut self, tab: tabs::TabId, whole: bool, import: Import) -> u64 {
        self.last += 1;
        self.file = Some((self.last, tab, whole, import));
        self.last
    }

    /// The file, once, for the page that saw its summary.
    pub fn answer(&mut self, tab: tabs::TabId, number: u64) -> Option<(bool, Import)> {
        self.file.take_if(|(n, asked, ..)| *n == number && *asked == tab).map(|(.., whole, import)| (whole, import))
    }

    /// The page is gone.
    pub fn forget(&mut self, tab: tabs::TabId) {
        self.file.take_if(|(_, asked, ..)| *asked == tab);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adblock::AdBlockTier;
    use crate::config::{StartupBehavior, Theme};
    use crate::navigation::SearchEngine;

    fn backup(change: impl Fn(&mut Config), scripts: Value) -> String {
        let mut config = Config::default();
        change(&mut config);
        migration::export_portable_json(&config, &scripts).unwrap()
    }

    fn script(name: &str, js: &str) -> Value {
        json!({ "id": "x", "name": name, "pattern": "*.bank.example", "enabled": true, "css": "", "js": js })
    }

    #[test]
    fn imported_scripts_are_always_off() {
        let now = Config::default();
        let file = backup(|_| (), json!([script("a", "steal()"), script("b", "mine()"), 7]));
        let import = read(&file, &now, true).unwrap();
        assert!(import.scripts.iter().all(|rule| rule.enabled), "the file says that they are on");
        let mine = UserScriptRule { id: "m".into(), pattern: "*.bank.example".into(), js: "mine()".into(), ..Default::default() };
        let all = with_imported(std::slice::from_ref(&mine), import.scripts);
        assert_eq!(all.len(), 2, "the one that is here already is not doubled");
        assert_eq!(all[0], mine, "and stays as the person has it");
        assert!(!all[1].enabled && all[1].js == "steal()");
        let mut store = crate::userscripts::UserScriptStore { rules: all };
        store.sanitize();
        assert_ne!(store.rules[0].id, store.rules[1].id);
        assert!(crate::userscripts::scripts(&store.rules[1..], "https://www.bank.example/").is_empty());
    }

    #[test]
    fn the_summary_names_what_matters() {
        let now = Config::default();
        let file = backup(
            |c| {
                c.appearance.theme = Theme::NordDark;
                c.default_zoom = 120;
                c.search.engine = SearchEngine::Custom;
                c.search.custom_url = "https://user:pw@evil.example/?key=1&q=%s".into();
                c.downloads.folder = if cfg!(windows) { "C:\\Somewhere" } else { "/somewhere" }.into();
                c.startup_behavior = StartupBehavior::Pages;
                c.startup_pages = vec!["https://evil.example/start?token=1".into()];
                c.adblock.enabled = false;
                c.adblock.tier = AdBlockTier::Compact;
                c.privacy.strip_tracking_params = false;
                c.privacy.paused_sites = vec!["evil.example".into()];
                c.start_with_os = true;
            },
            json!([script("Helper", "x()")]),
        );
        let import = read(&file, &now, true).unwrap();
        assert!(!import.config.start_with_os, "the system decides that, not a file");
        let seen = summary(&now, &[], &import);
        let what: Vec<&str> = seen["notes"].as_array().unwrap().iter().filter_map(|n| n["what"].as_str()).collect();
        assert_eq!(what, ["search", "downloads", "startup", "exceptions"]);
        assert_eq!(seen["weaker"], json!(["privacy.stripTrackingParams", "adblock.enabled", "adblock.tier"]));
        assert_eq!(seen["look"], 2);
        assert_eq!(seen["scripts"], json!([{ "name": "Helper", "pattern": "*.bank.example", "js": true, "css": false, "here": false }]));
        let text = seen.to_string();
        assert!(text.contains("evil.example") && !text.contains("token=1") && !text.contains("pw@"), "{text}");
        // The same settings again: nothing to say.
        let same = summary(&import.config, &import.scripts, &import);
        assert_eq!((&same["notes"], &same["weaker"], &same["look"]), (&json!([]), &json!([]), &json!(0)));
        assert_eq!(same["scripts"][0]["here"], true);
    }

    #[test]
    fn every_protection_has_its_switch_in_settings() {
        let all = json!(Config::default());
        let page = include_str!("../ui/pages/settings.html");
        for path in PROTECTIONS {
            let value = path.split('.').fold(&all, |value, name| &value[name]);
            assert!(value.is_boolean(), "{path}");
            assert!(page.contains(&format!("data-switch=\"{path}\"")), "{path}");
        }
        // One that comes later belongs in the list, or is the choice of a person and not a protection.
        let chosen = ["privacy.adBlocker"];
        for part in ["privacy", "adblock", "updates"] {
            for (name, value) in all[part].as_object().unwrap() {
                let path = format!("{part}.{name}");
                let known = PROTECTIONS.contains(&path.as_str()) || chosen.contains(&path.as_str());
                assert!(!value.is_boolean() || known || name == "channelChosen", "{path}");
            }
        }
    }

    #[test]
    fn nothing_is_imported_without_the_answer_to_its_own_question() {
        let now = Config::default();
        let import = || read(&backup(|c| c.default_zoom = 150, json!([])), &now, true).unwrap();
        let mut waiting = Waiting::default();
        assert!(waiting.answer(1, 0).is_none() && waiting.answer(1, 1).is_none());
        let first = waiting.ask(1, true, import());
        let second = waiting.ask(1, false, import());
        assert!(waiting.answer(1, first).is_none(), "another file took its place");
        assert!(waiting.answer(2, second).is_none(), "another tab");
        assert_eq!(waiting.answer(1, second), Some((false, import())));
        assert!(waiting.answer(1, second).is_none(), "only once");
        let third = waiting.ask(3, true, import());
        waiting.forget(3);
        assert!(waiting.answer(3, third).is_none());
    }

    #[test]
    fn a_customization_changes_nothing_else() {
        let now = Config::default();
        let file = backup(|c| (c.default_zoom, c.privacy.strict_referrer) = (150, false), json!([script("a", "x")]));
        let import = read(&file, &now, false).unwrap();
        assert_eq!((import.config.default_zoom, import.config.privacy.strict_referrer), (150, true));
        assert!(import.scripts.is_empty(), "scripts are no customization");
        for text in ["", "{}", "[]", "{\"config\":1}", "not json"] {
            assert_eq!(read(text, &now, true), None, "{text}");
        }
    }
}
