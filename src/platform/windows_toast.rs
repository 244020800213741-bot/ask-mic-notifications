//! Web notifications as Windows toasts: the site's icon in a circle, the title, the text, the picture of
//! the notification under it, the site, and an "Open" button. Windows adds the time and the close button.

use std::path::PathBuf;
use std::time::Duration;

use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey, RegCreateKeyExW, RegSetValueExW};
use windows::core::{HSTRING, PCWSTR};

/// The name Windows shows above the toasts, the same as the installer's.
const APP_ID: &str = "dev.gunwale.Browser";
/// Biggest picture fetched for a toast.
const MAX_PICTURE: u64 = 2 * 1024 * 1024;

/// What a page gave `new Notification(...)`.
pub struct WebNotification {
    pub title: String,
    pub body: String,
    pub origin: String,
    pub icon: String,
    pub image: String,
    pub open_label: String,
    /// What the button opens; the origin when empty.
    pub open_url: String,
}

/// Shows it without holding up the page: the pictures are fetched on another thread first.
pub fn show(note: WebNotification) {
    std::thread::spawn(move || {
        // SAFETY: once on this new thread, before any WinRT call.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        register_name();
        let xml = toast_xml(&note, fetch(&note.icon).as_ref(), fetch(&note.image).as_ref());
        if let Err(e) = post(&xml) {
            tracing::warn!("the notification of {} could not be shown: {e}", note.origin);
        }
    });
}

fn post(xml: &str) -> windows::core::Result<()> {
    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from(xml))?;
    let toast = ToastNotification::CreateToastNotification(&doc)?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?.Show(&toast)
}

/// Without a packaged identity Windows needs the name of the sender under the user's classes.
fn register_name() {
    let key_path = HSTRING::from(format!("Software\\Classes\\AppUserModelId\\{APP_ID}"));
    let mut key = HKEY::default();
    // SAFETY: valid strings and an out pointer; the key is closed below.
    unsafe {
        if RegCreateKeyExW(HKEY_CURRENT_USER, &key_path, None, None, REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut key, None).is_err() {
            return;
        }
        let name: Vec<u16> = "Gunwale".encode_utf16().chain([0]).collect();
        let bytes = std::slice::from_raw_parts(name.as_ptr().cast::<u8>(), name.len() * 2);
        let _ = RegSetValueExW(key, PCWSTR(HSTRING::from("DisplayName").as_ptr()), None, REG_SZ, Some(bytes));
        let _ = RegCloseKey(key);
    }
}

/// A web picture saved in the temporary folder, because toasts of unpackaged apps show only local files.
fn fetch(address: &str) -> Option<PathBuf> {
    if !(address.starts_with("https://") || address.starts_with("http://")) {
        return None;
    }
    let config = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_global(Some(Duration::from_secs(4)))
        .max_redirects(0)
        .build();
    // A page chooses this address: the guard keeps it off this computer and its network.
    let mut answer = crate::outside::Guard::new(address).agent(config).get(address).call().ok()?;
    let bytes = answer.body_mut().with_config().limit(MAX_PICTURE).read_to_vec().ok()?;
    let picture = image::load_from_memory(&bytes).ok()?;
    let dir = std::env::temp_dir().join("gunwale-toasts");
    std::fs::create_dir_all(&dir).ok()?;
    let name = sha2::Sha256::digest(address.as_bytes()).iter().take(12).map(|b| format!("{b:02x}")).collect::<String>();
    let path = dir.join(format!("{name}.png"));
    picture.save_with_format(&path, image::ImageFormat::Png).ok()?;
    Some(path)
}

use sha2::Digest;

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn file_url(path: &std::path::Path) -> String {
    escape(&format!("file:///{}", path.display().to_string().replace('\\', "/")))
}

fn toast_xml(note: &WebNotification, icon: Option<&PathBuf>, image: Option<&PathBuf>) -> String {
    let site = note.origin.strip_prefix("https://").unwrap_or(&note.origin);
    let mut xml = String::from(r#"<toast><visual><binding template="ToastGeneric">"#);
    xml.push_str(&format!("<text>{}</text>", escape(&note.title)));
    if !note.body.is_empty() {
        xml.push_str(&format!("<text>{}</text>", escape(&note.body)));
    }
    xml.push_str(&format!(r#"<text placement="attribution">{}</text>"#, escape(site)));
    if let Some(icon) = icon {
        xml.push_str(&format!(r#"<image placement="appLogoOverride" hint-crop="circle" src="{}"/>"#, file_url(icon)));
    }
    if let Some(image) = image {
        xml.push_str(&format!(r#"<image src="{}"/>"#, file_url(image)));
    }
    xml.push_str("</binding></visual>");
    // shortcut: the button opens the site through the system, not in the tab that sent it; a COM
    // activator would bring that tab back and tell the page about the click.
    let open = if note.open_url.is_empty() { &note.origin } else { &note.open_url };
    if open.starts_with("https://") || open.starts_with("http://") {
        xml.push_str(&format!(
            r#"<actions><action content="{}" activationType="protocol" arguments="{}"/></actions>"#,
            escape(&note.open_label),
            escape(open)
        ));
    }
    xml.push_str("</toast>");
    xml
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_toast_has_the_parts_of_the_picture_and_escapes_the_page_text() {
        let note = WebNotification {
            title: "Nuevo <cotilleo>".into(),
            body: "A & B".into(),
            origin: "https://cecytedolls.dpdns.org".into(),
            icon: String::new(),
            image: String::new(),
            open_label: "Abrir".into(),
            open_url: String::new(),
        };
        let xml = toast_xml(&note, Some(&PathBuf::from(r"C:\t\i.png")), None);
        assert!(xml.contains("<text>Nuevo &lt;cotilleo&gt;</text><text>A &amp; B</text>"));
        assert!(xml.contains(r#"placement="attribution">cecytedolls.dpdns.org<"#));
        assert!(xml.contains(r#"hint-crop="circle" src="file:///C:/t/i.png""#));
        assert!(xml.contains(r#"content="Abrir" activationType="protocol""#));
        XmlDocument::new().unwrap().LoadXml(&HSTRING::from(xml)).unwrap();
    }
}
