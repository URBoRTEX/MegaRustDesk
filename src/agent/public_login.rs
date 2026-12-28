//! Public sign-in is initiated by the owner in the main window. The viewer can
//! read a saved credential only for the official coordinator, after fallback.
use super::{login_store, updater};
use crate::ui_interface;
use hbb_common::config::{Config, RS_PUB_KEY};
use protocol::{Poll, Provider};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[path = "public_login/protocol.rs"]
mod protocol;

#[cfg(all(test, public_login_standalone))]
#[path = "../../tools/agent/test_public_login_cases.rs"]
pub(crate) mod cases;

#[derive(Clone, PartialEq, Eq)]
struct Identity {
    id: String,
    uuid: String,
}

impl Identity {
    fn current() -> Self {
        Self {
            id: Config::get_id(),
            uuid: ui_interface::get_uuid(),
        }
    }

    fn load(&self) -> Result<Option<String>, ()> {
        login_store::load(&self.id, &self.uuid)
    }
}

// The main window caches its settings in ui_interface. Each viewer refreshes
// Config through IPC instead (get_key(false)), including on reconnect.
struct Scope {
    coordinator: String,
    api: String,
    key: String,
}

impl Scope {
    fn read(get: impl Fn(&str) -> String) -> Self {
        let custom = get("custom-rendezvous-server");
        let coordinator = crate::get_custom_rendezvous_server(custom.clone());
        let api = crate::get_api_server(get("api-server"), custom);
        let key = get("key");
        Self {
            coordinator: if coordinator.is_empty() {
                coordinator
            } else {
                hbb_common::socket_client::check_port(
                    coordinator,
                    hbb_common::config::RENDEZVOUS_PORT,
                )
            },
            api,
            key: if key.is_empty() {
                RS_PUB_KEY.into()
            } else {
                key
            },
        }
    }

    fn ui() -> Self {
        Self::read(|key| ui_interface::get_option(key))
    }

    fn public(&self) -> bool {
        self.coordinator.is_empty()
            && self.api == protocol::API
            && self.key == RS_PUB_KEY
            && option_env!("RENDEZVOUS_SERVER").unwrap_or("").is_empty()
    }

    fn tag(&self, token: &str) -> String {
        use sha2::{Digest, Sha256};
        let binding = serde_json::json!([self.coordinator, self.api, self.key, token]);
        format!("{:x}", Sha256::digest(binding.to_string().as_bytes()))
    }

    fn private_token(&self, fresh: bool) -> String {
        use hbb_common::config::LocalConfig;
        if self.public() {
            return String::new();
        }
        let get = |key| {
            if fresh {
                LocalConfig::get_option_from_file(key)
            } else {
                LocalConfig::get_option(key)
            }
        };
        let token = get("access_token");
        if !token.is_empty() && get(PRIVATE_SCOPE) == self.tag(&token) {
            token
        } else {
            String::new()
        }
    }
}

const PRIVATE_SCOPE: &str = "agent-private-login-scope";

pub(crate) fn private_request_allowed(url: &str, header: &str) -> bool {
    let scope = Scope::ui();
    let Ok(api) = url::Url::parse(&scope.api) else { return false };
    if scope.public() || !matches!(api.scheme(), "http" | "https")
        || api.query().is_some() || api.fragment().is_some()
        || !api.username().is_empty() || api.password().is_some()
        || !api.host_str().map_or(false, |host| private_host(host))
    {
        return false;
    }
    match url.strip_prefix(&scope.api) {
        Some("/api/login") => header.is_empty(),
        Some("/api/currentUser" | "/api/logout" | "/api/ab/get" | "/api/ab") => {
            let token = scope.private_token(false);
            !token.is_empty() && header == format!("Authorization: Bearer {token}")
        }
        _ => false,
    }
}

// Only a successful, well-formed read may create a writable address book.
// Error pages and an empty transport reply must never become an empty book.
pub(crate) fn private_reply(status: u16, url: &str, body: String) -> Option<String> {
    if status == 401 {
        return Some(r#"{"error":"Invalid token"}"#.to_owned());
    }
    if !(200..300).contains(&status) {
        return None;
    }
    if url.ends_with("/api/ab/get") {
        let reply: serde_json::Value = serde_json::from_str(&body).ok()?;
        if reply.get("error").is_some() {
            return reply["error"].as_str().filter(|s| !s.is_empty()).map(|_| body);
        }
        let book: serde_json::Value = serde_json::from_str(reply["data"].as_str()?).ok()?;
        let fields = book.as_object()?;
        if (!fields.is_empty() && !fields.contains_key("peers") && !fields.contains_key("tags"))
            || ["peers", "tags"].iter().any(|name| fields.get(*name).map_or(false, |v| !v.is_array()))
        {
            return None;
        }
    }
    Some(body)
}

pub(crate) fn private_token() -> String {
    Scope::ui().private_token(false)
}

pub(crate) fn set_private_token(token: String) {
    use hbb_common::config::LocalConfig;
    let scope = Scope::ui();
    if token.is_empty() {
        LocalConfig::set_option("access_token".into(), String::new());
        LocalConfig::set_option(PRIVATE_SCOPE.into(), String::new());
    } else if !scope.public() {
        LocalConfig::set_option(PRIVATE_SCOPE.into(), scope.tag(&token));
        LocalConfig::set_option("access_token".into(), token);
    }
}

// A 0.3.9 credential does not identify its original server. Require a fresh
// private sign-in instead of binding a stale credential to the current host.
fn forget_unscoped_login() {
    use hbb_common::config::LocalConfig;
    if LocalConfig::get_option(PRIVATE_SCOPE).is_empty()
        && !LocalConfig::get_option("access_token").is_empty()
    {
        LocalConfig::set_option("access_token".into(), String::new());
        LocalConfig::set_option("user_info".into(), String::new());
        LocalConfig::set_option("selected-tags".into(), String::new());
    }
}

fn private_host(server: &str) -> bool {
    // All official coordinator and relay ports stay outside private scope,
    // even when a custom key is supplied or the transport selects WSS.
    let Ok(url) = url::Url::parse(&format!("https://{server}")) else {
        return false;
    };
    url.host_str().map_or(false, |host| {
        let host = host.trim_end_matches('.');
        host != "rustdesk.com" && !host.ends_with(".rustdesk.com")
    }) && url.username().is_empty() && url.password().is_none()
        && url.path() == "/" && url.query().is_none() && url.fragment().is_none()
}

pub(crate) const LOGIN_HINT: &str = "RustDesk требует входа. В главном окне MegaRustDesk выберите Google, GitHub или Microsoft, завершите вход в браузере и подключитесь снова. Если уже вошли, выйдите и повторите вход.";

pub(crate) fn login_required(message: &str, server: &str, key: &str) -> bool {
    official_target(server, key)
        && Scope::read(Config::get_option).public()
        && message.contains("requires users to log in before connecting")
}

fn official_target(server: &str, key: &str) -> bool {
    key == RS_PUB_KEY && server.eq_ignore_ascii_case("rs-ny.rustdesk.com:21116")
}

// Resolve only after fallback has selected the actual coordinator. The
// OAuth token never reaches LocalConfig, Sciter, the relay or the remote peer.
pub(crate) fn coordinator_token(server: &str, key: &str, override_server: Option<&str>) -> String {
    let scope = Scope::read(Config::get_option);
    if scope.public()
        && official_target(server, key)
        && matches!(override_server, None | Some("public"))
    {
        return Identity::current()
            .load()
            .ok()
            .flatten()
            .unwrap_or_default();
    }
    if override_server.is_none()
        && !scope.public()
        && !scope.coordinator.is_empty()
        && private_host(server)
        && scope.coordinator.eq_ignore_ascii_case(server)
        && scope.key == key
    {
        return scope.private_token(true);
    }
    String::new()
}

#[derive(Default)]
struct Session {
    attempt: u64,
    identity: Option<Identity>,
    state: &'static str,
}

impl Session {
    fn reset(&mut self, state: &'static str) {
        self.attempt = self.attempt.wrapping_add(1);
        self.state = state;
    }

    fn accepts(&self, attempt: u64) -> bool {
        self.attempt == attempt && matches!(self.state, "opening" | "waiting")
    }

    fn sync(&mut self) {
        let scope = Scope::ui();
        if self.state.is_empty() {
            forget_unscoped_login();
        }
        if !scope.public() {
            if self.state != "private" {
                self.reset("private");
                self.identity = None;
            }
            return;
        }
        // Only read the file on first use and identity changes, not on every UI tick.
        let identity = Identity::current();
        if self.identity.as_ref() != Some(&identity) {
            let state = match identity.load() {
                Ok(Some(_)) => "restored",
                Ok(None) => "idle",
                Err(_) => "storage",
            };
            self.reset(state);
            self.identity = Some(identity);
        }
    }
}

lazy_static::lazy_static! {
    static ref SESSION: Mutex<Session> = Mutex::new(Session::default());
}

pub fn status() -> &'static str {
    let mut session = SESSION.lock().unwrap();
    session.sync();
    if session.state == "restored" {
        session.state = "signed_in";
        let attempt = session.attempt;
        let identity = session.identity.clone().unwrap();
        let _ = std::thread::Builder::new().spawn(move || {
            let Ok(Some(token)) = identity.load() else {
                return;
            };
            let Some(client) = protocol::client(updater::product_version()) else {
                return;
            };
            if !protocol::invalid_token(&client, &token, &identity.id, &identity.uuid) {
                return;
            }
            let mut session = SESSION.lock().unwrap();
            session.sync();
            if session.attempt == attempt && identity.load().ok().flatten().as_ref() == Some(&token)
            {
                session.reset(if login_store::clear().is_ok() {
                    "expired"
                } else {
                    "logout_failed"
                });
            }
        });
    }
    session.state
}

pub fn cancel() {
    let mut session = SESSION.lock().unwrap();
    if matches!(session.state, "opening" | "waiting") {
        session.reset("idle");
    }
}

pub fn start(name: &str) {
    let Some(provider) = Provider::parse(name) else {
        return;
    };
    let (attempt, identity) = {
        let mut session = SESSION.lock().unwrap();
        session.sync();
        if matches!(
            session.state,
            "private"
                | "opening"
                | "waiting"
                | "signed_in"
                | "signing_out"
                | "logout_failed"
                | "restored"
        ) {
            return;
        }
        let Some(identity) = session.identity.clone() else {
            return;
        };
        if identity.id.is_empty() || identity.uuid.is_empty() {
            session.reset("failed");
            return;
        }
        session.reset("opening");
        (session.attempt, identity)
    };
    if std::thread::Builder::new()
        .spawn(move || {
            let result = authenticate(attempt, &identity, provider);
            finish(attempt, &identity, result);
        })
        .is_err()
    {
        let mut session = SESSION.lock().unwrap();
        if session.accepts(attempt) {
            session.reset("failed");
        }
    }
}

fn pending(attempt: u64) -> bool {
    let mut session = SESSION.lock().unwrap();
    session.sync();
    session.accepts(attempt)
}

fn authenticate(
    attempt: u64,
    identity: &Identity,
    provider: Provider,
) -> Result<Poll, &'static str> {
    let client = protocol::client(updater::product_version()).ok_or("failed")?;
    let device =
        serde_json::to_value(ui_interface::get_login_device_info()).map_err(|_| "failed")?;
    if !pending(attempt) {
        return Err("idle");
    }
    let challenge =
        protocol::begin(&client, provider, &identity.id, &identity.uuid, device).ok_or("failed")?;
    // The only URL launched is the provider's validated authorization endpoint.
    if !pending(attempt) {
        return Err("idle");
    }
    if !launch(&challenge.url) {
        return Err("browser");
    }
    {
        let mut session = SESSION.lock().unwrap();
        if !session.accepts(attempt) {
            return Err("idle");
        }
        session.state = "waiting";
    }
    let deadline = Instant::now() + Duration::from_secs(180);
    while pending(attempt) {
        std::thread::sleep(Duration::from_secs(1));
        if !pending(attempt) {
            return Err("idle");
        }
        if Instant::now() >= deadline {
            break;
        }
        let result = protocol::poll(&client, &challenge.code, &identity.id, &identity.uuid);
        if Instant::now() >= deadline {
            break;
        }
        match result {
            Poll::Pending => continue,
            Poll::Token(_) => return Ok(result),
            Poll::Verification => return Err("verification"),
            Poll::Failed => return Err("failed"),
        }
    }
    Err("timeout")
}

fn finish(attempt: u64, identity: &Identity, result: Result<Poll, &'static str>) {
    // Serialization with cancel, logout and server changes covers even a late
    // successful HTTP response. No network request is made under this lock.
    let mut session = SESSION.lock().unwrap();
    session.sync();
    if !session.accepts(attempt) || session.identity.as_ref() != Some(identity) {
        return;
    }
    let next = match result {
        Ok(Poll::Token(token)) => {
            if login_store::save(&identity.id, &identity.uuid, &token).is_ok()
                && identity.load().ok().flatten().as_ref() == Some(&token)
            {
                "signed_in"
            } else {
                "storage"
            }
        }
        Ok(_) => "failed",
        Err(state) => state,
    };
    session.reset(next);
}

pub fn logout() {
    let (attempt, identity, token) = {
        let mut session = SESSION.lock().unwrap();
        session.sync();
        if !matches!(session.state, "signed_in" | "logout_failed") {
            return;
        }
        let Some(identity) = session.identity.clone() else {
            return;
        };
        let token = identity.load();
        if login_store::clear().is_err() {
            session.reset("logout_failed");
            return;
        }
        let Ok(Some(token)) = token else {
            session.reset("local_only");
            return;
        };
        session.reset("signing_out");
        (session.attempt, identity, token)
    };
    let finish_logout = move |ok| {
        let mut session = SESSION.lock().unwrap();
        if session.attempt == attempt && session.state == "signing_out" {
            session.reset(if ok { "idle" } else { "local_only" });
        }
    };
    if std::thread::Builder::new()
        .spawn(move || {
            let ok = protocol::client(updater::product_version()).map_or(false, |client| {
                protocol::logout(&client, &token, &identity.id, &identity.uuid)
            });
            finish_logout(ok);
        })
        .is_err()
    {
        finish_logout(false);
    }
}

#[cfg(windows)]
fn launch(url: &url::Url) -> bool {
    use std::ptr::null;
    use winapi::um::{shellapi::ShellExecuteW, winuser::SW_SHOWNORMAL};
    let address: Vec<u16> = url.as_str().encode_utf16().chain(Some(0)).collect();
    // Use the system browser association, without a command interpreter.
    unsafe {
        (ShellExecuteW(
            std::ptr::null_mut(),
            null(),
            address.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        ) as isize)
            > 32
    }
}

#[cfg(not(windows))]
fn launch(_: &url::Url) -> bool {
    false
}
