//! Standalone harness for the production public sign-in sources.
use std::collections::BTreeMap;
use std::sync::Mutex;

extern crate self as hbb_common;

#[path = "../../src/agent/public_login.rs"]
#[allow(dead_code)]
mod public_login;

#[derive(Default)]
struct Fixture {
    id: String,
    uuid: String,
    config: BTreeMap<String, String>,
    ui: BTreeMap<String, String>,
    local_cache: BTreeMap<String, String>,
    local_file: BTreeMap<String, String>,
    credential: Option<(String, String, String)>,
    fail_save: bool,
    fail_clear: bool,
}

lazy_static::lazy_static! {
    static ref FIXTURE: Mutex<Fixture> = Mutex::new(Fixture::default());
}

mod config {
    use super::FIXTURE;

    pub const RS_PUB_KEY: &str = "fixture-official-public-key";
    pub const RENDEZVOUS_PORT: i32 = 21116;

    pub struct Config;

    impl Config {
        pub fn get_id() -> String {
            FIXTURE.lock().unwrap().id.clone()
        }

        pub fn get_option(key: &str) -> String {
            FIXTURE
                .lock()
                .unwrap()
                .config
                .get(key)
                .cloned()
                .unwrap_or_default()
        }
    }

    pub struct LocalConfig;

    impl LocalConfig {
        pub fn get_option(key: &str) -> String {
            FIXTURE
                .lock()
                .unwrap()
                .local_cache
                .get(key)
                .cloned()
                .unwrap_or_default()
        }

        pub fn get_option_from_file(key: &str) -> String {
            FIXTURE
                .lock()
                .unwrap()
                .local_file
                .get(key)
                .cloned()
                .unwrap_or_default()
        }

        pub fn set_option(key: String, value: String) {
            let mut fixture = FIXTURE.lock().unwrap();
            fixture.local_cache.insert(key.clone(), value.clone());
            fixture.local_file.insert(key, value);
        }
    }
}

mod socket_client {
    pub fn check_port(host: String, port: i32) -> String {
        if host.contains(':') {
            host
        } else {
            format!("{host}:{port}")
        }
    }
}

fn get_custom_rendezvous_server(custom: String) -> String {
    custom
}

fn get_api_server(api: String, custom: String) -> String {
    if !api.is_empty() {
        return api.trim_end_matches('/').to_owned();
    }
    if custom.is_empty() {
        return "https://admin.rustdesk.com".to_owned();
    }
    format!("http://{custom}:21114")
}

mod ui_interface {
    use super::FIXTURE;

    pub fn get_uuid() -> String {
        FIXTURE.lock().unwrap().uuid.clone()
    }

    pub fn get_option(key: &str) -> String {
        FIXTURE
            .lock()
            .unwrap()
            .ui
            .get(key)
            .cloned()
            .unwrap_or_default()
    }

    pub fn get_login_device_info() -> serde_json::Value {
        serde_json::json!({"os": "windows", "type": "client", "name": "fixture"})
    }
}

mod updater {
    pub fn product_version() -> &'static str {
        "0.3.10"
    }
}

mod login_store {
    use super::FIXTURE;

    pub fn load(id: &str, uuid: &str) -> Result<Option<String>, ()> {
        Ok(FIXTURE
            .lock()
            .unwrap()
            .credential
            .as_ref()
            .and_then(|entry| (entry.0 == id && entry.1 == uuid).then(|| entry.2.clone())))
    }

    pub fn save(id: &str, uuid: &str, token: &str) -> Result<(), ()> {
        let mut fixture = FIXTURE.lock().unwrap();
        if fixture.fail_save {
            return Err(());
        }
        fixture.credential = Some((id.into(), uuid.into(), token.into()));
        Ok(())
    }

    pub fn clear() -> Result<(), ()> {
        let mut fixture = FIXTURE.lock().unwrap();
        if fixture.fail_clear {
            return Err(());
        }
        fixture.credential = None;
        Ok(())
    }
}

fn main() -> std::process::ExitCode {
    match std::env::args().nth(1).as_deref() {
        None => {
            public_login::cases::run();
            std::process::ExitCode::SUCCESS
        }
        Some("--live") => {
            let Some(uuid) = std::env::args().nth(2) else {
                return std::process::ExitCode::FAILURE;
            };
            std::process::ExitCode::from(u8::from(!public_login::cases::live(&uuid)))
        }
        Some(_) => std::process::ExitCode::FAILURE,
    }
}
