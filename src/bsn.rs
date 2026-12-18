//! Signing in to the person's BrightSign account (BSN.cloud) and reading their players.
//!
//! Values from the original (see MECHANICS.md §6): OpenID Connect at
//! https://auth.bsn.cloud, realm "bsncloud", desktop client "baconnected-desktop",
//! redirect "bacon://sso"; the token goes as a Bearer header to
//! https://api.bsn.cloud/2022/06/REST/. The sign-in uses the authorization-code
//! flow with PKCE, so no client secret is needed or stored.

use base64::Engine as _;
use rand::distributions::Alphanumeric;
use rand::Rng;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};

pub const AUTH_URL: &str = "https://auth.bsn.cloud";
pub const REALM: &str = "bsncloud";
pub const CLIENT_ID: &str = "baconnected-desktop";
pub const REDIRECT_URI: &str = "bacon://sso";
pub const API_URL: &str = "https://api.bsn.cloud/2022/06/REST/";
/// The relay that carries Diagnostic Web Server requests to a player over BSN.cloud
/// (manifest `wsRestUrl` + DwsConnector.sendWsMessage).
pub const WS_REST_URL: &str = "https://ws.bsn.cloud/rest";
const PAGE_SIZE: u32 = 100;

/// The signed-in account, shared with the worker threads so a refreshed token is seen by all.
pub type Session = std::sync::Arc<std::sync::Mutex<Option<Tokens>>>;

/// Current tokens from the session, refreshed first when they are about to run out.
pub fn session_tokens(session: &Session) -> Result<Tokens, String> {
    let mut guard = session.lock().map_err(|_| crate::i18n::t("Innskráning ekki tiltæk.", "Sign-in isn't available.").to_string())?;
    let t = guard.as_ref().ok_or(crate::i18n::t("Þú ert ekki skráð(ur) inn á BrightSign aðganginn.", "You aren't signed in to the BrightSign account."))?;
    let fresh = fresh(t)?;
    *guard = Some(fresh.clone());
    Ok(fresh)
}

/// Sends one Diagnostic Web Server request to a player through BSN.cloud, the way the
/// original reaches players on other networks:
/// PUT {wsRestUrl}/v1/sendWsMessage?destinationType=player&destinationName=<serial>
/// with body {route, method, data} and `Authorization: Bearer <token>`. Returns `data.result`.
pub fn relay(t: &Tokens, serial: &str, method: &str, route: &str, data: Option<&Value>, timeout_secs: u64) -> Result<Value, String> {
    let url = format!("{WS_REST_URL}/v1/sendWsMessage?destinationType=player&destinationName={}", encode(serial));
    let mut body = json!({ "route": route, "method": method });
    if let Some(d) = data {
        body["data"] = d.clone();
    } else if method != "GET" {
        body["data"] = json!({});
    }
    let resp = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(timeout_secs + 5))
        .build()
        .put(&url)
        .set("Authorization", &format!("Bearer {}", t.access))
        .set("Content-Type", "application/json")
        .set("Accept", "application/json")
        .send_string(&body.to_string());
    let text = match resp {
        Ok(r) => r.into_string().unwrap_or_default(),
        Err(ureq::Error::Status(401, _)) | Err(ureq::Error::Status(403, _)) => {
            return Err(crate::i18n::t("BSN.cloud hafnaði beiðninni. Skráðu þig inn aftur.", "BSN.cloud refused the request. Sign in again.").into())
        }
        // The original treats 404 from a DWS route as "this player doesn't have it".
        Err(ureq::Error::Status(404, _)) => return Err(crate::i18n::t("Spilarinn styður ekki þessa aðgerð.", "The player doesn't support this.").into()),
        Err(ureq::Error::Status(408, _)) | Err(ureq::Error::Status(504, _)) => {
            return Err(crate::i18n::t("Spilarinn svaraði ekki í gegnum BSN.cloud (er kveikt á honum?).", "The player didn't answer through BSN.cloud (is it on?).").into())
        }
        Err(ureq::Error::Status(code, r)) => {
            let body = r.into_string().unwrap_or_default();
            let msg = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| v.pointer("/data/error/message").or_else(|| v.pointer("/error/message")).or_else(|| v.get("message")).and_then(|m| m.as_str()).map(String::from));
            return Err(msg.unwrap_or_else(|| crate::tf!("BSN.cloud svaraði með villu ({code}).", "BSN.cloud answered with an error ({code}).")));
        }
        Err(e) => return Err(transport_error(e)),
    };
    let v: Value = serde_json::from_str(&text).map_err(|_| crate::i18n::t("Óvænt svar frá spilaranum í gegnum BSN.cloud.", "Unexpected answer from the player through BSN.cloud.").to_string())?;
    if let Some(m) = v.pointer("/data/error/message").or_else(|| v.pointer("/error/message")) {
        return Err(m.as_str().unwrap_or(crate::i18n::t("Villa frá spilaranum", "Error from the player")).to_string());
    }
    if let Some(status) = v.pointer("/data/status").and_then(|s| s.as_u64()) {
        if status == 404 && v.pointer("/data/result").is_none() {
            return Err(crate::i18n::t("Spilarinn styður ekki þessa aðgerð.", "The player doesn't support this.").into());
        }
        if status >= 400 && v.pointer("/data/result").is_none() {
            return Err(crate::tf!("Spilarinn svaraði með villu ({status}).", "The player answered with an error ({status})."));
        }
    }
    Ok(v.pointer("/data/result").or_else(|| v.get("result")).cloned().unwrap_or(v))
}

fn realm_url() -> String {
    format!("{AUTH_URL}/realms/{REALM}/protocol/openid-connect")
}

fn random(n: usize) -> String {
    rand::thread_rng().sample_iter(&Alphanumeric).take(n).map(char::from).collect()
}

pub fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A sign-in that has been started in the browser window.
#[derive(Clone)]
pub struct PendingLogin {
    pub url: String,
    verifier: String,
    state: String,
}

pub fn start_login() -> PendingLogin {
    let verifier = random(64);
    let state = random(24);
    let nonce = random(24);
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let url = format!(
        "{}/auth?client_id={}&redirect_uri={}&state={}&response_mode=query&response_type=code&scope=openid&nonce={}&code_challenge={}&code_challenge_method=S256",
        realm_url(),
        encode(CLIENT_ID),
        encode(REDIRECT_URI),
        state,
        nonce,
        challenge
    );
    PendingLogin { url, verifier, state }
}

#[derive(Clone)]
pub struct Tokens {
    pub access: String,
    pub refresh: String,
    pub expires_at: Instant,
    pub email: String,
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(Duration::from_secs(20)).build()
}

fn token_request(form: &[(&str, &str)]) -> Result<Tokens, String> {
    let resp = agent().post(&format!("{}/token", realm_url())).set("Accept", "application/json").send_form(form);
    let v: Value = match resp {
        Ok(r) => serde_json::from_str(&r.into_string().unwrap_or_default()).map_err(|_| crate::i18n::t("Óvænt svar frá innskráningarþjóni.", "Unexpected answer from the sign-in server.").to_string())?,
        Err(ureq::Error::Status(code, r)) => {
            let body: Value = serde_json::from_str(&r.into_string().unwrap_or_default()).unwrap_or(Value::Null);
            let msg = body.get("error_description").and_then(|x| x.as_str()).unwrap_or("");
            return Err(if code == 400 || code == 401 {
                crate::tf!("Innskráning tókst ekki. {msg}", "Sign-in failed. {msg}").trim().to_string()
            } else {
                crate::tf!("Innskráningarþjónn svaraði með villu ({code}).", "The sign-in server answered with an error ({code}).")
            });
        }
        Err(e) => return Err(transport_error(e)),
    };
    let access = v.get("access_token").and_then(|x| x.as_str()).ok_or(crate::i18n::t("Ekkert aðgangslykill barst.", "No access key arrived."))?.to_string();
    let refresh = v.get("refresh_token").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let expires = v.get("expires_in").and_then(|x| x.as_u64()).unwrap_or(300);
    let id_token = v.get("id_token").and_then(|x| x.as_str()).unwrap_or(&access).to_string();
    Ok(Tokens { email: email_of(&id_token).or_else(|| email_of(&access)).unwrap_or_default(), access, refresh, expires_at: Instant::now() + Duration::from_secs(expires) })
}

/// A plain message for a connection that never got an answer, with the technical reason after it.
pub fn transport_error(e: ureq::Error) -> String {
    let detail = e.to_string();
    let lower = detail.to_ascii_lowercase();
    let plain = if lower.contains("dns") || lower.contains("resolve") {
        crate::i18n::t("Fann ekki BSN.cloud á netinu. Er tölvan nettengd?", "Couldn't find BSN.cloud on the internet. Is the computer online?")
    } else if lower.contains("timed out") || lower.contains("timeout") {
        crate::i18n::t("BSN.cloud svaraði ekki í tæka tíð. Reyndu aftur.", "BSN.cloud didn't answer in time. Try again.")
    } else if lower.contains("certificate") || lower.contains("tls") || lower.contains("https") {
        crate::i18n::t("Örugg tenging við BSN.cloud tókst ekki (eldveggur eða vírusvörn gæti verið að trufla).", "A secure connection to BSN.cloud failed (a firewall or antivirus may be in the way).")
    } else {
        crate::i18n::t("Næ ekki sambandi við BSN.cloud. Er tölvan nettengd?", "Can't reach BSN.cloud. Is the computer online?")
    };
    format!("{plain}\n({detail})")
}

fn email_of(jwt: &str) -> Option<String> {
    let payload = jwt.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    v.get("email").or_else(|| v.get("preferred_username")).and_then(|x| x.as_str()).map(String::from)
}

/// Reads the `bacon://sso?...` address the sign-in page sent back and trades its code for tokens.
pub fn finish_login(pending: &PendingLogin, redirect: &str) -> Result<Tokens, String> {
    let query = redirect.split_once('?').map(|(_, q)| q).unwrap_or("");
    let mut code = None;
    let mut state = None;
    let mut error = None;
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        match k {
            "code" => code = Some(decode(v)),
            "state" => state = Some(decode(v)),
            "error_description" => error = Some(decode(v)),
            "error" if error.is_none() => error = Some(decode(v)),
            _ => {}
        }
    }
    if let Some(e) = error {
        return Err(crate::tf!("Innskráning tókst ekki: {e}", "Sign-in failed: {e}"));
    }
    if state.as_deref() != Some(pending.state.as_str()) {
        return Err(crate::i18n::t("Innskráningin passaði ekki. Reyndu aftur.", "The sign-in didn't match. Try again.").into());
    }
    let code = code.ok_or(crate::i18n::t("Innskráningin skilaði engum kóða.", "The sign-in returned no code."))?;
    token_request(&[
        ("grant_type", "authorization_code"),
        ("client_id", CLIENT_ID),
        ("code", &code),
        ("redirect_uri", REDIRECT_URI),
        ("code_verifier", &pending.verifier),
    ])
}

/// Returns tokens that are valid for at least 30 more seconds.
pub fn fresh(t: &Tokens) -> Result<Tokens, String> {
    if t.expires_at > Instant::now() + Duration::from_secs(30) {
        return Ok(t.clone());
    }
    if t.refresh.is_empty() {
        return Err(crate::i18n::t("Innskráningin er útrunnin. Skráðu þig inn aftur.", "The sign-in has expired. Sign in again.").into());
    }
    let mut n = token_request(&[("grant_type", "refresh_token"), ("client_id", CLIENT_ID), ("refresh_token", &t.refresh)])
        .map_err(|_| crate::i18n::t("Innskráningin er útrunnin. Skráðu þig inn aftur.", "The sign-in has expired. Sign in again.").to_string())?;
    if n.email.is_empty() {
        n.email = t.email.clone();
    }
    Ok(n)
}

pub fn logout(t: &Tokens) {
    if t.refresh.is_empty() {
        return;
    }
    let _ = agent()
        .post(&format!("{}/logout", realm_url()))
        .send_form(&[("client_id", CLIENT_ID), ("refresh_token", &t.refresh)]);
}

pub fn api(t: &Tokens, method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
    // a JSON Patch (a list of operations) must say so, or BSN.cloud answers 415
    let kind = if method == "PATCH" && body.as_ref().map(|b| b.is_array()).unwrap_or(false) { "application/json-patch+json" } else { "application/json" };
    api_as(t, method, path, body, kind)
}

/// `api` with a chosen Content-Type for the body.
pub fn api_as(t: &Tokens, method: &str, path: &str, body: Option<Value>, content_type: &str) -> Result<Value, String> {
    let req = agent()
        .request(method, &format!("{API_URL}{path}"))
        .set("Authorization", &format!("Bearer {}", t.access))
        .set("Accept", "application/json");
    let resp = match body {
        Some(b) => req.set("Content-Type", content_type).send_string(&b.to_string()),
        None => req.call(),
    };
    match resp {
        Ok(r) => {
            let text = r.into_string().unwrap_or_default();
            if text.trim().is_empty() {
                Ok(Value::Null)
            } else {
                serde_json::from_str(&text).map_err(|_| crate::i18n::t("Óvænt svar frá BSN.cloud.", "Unexpected answer from BSN.cloud.").to_string())
            }
        }
        Err(ureq::Error::Status(401, _)) | Err(ureq::Error::Status(403, _)) => {
            Err(crate::i18n::t("BSN.cloud hafnaði beiðninni. Skráðu þig inn aftur.", "BSN.cloud refused the request. Sign in again.").into())
        }
        Err(ureq::Error::Status(code, _)) => Err(crate::tf!("BSN.cloud svaraði með villu ({code}).", "BSN.cloud answered with an error ({code}).")),
        Err(e) => Err(transport_error(e)),
    }
}

/// The networks (BSN.cloud accounts) the person belongs to.
pub fn networks(t: &Tokens) -> Result<Vec<String>, String> {
    let v = api(t, "GET", "Self/Networks/", None)?;
    let list = v.as_array().cloned().or_else(|| v.get("items").and_then(|x| x.as_array()).cloned()).unwrap_or_default();
    Ok(list.iter().filter_map(|n| n.get("name").and_then(|x| x.as_str()).map(String::from)).collect())
}

/// Opens one network for this session (PUT Self/Session/Network/ {id:0, name}).
pub fn open_network(t: &Tokens, name: &str) -> Result<(), String> {
    api(t, "PUT", "Self/Session/Network/", Some(json!({ "id": 0, "name": name }))).map(|_| ())
}

#[derive(Clone, Debug, Default)]
#[allow(dead_code)]
pub struct CloudDevice {
    /// The device's id in BSN.cloud (`/id`), used to change its settings.
    pub id: String,
    pub serial: String,
    pub name: String,
    pub model: String,
    pub description: String,
    pub local_ip: Option<String>,
    pub uptime: String,
    pub last_seen: String,
    pub firmware: String,
    /// `status.health` as BSN.cloud reports it (shown as-is).
    pub health: String,
    /// The screen group it belongs to (`settings.group`, as the original's player grid shows it).
    pub group_id: String,
    pub group_name: String,
}

fn first(v: &Value, paths: &[&str]) -> String {
    paths.iter().map(|p| s(v, p)).find(|x| !x.is_empty()).unwrap_or_default()
}

fn s(v: &Value, path: &str) -> String {
    match v.pointer(path) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// All players of the open network (Devices/, paged with marker and pageSize).
/// Moves a device into another screen group, the way the original's device list does
/// (handleMoveDevicesToGroup → updateDeviceUsingPatch): PATCH Devices/<id>/ with the JSON
/// patch `[{ "op": "replace", "path": "/settings/group/id", "value": <group id> }]`.
pub fn move_device_to_group(t: &Tokens, device_id: &str, group_id: &str) -> Result<(), String> {
    let value = group_id.parse::<i64>().map(Value::from).unwrap_or_else(|_| Value::from(group_id));
    let path = format!("Devices/{}/", encode(device_id));
    let body = json!([{ "op": "replace", "path": "/settings/group/id", "value": value.clone() }]);
    match api(t, "PATCH", &path, Some(body)) {
        Ok(_) => Ok(()),
        Err(first) => {
            // if BSN.cloud won't take the patch: the device whole, with its new group (PUT)
            let mut device = api(t, "GET", &path, None).map_err(|_| first.clone())?;
            let Some(settings) = device.get_mut("settings").and_then(|s| s.as_object_mut()) else { return Err(first) };
            match settings.get_mut("group").and_then(|g| g.as_object_mut()) {
                Some(g) => {
                    g.insert("id".into(), value);
                    // the old group's name would contradict the new id
                    g.remove("name");
                }
                None => {
                    settings.insert("group".into(), json!({ "id": value }));
                }
            }
            api(t, "PUT", &path, Some(device)).map(|_| ()).map_err(|second| format!("{first} / {second}"))
        }
    }
}

/// The id of the device with this serial number (when the account's device list wasn't kept).
pub fn device_id_for_serial(t: &Tokens, serial: &str) -> Result<String, String> {
    devices(t)?
        .into_iter()
        .find(|d| d.serial == serial)
        .map(|d| d.id)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| crate::tf!("Skjárinn {serial} fannst ekki í BrightSign aðganginum.", "The screen {serial} wasn't found in the BrightSign account."))
}

pub fn devices(t: &Tokens) -> Result<Vec<CloudDevice>, String> {
    let mut out = Vec::new();
    let mut marker = String::new();
    for _ in 0..50 {
        let mut path = format!("Devices/?pageSize={PAGE_SIZE}");
        if !marker.is_empty() {
            path = format!("Devices/?marker={}&pageSize={PAGE_SIZE}", encode(&marker));
        }
        let v = api(t, "GET", &path, None)?;
        let items = v.get("items").and_then(|x| x.as_array()).cloned().or_else(|| v.as_array().cloned()).unwrap_or_default();
        for d in &items {
            let local_ip = d
                .pointer("/status/network/interfaces")
                .and_then(|x| x.as_array())
                .and_then(|ifs| {
                    ifs.iter().find_map(|i| {
                        let ip = match i.get("ip") {
                            Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str()).find(|x| !x.contains(':')).map(String::from),
                            Some(Value::String(s)) => Some(s.clone()),
                            _ => None,
                        }?;
                        let ip = ip.split('/').next().unwrap_or("").to_string();
                        if ip.is_empty() { None } else { Some(ip) }
                    })
                });
            // Field paths as the original's player grid reads them:
            // settings.name, settings.description, status.firmware.version, status.health.
            out.push(CloudDevice {
                id: s(d, "/id"),
                serial: s(d, "/serial"),
                name: first(d, &["/settings/name", "/name"]),
                model: s(d, "/model"),
                description: first(d, &["/settings/description", "/description"]),
                local_ip,
                uptime: s(d, "/status/uptime"),
                last_seen: first(d, &["/status/lastModifiedDate", "/lastModifiedDate"]),
                firmware: s(d, "/status/firmware/version"),
                health: s(d, "/status/health"),
                group_id: s(d, "/settings/group/id"),
                group_name: s(d, "/settings/group/name"),
            });
        }
        let truncated = v.get("isTruncated").and_then(|x| x.as_bool()).unwrap_or(false);
        marker = s(&v, "/nextMarker");
        if !truncated || marker.is_empty() {
            break;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_url_has_pkce() {
        let p = start_login();
        assert!(p.url.starts_with("https://auth.bsn.cloud/realms/bsncloud/protocol/openid-connect/auth?client_id=baconnected-desktop"));
        assert!(p.url.contains("redirect_uri=bacon%3A%2F%2Fsso"));
        assert!(p.url.contains("code_challenge_method=S256"));
    }

    /// Reaches the real sign-in server over HTTPS (run with `cargo test -- --ignored`).
    #[test]
    #[ignore]
    fn sign_in_server_answers_over_https() {
        let url = format!("{AUTH_URL}/realms/{REALM}/.well-known/openid-configuration");
        let body = agent().get(&url).call().expect("HTTPS to auth.bsn.cloud").into_string().unwrap();
        assert!(body.contains("token_endpoint"));
        let token = agent().post(&format!("{}/token", realm_url())).send_form(&[("grant_type", "authorization_code"), ("client_id", CLIENT_ID), ("code", "x")]);
        // A made-up code must be refused by the server (400), not fail to connect.
        assert!(matches!(token, Err(ureq::Error::Status(400, _)) | Err(ureq::Error::Status(401, _))), "{:?}", token.err().map(|e| e.to_string()));
    }

    /// The BSN.cloud relay exists and asks for a sign-in (run with `cargo test -- --ignored`).
    #[test]
    #[ignore]
    fn relay_answers_and_wants_a_token() {
        let t = Tokens { access: "not-a-token".into(), refresh: String::new(), expires_at: Instant::now(), email: String::new() };
        let r = relay(&t, "XXXX00000000", "GET", "/v1/health", None, 5);
        let e = r.err().unwrap_or_default();
        assert!(e.contains(crate::i18n::t("Skráðu þig inn aftur", "Sign in again")), "{e}");
    }

    #[test]
    fn redirect_with_wrong_state_is_refused() {
        let p = start_login();
        assert!(finish_login(&p, "bacon://sso?state=nope&code=abc").is_err());
        assert!(finish_login(&p, "bacon://sso?error=access_denied").is_err());
    }
}
