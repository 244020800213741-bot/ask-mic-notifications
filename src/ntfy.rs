//! Follows ntfy topics (<https://ntfy.sh>) while the browser runs and shows their messages as system
//! notifications. Sites that give each person a topic, as Dolly does, reach this computer without Web
//! Push, which the engine on Windows doesn't have.
//!
//! One thread per topic reads `{topic}/json`, a line of JSON per message (ntfy sends a keepalive about
//! every 45 s), and connects again after a pause when the line breaks, asking only for what came since
//! the last message it saw.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde::Deserialize;

/// The topics followed now, and a number that changes when they do: the threads of older lists stop.
static FOLLOWING: Mutex<Vec<String>> = Mutex::new(Vec::new());
static ROUND: AtomicU64 = AtomicU64::new(0);

/// A message as ntfy streams it. Other events (`open`, `keepalive`) only have `event`.
#[derive(Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
struct Message {
    id: String,
    event: String,
    topic: String,
    title: String,
    message: String,
    click: String,
    icon: String,
    attachment: Option<Attachment>,
}

#[derive(Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
struct Attachment {
    url: String,
    #[serde(rename = "type")]
    kind: String,
}

/// Follow exactly `topics` from now on. Every window calls it with the same list: nothing happens then.
pub fn follow(topics: &[String], open_label: String) {
    let topics: Vec<String> = topics.iter().filter_map(|t| stream_url(t)).collect();
    let mut now = FOLLOWING.lock().unwrap_or_else(PoisonError::into_inner);
    if *now == topics {
        return;
    }
    now.clone_from(&topics);
    let round = ROUND.fetch_add(1, Ordering::SeqCst) + 1;
    let label = Arc::new(open_label);
    for url in topics {
        let label = Arc::clone(&label);
        std::thread::spawn(move || listen(&url, round, &label));
    }
}

/// `https://server/topic` (or `ntfy://server/topic` as Dolly gives it to the app) -> its JSON stream.
fn stream_url(topic: &str) -> Option<String> {
    let topic = topic.trim().trim_end_matches('/');
    let topic = match topic.strip_prefix("ntfy://") {
        Some(rest) => format!("https://{rest}"),
        None => topic.to_string(),
    };
    let mut url = url::Url::parse(&topic).ok()?;
    if !matches!(url.scheme(), "https" | "http") || url.host_str().is_none() || url.path().len() < 2 {
        return None;
    }
    let secure = !url.query_pairs().any(|(k, v)| k == "secure" && v == "false");
    if !secure {
        let _ = url.set_scheme("http");
    }
    url.set_query(None);
    let path = format!("{}/json", url.path());
    url.set_path(&path);
    Some(url.into())
}

fn listen(url: &str, round: u64, open_label: &str) {
    let mut since = String::new();
    let mut pause = Duration::from_secs(2);
    while ROUND.load(Ordering::SeqCst) == round {
        let address = if since.is_empty() { url.to_string() } else { format!("{url}?since={since}") };
        // No overall limit: the stream stays open. A read waits at most past ntfy's keepalive.
        // The TLS this build has: the default provider (Rustls) isn't compiled in and panics.
        let config = ureq::Agent::config_builder()
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .provider(ureq::tls::TlsProvider::NativeTls)
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .build(),
            )
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_body(Some(Duration::from_secs(90)))
            .build();
        match ureq::Agent::new_with_config(config).get(&address).call() {
            Ok(mut answer) => {
                pause = Duration::from_secs(2);
                let reader = std::io::BufReader::new(answer.body_mut().as_reader());
                for line in std::io::BufRead::lines(reader) {
                    let Ok(line) = line else { break };
                    if ROUND.load(Ordering::SeqCst) != round {
                        return;
                    }
                    let Ok(message) = serde_json::from_str::<Message>(&line) else { continue };
                    if message.event != "message" {
                        continue;
                    }
                    since.clone_from(&message.id);
                    show(&message, url, open_label);
                }
            }
            Err(e) => tracing::debug!("ntfy {url}: {e}"),
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_secs(60));
    }
}

#[cfg(target_os = "windows")]
fn show(message: &Message, url: &str, open_label: &str) {
    let server = url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
    let image = message.attachment.as_ref().filter(|a| a.kind.starts_with("image/")).map(|a| a.url.clone());
    crate::platform::show_notification(crate::platform::WebNotification {
        title: if message.title.is_empty() { message.topic.clone() } else { message.title.clone() },
        body: message.message.clone(),
        origin: server,
        icon: message.icon.clone(),
        image: image.unwrap_or_default(),
        open_label: open_label.to_string(),
        open_url: message.click.clone(),
    });
}

/// shortcut: toasts exist only on Windows for now; Linux and macOS would need their own.
#[cfg(not(target_os = "windows"))]
fn show(message: &Message, url: &str, _open_label: &str) {
    tracing::info!("ntfy {url}: {}", message.title);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topic_addresses_become_streams() {
        assert_eq!(stream_url("https://ntfy.example.org/abc123").as_deref(), Some("https://ntfy.example.org/abc123/json"));
        assert_eq!(stream_url(" ntfy://ntfy.example.org/abc/ ").as_deref(), Some("https://ntfy.example.org/abc/json"));
        assert_eq!(stream_url("ntfy://10.0.0.2/t?secure=false").as_deref(), Some("http://10.0.0.2/t/json"));
        assert_eq!(stream_url("https://ntfy.example.org/"), None);
        assert_eq!(stream_url("file:///c/t"), None);
        assert_eq!(stream_url("hola"), None);
    }

    #[test]
    fn a_streamed_message_is_read() {
        let line = r#"{"id":"x1","time":1,"event":"message","topic":"t","title":"Cotilleo","message":"Nuevo","click":"https://d.example/c","attachment":{"name":"a.png","type":"image/png","url":"https://d.example/a.png"}}"#;
        let m: Message = serde_json::from_str(line).unwrap();
        assert_eq!((m.id.as_str(), m.event.as_str(), m.title.as_str()), ("x1", "message", "Cotilleo"));
        assert_eq!(m.attachment.unwrap().kind, "image/png");
        let keepalive: Message = serde_json::from_str(r#"{"id":"k","time":2,"event":"keepalive","topic":"t"}"#).unwrap();
        assert_eq!(keepalive.event, "keepalive");
    }
}
