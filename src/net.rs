//! Talking to BrightSign players over the local network.
//!
//! Ports, routes and the digest scheme are listed in MECHANICS.md:
//! DWS REST API on port 80 under /api/v1 (display control, reboot, snapshot)
//! and the Local Web Server on port 8080 (/v2/device/..., /GetID).

use md5::{Digest as _, Md5};
use serde_json::Value;
use sha2::Sha256;
use std::collections::HashMap;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::time::Duration;

pub const DWS_PORT: u16 = 80;
pub const LWS_PORT: u16 = 8080;
pub const UDP_PORT: u16 = 5000;

#[derive(Clone, Debug)]
pub struct Credentials {
    pub user: String,
    pub password: String,
}

fn agent(timeout_secs: u64) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(timeout_secs))
        .redirects(0)
        .build()
}

/// Parses `Digest realm="x", nonce="y", qop="auth"` into a map.
fn parse_challenge(header: &str) -> Option<HashMap<String, String>> {
    let lower = header.to_ascii_lowercase();
    let start = lower.find("digest")?;
    let rest = &header[start + 6..];
    let mut map = HashMap::new();
    let mut chars = rest.chars().peekable();
    loop {
        // skip separators
        while matches!(chars.peek(), Some(c) if *c == ',' || c.is_whitespace()) {
            chars.next();
        }
        let mut key = String::new();
        while let Some(&c) = chars.peek() {
            if c == '=' || c == ',' {
                break;
            }
            key.push(c);
            chars.next();
        }
        if key.trim().is_empty() {
            break;
        }
        if chars.peek() != Some(&'=') {
            break;
        }
        chars.next();
        let mut value = String::new();
        if chars.peek() == Some(&'"') {
            chars.next();
            while let Some(c) = chars.next() {
                if c == '"' {
                    break;
                }
                value.push(c);
            }
        } else {
            while let Some(&c) = chars.peek() {
                if c == ',' {
                    break;
                }
                value.push(c);
                chars.next();
            }
        }
        map.insert(key.trim().to_ascii_lowercase(), value.trim().to_string());
    }
    if map.contains_key("realm") && map.contains_key("nonce") {
        Some(map)
    } else {
        None
    }
}

fn hash(algorithm: &str, input: &str) -> String {
    if algorithm.eq_ignore_ascii_case("SHA-256") {
        let mut h = Sha256::new();
        h.update(input.as_bytes());
        hex(&h.finalize())
    } else {
        let mut h = Md5::new();
        h.update(input.as_bytes());
        hex(&h.finalize())
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Builds the Authorization header the same way the original does:
/// qop=auth, nc=0001, a random cnonce, MD5 unless the player asks for SHA-256.
fn digest_header(challenge: &HashMap<String, String>, method: &str, uri: &str, creds: &Credentials) -> String {
    let realm = challenge.get("realm").cloned().unwrap_or_default();
    let nonce = challenge.get("nonce").cloned().unwrap_or_default();
    let algorithm = challenge.get("algorithm").cloned().unwrap_or_else(|| "MD5".into());
    let qop_auth = challenge
        .get("qop")
        .map(|q| q.split(',').any(|p| p.trim() == "auth"))
        .unwrap_or(false);
    let cnonce: String = format!("{:016x}", rand::random::<u64>());
    let nc = "00000001";
    let ha1 = hash(&algorithm, &format!("{}:{}:{}", creds.user, realm, creds.password));
    let ha2 = hash(&algorithm, &format!("{method}:{uri}"));
    let response = if qop_auth {
        hash(&algorithm, &format!("{ha1}:{nonce}:{nc}:{cnonce}:auth:{ha2}"))
    } else {
        hash(&algorithm, &format!("{ha1}:{nonce}:{ha2}"))
    };
    let mut parts = vec![
        format!("username=\"{}\"", creds.user),
        format!("realm=\"{realm}\""),
        format!("nonce=\"{nonce}\""),
        format!("uri=\"{uri}\""),
        format!("algorithm={algorithm}"),
        format!("response=\"{response}\""),
    ];
    if qop_auth {
        parts.push("qop=auth".into());
        parts.push(format!("nc={nc}"));
        parts.push(format!("cnonce=\"{cnonce}\""));
    }
    if let Some(opaque) = challenge.get("opaque") {
        parts.push(format!("opaque=\"{opaque}\""));
    }
    format!("Digest {}", parts.join(", "))
}

fn path_of(url: &str) -> String {
    let without_scheme = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    match without_scheme.find('/') {
        Some(i) => without_scheme[i..].to_string(),
        None => "/".into(),
    }
}

fn friendly_error(err: ureq::Error) -> String {
    match err {
        ureq::Error::Status(401, _) | ureq::Error::Status(403, _) => {
            crate::i18n::t("Rangt lykilorð. Sjálfgefið lykilorð er raðnúmer spilarans.", "Wrong password. The default password is the player's serial number.").into()
        }
        ureq::Error::Status(404, _) => crate::i18n::t("Spilarinn styður ekki þessa aðgerð.", "The player doesn't support this.").into(),
        ureq::Error::Status(code, _) => crate::tf!("Spilarinn svaraði með villu ({code}).", "The player answered with an error ({code})."),
        ureq::Error::Transport(t) => {
            let s = t.to_string();
            if s.contains("timed out") || s.contains("Timeout") {
                crate::i18n::t("Spilarinn svarar ekki (tími rann út).", "The player doesn't answer (timed out).").into()
            } else {
                crate::i18n::t("Næ ekki sambandi við spilarann.", "Can't reach the player.").into()
            }
        }
    }
}

/// One HTTP request with Digest authentication (retried once after the 401 challenge).
pub fn request(method: &str, url: &str, creds: Option<&Credentials>, body: Option<&Value>, timeout_secs: u64) -> Result<String, String> {
    let agent = agent(timeout_secs);
    let send = |auth: Option<String>| {
        let mut req = agent.request(method, url).set("Accept", "application/json");
        if let Some(a) = auth {
            req = req.set("Authorization", &a);
        }
        match body {
            Some(b) => req.set("Content-Type", "application/json").send_string(&b.to_string()),
            None => req.call(),
        }
    };
    match send(None) {
        Ok(resp) => resp.into_string().map_err(|e| e.to_string()),
        Err(ureq::Error::Status(401, resp)) => {
            let Some(creds) = creds else {
                return Err(crate::i18n::t("Spilarinn bað um lykilorð.", "The player asked for a password.").into());
            };
            let challenge = resp
                .all("www-authenticate")
                .into_iter()
                .find_map(parse_challenge)
                .ok_or_else(|| crate::i18n::t("Spilarinn sendi óþekkta auðkenningu.", "The player sent an unknown authentication.").to_string())?;
            let header = digest_header(&challenge, method, &path_of(url), creds);
            match send(Some(header)) {
                Ok(resp) => resp.into_string().map_err(|e| e.to_string()),
                Err(e) => Err(friendly_error(e)),
            }
        }
        Err(e) => Err(friendly_error(e)),
    }
}

/// Calls a DWS route (e.g. `/v1/display-control/brightness`) and returns `data.result`.
pub fn dws(ip: &str, method: &str, route: &str, creds: &Credentials, body: Option<&Value>, timeout_secs: u64) -> Result<Value, String> {
    let url = format!("http://{}/api{}", host(ip, DWS_PORT), route);
    let text = request(method, &url, Some(creds), body, timeout_secs)?;
    let v: Value = serde_json::from_str(&text).map_err(|_| crate::i18n::t("Óvænt svar frá spilaranum.", "Unexpected answer from the player.").to_string())?;
    if let Some(err) = v.pointer("/data/error/message").or_else(|| v.pointer("/error/message")) {
        return Err(err.as_str().unwrap_or(crate::i18n::t("Villa frá spilaranum", "Error from the player")).to_string());
    }
    Ok(v.pointer("/data/result").or_else(|| v.get("result")).cloned().unwrap_or(v))
}

/// Calls a Local Web Server route on port 8080 and parses JSON.
pub fn lws_json(ip: &str, route: &str, creds: Option<&Credentials>) -> Result<Value, String> {
    let url = format!("http://{}{}", host(ip, LWS_PORT), route);
    let text = request("GET", &url, creds, None, 4)?;
    serde_json::from_str(&text).map_err(|_| crate::i18n::t("Óvænt svar frá spilaranum.", "Unexpected answer from the player.").to_string())
}

pub fn lws_get(ip: &str, route: &str) -> Result<String, String> {
    let url = format!("http://{}{}", host(ip, LWS_PORT), route);
    request("GET", &url, None, None, 4)
}

fn host(ip: &str, port: u16) -> String {
    if ip.contains(':') && !ip.starts_with('[') {
        format!("[{ip}]:{port}")
    } else {
        format!("{ip}:{port}")
    }
}

/// Quick check whether the player answers on its web ports.
pub fn reachable(ip: &str) -> bool {
    for port in [DWS_PORT, LWS_PORT] {
        if let Ok(mut addrs) = host(ip, port).to_socket_addrs() {
            if let Some(addr) = addrs.next() {
                if TcpStream::connect_timeout(&addr, Duration::from_millis(1200)).is_ok() {
                    return true;
                }
            }
        }
    }
    false
}

/// Sends a text command to the presentation's UDP port (5000 by default).
pub fn send_udp(ip: &str, text: &str) -> Result<(), String> {
    let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    let _ = sock.set_broadcast(true);
    let addr: SocketAddr = host(ip, UDP_PORT)
        .to_socket_addrs()
        .map_err(|_| crate::i18n::t("Ógild IP-tala", "Invalid IP address").to_string())?
        .next()
        .ok_or(crate::i18n::t("Ógild IP-tala", "Invalid IP address"))?;
    sock.send_to(text.as_bytes(), addr).map_err(|e| e.to_string())?;
    Ok(())
}

/// Reads a field out of an XML answer such as /GetID (`<unitName>..</unitName>`).
pub fn xml_field(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let s = xml.find(&open)? + open.len();
    let e = xml[s..].find(&close)? + s;
    Some(xml[s..e].trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc2617_example() {
        // RFC 2617 section 3.5 example without qop-less shortcut.
        let mut ch = HashMap::new();
        ch.insert("realm".into(), "testrealm@host.com".into());
        ch.insert("nonce".into(), "dcd98b7102dd2f0e8b11d0f600bfb0c093".into());
        let creds = Credentials { user: "Mufasa".into(), password: "Circle Of Life".into() };
        let h = digest_header(&ch, "GET", "/dir/index.html", &creds);
        assert!(h.contains("670fd8c2df070c60b045671b8b24ff02"));
    }

    #[test]
    fn parses_challenge() {
        let c = parse_challenge(r#"Digest realm="BrightSign", nonce="abc", qop="auth", algorithm=MD5"#).unwrap();
        assert_eq!(c["realm"], "BrightSign");
        assert_eq!(c["qop"], "auth");
        assert_eq!(c["algorithm"], "MD5");
    }
}
