//! Public RustDesk browser login. No endpoint, HTML or redirect is supplied by the UI.
//! Keep response bodies and request errors (which may contain a query code) out of logs.
use reqwest::blocking::{Client, Response};
use serde_json::{json, Value};
use std::{io::Read, time::Duration};
use url::Url;

pub(super) const API: &str = "https://admin.rustdesk.com";
const CALLBACK: &str = "https://admin.rustdesk.com/api/oidc/callback";
const MAX_RESPONSE: u64 = 64 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Provider {
    Google,
    Github,
    Microsoft,
}

impl Provider {
    pub(super) fn parse(op: &str) -> Option<Self> {
        match op {
            "google" => Some(Self::Google),
            "github" => Some(Self::Github),
            "microsoft" => Some(Self::Microsoft),
            _ => None,
        }
    }

    fn details(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Google => ("google", "accounts.google.com", "/o/oauth2/v2/auth"),
            Self::Github => ("github", "github.com", "/login/oauth/authorize"),
            Self::Microsoft => (
                "microsoft",
                "login.microsoftonline.com",
                "/common/oauth2/v2.0/authorize",
            ),
        }
    }

    fn validate(self, input: &str) -> Option<Url> {
        if input.len() > 8192 || input.bytes().any(|b| b <= 32 || b == 127 || b == b'\\') {
            return None;
        }
        let url = Url::parse(input).ok()?;
        let (_, host, path) = self.details();
        if url.scheme() != "https"
            || url.host_str() != Some(host)
            || url.port().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
            || url.path() != path
        {
            return None;
        }
        // Never allow a second callback, a different origin, or an implicit token response.
        let field = |key: &str| {
            let mut values = url.query_pairs().filter(|(k, _)| k == key);
            let value = values.next()?.1.into_owned();
            if value.is_empty() || values.next().is_some() {
                None
            } else {
                Some(value)
            }
        };
        if field("redirect_uri").as_deref() != Some(CALLBACK)
            || field("response_type").as_deref() != Some("code")
            || field("client_id").is_none()
            || field("state").is_none()
        {
            return None;
        }
        Some(url)
    }
}

pub(super) struct Challenge {
    pub url: Url,
    pub code: String,
}

pub(super) enum Poll {
    Pending,
    Token(String),
    Verification,
    Failed,
}

fn body(response: Response) -> Option<Value> {
    if !response.status().is_success()
        || response
            .content_length()
            .map_or(false, |n| n > MAX_RESPONSE)
    {
        return None;
    }
    let mut bytes = vec![];
    response
        .take(MAX_RESPONSE + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_RESPONSE {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

pub(super) fn parse_challenge(op: Provider, data: &Value) -> Option<Challenge> {
    if data.get("error").is_some() {
        return None;
    }
    let code = data["code"].as_str()?;
    if code.is_empty() || code.len() > 512 || !code.bytes().all(|b| b.is_ascii_graphic()) {
        return None;
    }
    Some(Challenge {
        url: op.validate(data["url"].as_str()?)?,
        code: code.to_owned(),
    })
}

pub(super) fn parse_query(data: &Value) -> Poll {
    if let Some(error) = data.get("error") {
        return if error
            .as_str()
            .map_or(false, |s| s.contains("No authed oidc is found"))
        {
            Poll::Pending
        } else {
            Poll::Failed
        };
    }
    match (data["type"].as_str(), data["access_token"].as_str()) {
        (Some("access_token"), Some(t))
            if !t.is_empty() && t.len() <= 8192 && t.bytes().all(|b| b.is_ascii_graphic()) =>
        {
            Poll::Token(t.to_owned())
        }
        (Some("email_check" | "tfa_check"), _) => Poll::Verification,
        _ => Poll::Failed,
    }
}

pub(super) fn client(version: &str) -> Option<Client> {
    Client::builder()
        .use_rustls_tls()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(format!("MegaRustDesk/{version}"))
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(15))
        .build()
        .ok()
}

pub(super) fn begin(
    http: &Client,
    op: Provider,
    id: &str,
    uuid: &str,
    device: Value,
) -> Option<Challenge> {
    let resp = http.post(format!("{API}/api/oidc/auth"))
        .json(&json!({"op": op.details().0, "id": id, "uuid": uuid, "deviceInfo": device, "apiDomain": API}))
        .send().ok()?;
    parse_challenge(op, &body(resp)?)
}

pub(super) fn poll(http: &Client, code: &str, id: &str, uuid: &str) -> Poll {
    let resp = http
        .get(format!("{API}/api/oidc/auth-query"))
        .query(&[("code", code), ("id", id), ("uuid", uuid)])
        .send();
    match resp {
        Ok(resp) if resp.status().is_server_error() => Poll::Pending,
        Ok(resp) => body(resp).as_ref().map_or(Poll::Failed, parse_query),
        Err(e) if e.is_timeout() || e.is_connect() => Poll::Pending,
        Err(_) => Poll::Failed,
    }
}

// Transient errors never revoke a local credential.
pub(super) fn invalid_token(http: &Client, token: &str, id: &str, uuid: &str) -> bool {
    let resp = http
        .post(format!("{API}/api/currentUser"))
        .bearer_auth(token)
        .json(&json!({"id": id, "uuid": uuid}))
        .send();
    match resp {
        Ok(r) if r.status().as_u16() == 401 => true,
        Ok(r) => body(r).map_or(false, |data| data["error"] == "Invalid token"),
        Err(_) => false,
    }
}

pub(super) fn logout(http: &Client, token: &str, id: &str, uuid: &str) -> bool {
    let response = http
        .post(format!("{API}/api/logout"))
        .bearer_auth(token)
        .json(&json!({"id": id, "uuid": uuid}))
        .send();
    match response {
        Ok(r) if r.status().as_u16() == 204 || r.status().as_u16() == 401 => true,
        Ok(r) if r.status().is_success() => {
            let mut bytes = vec![];
            r.take(MAX_RESPONSE + 1).read_to_end(&mut bytes).is_ok()
                && bytes.len() as u64 <= MAX_RESPONSE
                && (bytes.is_empty()
                    || serde_json::from_slice::<Value>(&bytes)
                        .map_or(false, |data| data.get("error").is_none()))
        }
        _ => false,
    }
}
