use super::protocol::{
    begin, client, parse_challenge, parse_query, Challenge, Poll, Provider, API,
};
use super::{
    cancel, coordinator_token, finish, login_required, login_store, logout, pending, private_token,
    private_request_allowed, private_reply,
    set_private_token, status, ui_interface, updater, Identity, Session, RS_PUB_KEY, SESSION,
};
use crate::{config::LocalConfig, Fixture, FIXTURE};
use serde_json::{json, Value};
use std::io::Read;

const OFFICIAL: &str = "rs-ny.rustdesk.com:21116";
const PRIVATE_HOST: &str = "coordinator.fixture.invalid";
const PRIVATE_TARGET: &str = "coordinator.fixture.invalid:21116";
const PRIVATE_KEY: &str = "fixture-private-key";
const PUBLIC_TOKEN: &str = "fixture-public-token";
const PRIVATE_TOKEN: &str = "fixture-private-token";
const CODE: &str = "fixture-request-code";
const QUERY: &str = "response_type=code&client_id=fixture&state=fixture&redirect_uri=https%3A%2F%2Fadmin.rustdesk.com%2Fapi%2Foidc%2Fcallback";

fn reset() {
    *SESSION.lock().unwrap() = Session::default();
    *FIXTURE.lock().unwrap() = Fixture {
        id: "fixture-id".into(),
        uuid: "fixture-uuid".into(),
        ..Fixture::default()
    };
}

fn stage(state: &'static str) -> (u64, Identity) {
    let mut session = SESSION.lock().unwrap();
    session.sync();
    assert!(matches!(
        session.state,
        "idle" | "verification" | "timeout" | "local_only"
    ));
    session.reset(state);
    (session.attempt, session.identity.clone().unwrap())
}

fn public_token() -> String {
    coordinator_token(OFFICIAL, RS_PUB_KEY, None)
}

fn challenge(provider: Provider, url: &str, code: Value) -> Option<Challenge> {
    parse_challenge(provider, &json!({"url": url, "code": code}))
}

fn provider_urls() {
    let providers = [
        (
            "google",
            Provider::Google,
            "accounts.google.com",
            "/o/oauth2/v2/auth",
        ),
        (
            "github",
            Provider::Github,
            "github.com",
            "/login/oauth/authorize",
        ),
        (
            "microsoft",
            Provider::Microsoft,
            "login.microsoftonline.com",
            "/common/oauth2/v2.0/authorize",
        ),
    ];
    for (name, provider, host, path) in providers {
        assert!(Provider::parse(name) == Some(provider));
        let valid = format!("https://{host}{path}?{QUERY}");
        let result = challenge(provider, &valid, json!(CODE)).unwrap();
        assert_eq!(result.url.as_str(), valid);
        assert_eq!(result.code, CODE);
        for (case, url) in [
            ("plaintext", format!("http://{host}{path}?{QUERY}")),
            (
                "wrong host",
                format!("https://{host}.fixture.invalid{path}?{QUERY}"),
            ),
            ("wrong port", format!("https://{host}:444{path}?{QUERY}")),
            ("wrong path", format!("https://{host}{path}/extra?{QUERY}")),
            ("username", format!("https://fixture@{host}{path}?{QUERY}")),
            (
                "password",
                format!("https://fixture:password@{host}{path}?{QUERY}"),
            ),
            ("fragment", format!("{valid}#fixture")),
            ("duplicate state", format!("{valid}&%73tate=second")),
            (
                "duplicate callback",
                format!("{valid}&redirect_uri=https%3A%2F%2Ffixture.invalid"),
            ),
            (
                "duplicate response type",
                format!("{valid}&response_type=code"),
            ),
            ("no state", valid.replace("&state=fixture", "")),
            ("empty state", valid.replace("state=fixture", "state=")),
            ("no client", valid.replace("&client_id=fixture", "")),
            (
                "wrong callback",
                valid.replace("admin.rustdesk.com", "fixture.invalid"),
            ),
            (
                "insecure callback",
                valid.replace("redirect_uri=https", "redirect_uri=http"),
            ),
            (
                "implicit flow",
                valid.replace("response_type=code", "response_type=token"),
            ),
            ("backslash", format!("{valid}\\")),
            ("whitespace", format!("{valid}\n")),
            (
                "oversized URL",
                format!("{valid}&extra={}", "x".repeat(8192)),
            ),
        ] {
            assert!(
                challenge(provider, &url, json!(CODE)).is_none(),
                "{name}: {case}"
            );
        }
        for (_, other, _, _) in providers {
            if provider != other {
                assert!(challenge(other, &valid, json!(CODE)).is_none());
            }
        }
        for value in [
            json!(null),
            json!(7),
            json!(""),
            json!("with spaces"),
            json!("a\n"),
            json!("ж"),
            json!("x".repeat(513)),
        ] {
            assert!(challenge(provider, &valid, value).is_none());
        }
        assert!(challenge(provider, &valid, json!("x".repeat(512))).is_some());
        assert!(parse_challenge(
            provider,
            &json!({"url": valid, "code": CODE, "error": "denied"})
        )
        .is_none());
    }
    assert!(Provider::parse("Google").is_none());
    assert!(Provider::parse("fixture").is_none());
}

fn query_states() {
    let confirmed = json!({"type": "access_token", "access_token": PUBLIC_TOKEN});
    assert!(matches!(parse_query(&confirmed), Poll::Token(token) if token == PUBLIC_TOKEN));
    assert!(matches!(
        parse_query(&json!({"error": "No authed oidc is found"})),
        Poll::Pending
    ));
    for response in [
        json!({"error": "permission denied", "type": "access_token", "access_token": PUBLIC_TOKEN}),
        json!({"error": 500}),
        json!({"type": "unknown", "access_token": PUBLIC_TOKEN}),
        json!({"access_token": PUBLIC_TOKEN}),
        json!({"type": "access_token"}),
        json!({"type": "access_token", "access_token": ""}),
        json!({"type": "access_token", "access_token": "with spaces"}),
        json!({"type": "access_token", "access_token": "x".repeat(8193)}),
        json!(null),
    ] {
        assert!(matches!(parse_query(&response), Poll::Failed));
    }
}

fn verification_and_timeout() {
    reset();
    for kind in ["email_check", "tfa_check"] {
        let result = parse_query(&json!({"type": kind, "access_token": PUBLIC_TOKEN}));
        assert!(matches!(result, Poll::Verification));
        let (attempt, identity) = stage("waiting");
        finish(attempt, &identity, Err("verification"));
        assert_eq!(status(), "verification");
        assert!(public_token().is_empty());
        assert!(FIXTURE.lock().unwrap().credential.is_none());
    }
    let (attempt, identity) = stage("waiting");
    finish(attempt, &identity, Err("timeout"));
    assert_eq!(status(), "timeout");
    assert!(!pending(attempt));
    finish(attempt, &identity, Ok(Poll::Token(PUBLIC_TOKEN.into())));
    assert!(public_token().is_empty());
}

fn cancellation_and_rebinding() {
    reset();
    let (opening, identity) = stage("opening");
    assert!(pending(opening));
    cancel();
    assert_eq!(status(), "idle");
    assert!(!pending(opening));
    let (waiting, _) = stage("waiting");
    assert!(pending(waiting));
    cancel();
    let (next, _) = stage("waiting");
    for old in [opening, waiting] {
        finish(old, &identity, Ok(Poll::Token("fixture-late-token".into())));
        assert!(public_token().is_empty());
        assert_eq!(status(), "waiting");
    }
    finish(next, &identity, Ok(Poll::Token(PUBLIC_TOKEN.into())));
    assert_eq!(status(), "signed_in");
    assert_eq!(public_token(), PUBLIC_TOKEN);

    // The local clear error prevents reporting logout and permits retry.
    FIXTURE.lock().unwrap().fail_clear = true;
    logout();
    assert_eq!(status(), "logout_failed");
    assert_eq!(public_token(), PUBLIC_TOKEN);
    {
        let mut fixture = FIXTURE.lock().unwrap();
        fixture.fail_clear = false;
        // A missing file exercises local-only logout without contacting the API.
        fixture.credential = None;
    }
    logout();
    assert_eq!(status(), "local_only");
    let (rebind, _) = stage("waiting");
    finish(
        rebind,
        &identity,
        Ok(Poll::Token("fixture-rebound-token".into())),
    );
    assert_eq!(status(), "signed_in");
    assert_eq!(public_token(), "fixture-rebound-token");
}

fn identity_and_store_failures() {
    reset();
    let (attempt, identity) = stage("waiting");
    FIXTURE.lock().unwrap().fail_save = true;
    finish(attempt, &identity, Ok(Poll::Token(PUBLIC_TOKEN.into())));
    assert_eq!(status(), "storage");
    assert!(public_token().is_empty());

    reset();
    let (attempt, identity) = stage("waiting");
    FIXTURE.lock().unwrap().id = "fixture-new-id".into();
    finish(attempt, &identity, Ok(Poll::Token(PUBLIC_TOKEN.into())));
    assert_eq!(status(), "idle");
    assert!(FIXTURE.lock().unwrap().credential.is_none());

    let (attempt, identity) = stage("waiting");
    finish(attempt, &identity, Ok(Poll::Token(PUBLIC_TOKEN.into())));
    assert_eq!(public_token(), PUBLIC_TOKEN);
    FIXTURE.lock().unwrap().uuid = "fixture-new-uuid".into();
    assert!(public_token().is_empty());
    assert_eq!(status(), "idle");
    reset();
    let (attempt, identity) = stage("waiting");
    FIXTURE.lock().unwrap().uuid = "fixture-rebound-uuid".into();
    finish(attempt, &identity, Ok(Poll::Token(PUBLIC_TOKEN.into())));
    assert_eq!(status(), "idle");
    assert!(FIXTURE.lock().unwrap().credential.is_none());
}

fn coordinator_scopes() {
    reset();
    let identity = Identity::current();
    login_store::save(&identity.id, &identity.uuid, PUBLIC_TOKEN).unwrap();
    assert_eq!(public_token(), PUBLIC_TOKEN);
    assert_eq!(
        coordinator_token(OFFICIAL, RS_PUB_KEY, Some("public")),
        PUBLIC_TOKEN
    );
    assert_eq!(
        coordinator_token("RS-NY.RUSTDESK.COM:21116", RS_PUB_KEY, None),
        PUBLIC_TOKEN
    );
    assert!(coordinator_token(OFFICIAL, RS_PUB_KEY, Some(OFFICIAL)).is_empty());
    assert!(coordinator_token(OFFICIAL, PRIVATE_KEY, None).is_empty());
    assert!(coordinator_token("rs-ny.rustdesk.com:21117", RS_PUB_KEY, None).is_empty());
    assert!(
        coordinator_token("rs-ny.rustdesk.com.fixture.invalid:21116", RS_PUB_KEY, None).is_empty()
    );
    assert!(coordinator_token(PRIVATE_TARGET, PRIVATE_KEY, None).is_empty());
    let required = "The public server requires users to log in before connecting";
    assert!(login_required(required, OFFICIAL, RS_PUB_KEY));
    assert!(!login_required("server unavailable", OFFICIAL, RS_PUB_KEY));
    assert!(!login_required(required, PRIVATE_TARGET, PRIVATE_KEY));

    let mut fixture = FIXTURE.lock().unwrap();
    fixture.config.insert(
        "api-server".into(),
        "https://admin.rustdesk.com.fixture.invalid".into(),
    );
    drop(fixture);
    assert!(public_token().is_empty());
    assert!(!login_required(required, OFFICIAL, RS_PUB_KEY));

    let mut fixture = FIXTURE.lock().unwrap();
    fixture.config.clear();
    fixture.config.insert("key".into(), PRIVATE_KEY.into());
    drop(fixture);
    assert!(public_token().is_empty());
    assert!(coordinator_token(OFFICIAL, RS_PUB_KEY, Some("public")).is_empty());

    let mut fixture = FIXTURE.lock().unwrap();
    fixture
        .config
        .insert("custom-rendezvous-server".into(), PRIVATE_HOST.into());
    fixture.ui = fixture.config.clone();
    drop(fixture);
    assert!(coordinator_token(PRIVATE_TARGET, PRIVATE_KEY, None).is_empty());
    let base = format!("http://{PRIVATE_HOST}:21114/api");
    let header = format!("Authorization: Bearer {PRIVATE_TOKEN}");
    assert!(private_request_allowed(&format!("{base}/login"), ""));
    assert!(!private_request_allowed(&format!("{base}/ab"), &header));
    set_private_token(PRIVATE_TOKEN.into());
    assert_eq!(private_token(), PRIVATE_TOKEN);
    for route in ["ab", "ab/get", "logout", "currentUser"] {
        assert!(private_request_allowed(&format!("{base}/{route}"), &header));
        assert!(!private_request_allowed(&format!("{base}/{route}"), ""));
    }
    assert!(!private_request_allowed("https://admin.rustdesk.com/api/ab", &header));
    assert!(!private_request_allowed(&format!("{base}/ab/get?token"), &header));
    assert!(!private_request_allowed(&format!("{base}/login"), &header));
    assert_eq!(
        coordinator_token(PRIVATE_TARGET, PRIVATE_KEY, None),
        PRIVATE_TOKEN
    );
    assert!(coordinator_token(PRIVATE_TARGET, RS_PUB_KEY, None).is_empty());
    assert!(coordinator_token(PRIVATE_TARGET, PRIVATE_KEY, Some(PRIVATE_HOST)).is_empty());
    assert!(coordinator_token(OFFICIAL, RS_PUB_KEY, Some("public")).is_empty());
    assert!(public_token().is_empty());

    // The viewer uses its fresh config scope and on-disk token, while the UI reads cached options.
    let mut fixture = FIXTURE.lock().unwrap();
    fixture
        .local_cache
        .insert("access_token".into(), "fixture-stale-token".into());
    drop(fixture);
    assert!(private_token().is_empty());
    assert_eq!(
        coordinator_token(PRIVATE_TARGET, PRIVATE_KEY, None),
        PRIVATE_TOKEN
    );
    let mut fixture = FIXTURE.lock().unwrap();
    fixture
        .config
        .insert("api-server".into(), "https://other.fixture.invalid".into());
    drop(fixture);
    assert!(coordinator_token(PRIVATE_TARGET, PRIVATE_KEY, None).is_empty());
    let mut fixture = FIXTURE.lock().unwrap();
    fixture.config.clear();
    drop(fixture);
    assert_eq!(public_token(), PUBLIC_TOKEN);
    assert!(coordinator_token(PRIVATE_TARGET, PRIVATE_KEY, None).is_empty());
}

fn account_errors_do_not_create_empty_books() {
    let path = "https://private.fixture.invalid/api/ab/get";
    let good = json!({"data": json!({"tags":[],"peers":[]}).to_string()}).to_string();
    for code in [301, 307, 400, 403, 404, 500, 503] {
        assert!(private_reply(code, path, String::new()).is_none());
        assert!(private_reply(code, path, good.clone()).is_none());
    }
    for text in ["", "{}", "null", r#"{"status":"error"}"#, r#"{"data":"null"}"#,
                 r#"{"data":"[]"}"#, r#"{"data":"{\"peers\":null}"}"#,
                 r#"{"data":"{\"status\":\"fail\"}"}"#] {
        assert!(private_reply(200, path, text.into()).is_none());
    }
    assert_eq!(private_reply(200, path, good.clone()), Some(good));
    assert_eq!(private_reply(401, path, String::new()).unwrap(), r#"{"error":"Invalid token"}"#);
    assert_eq!(private_reply(200, path, r#"{"error":"busy"}"#.into()).unwrap(), r#"{"error":"busy"}"#);
}

fn settings_change_and_legacy_migration() {
    reset();
    let (attempt, identity) = stage("waiting");
    let mut fixture = FIXTURE.lock().unwrap();
    fixture
        .ui
        .insert("custom-rendezvous-server".into(), PRIVATE_HOST.into());
    fixture.config = fixture.ui.clone();
    drop(fixture);
    finish(attempt, &identity, Ok(Poll::Token(PUBLIC_TOKEN.into())));
    assert_eq!(status(), "private");
    assert!(FIXTURE.lock().unwrap().credential.is_none());

    reset();
    let mut fixture = FIXTURE.lock().unwrap();
    fixture
        .ui
        .insert("custom-rendezvous-server".into(), PRIVATE_HOST.into());
    fixture.config = fixture.ui.clone();
    drop(fixture);
    LocalConfig::set_option("access_token".into(), PRIVATE_TOKEN.into());
    assert!(private_token().is_empty());
    assert_eq!(status(), "private");
    assert!(private_token().is_empty());
    assert!(coordinator_token(PRIVATE_TARGET, RS_PUB_KEY, None).is_empty());
    assert!(LocalConfig::get_option("access_token").is_empty());

    reset();
    LocalConfig::set_option("access_token".into(), PRIVATE_TOKEN.into());
    assert_eq!(status(), "idle");
    let mut fixture = FIXTURE.lock().unwrap();
    fixture.ui.insert("custom-rendezvous-server".into(), PRIVATE_HOST.into());
    fixture.config = fixture.ui.clone();
    drop(fixture);
    *SESSION.lock().unwrap() = Session::default();
    assert_eq!(status(), "private");
    assert!(private_token().is_empty());
    assert!(coordinator_token(PRIVATE_TARGET, RS_PUB_KEY, None).is_empty());

    for host in [OFFICIAL, "RS-NY.RUSTDESK.COM:21115", "rs-ny.rustdesk.com.:21116",
                 "ovh-fr2.rustdesk.com:21117"] {
        reset();
        let mut fixture = FIXTURE.lock().unwrap();
        fixture.ui.insert("custom-rendezvous-server".into(), host.into());
        fixture.ui.insert("api-server".into(), "https://private.fixture.invalid".into());
        fixture.ui.insert("key".into(), PRIVATE_KEY.into());
        fixture.config = fixture.ui.clone();
        drop(fixture);
        assert_eq!(status(), "private");
        set_private_token(PRIVATE_TOKEN.into());
        assert_eq!(private_token(), PRIVATE_TOKEN);
        assert!(coordinator_token(host, PRIVATE_KEY, None).is_empty());
    }
}

pub(crate) fn run() {
    for (name, test) in [
        (
            "provider URL allowlist and challenge parsing",
            provider_urls as fn(),
        ),
        ("OIDC poll response parsing", query_states),
        ("account HTTP and address-book failures", account_errors_do_not_create_empty_books),
        (
            "verification and timeout outcomes",
            verification_and_timeout,
        ),
        (
            "cancel, late response, and rebind",
            cancellation_and_rebinding,
        ),
        (
            "identity change and storage failure",
            identity_and_store_failures,
        ),
        (
            "public, private, override, and cache isolation",
            coordinator_scopes,
        ),
        (
            "scope change, unbound legacy credentials and public host isolation",
            settings_change_and_legacy_migration,
        ),
    ] {
        test();
        println!("PASS {name}");
    }
}

// One unauthenticated challenge and poll, without a browser. Use parse_query
// directly to distinguish a real pending response from a transient HTTP error.
pub(crate) fn live(uuid: &str) -> bool {
    if uuid.len() != 24
        || !uuid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
    {
        return false;
    }
    let Some(client) = client(updater::product_version()) else {
        return false;
    };
    let Some(challenge) = begin(
        &client,
        Provider::Github,
        "0",
        uuid,
        ui_interface::get_login_device_info(),
    ) else {
        return false;
    };
    let Ok(response) = client
        .get(format!("{API}/api/oidc/auth-query"))
        .query(&[
            ("code", challenge.code.as_str()),
            ("id", "0"),
            ("uuid", uuid),
        ])
        .send()
    else {
        return false;
    };
    if !response.status().is_success() {
        return false;
    }
    let mut bytes = vec![];
    if response.take(65_537).read_to_end(&mut bytes).is_err() || bytes.len() > 65_536 {
        return false;
    }
    let pending = serde_json::from_slice::<Value>(&bytes)
        .as_ref()
        .is_ok_and(|data| matches!(parse_query(data), Poll::Pending));
    if pending {
        println!("PASS official GitHub challenge and one unauthenticated pending poll");
    }
    pending
}
