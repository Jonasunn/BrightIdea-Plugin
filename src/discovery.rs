//! Finds players the same way the original does: an mDNS browse for
//! `_http._tcp` services named BRIGHTSIGN-LWS-SERVICE (see MECHANICS.md §1).

use mdns_sd::{ServiceDaemon, ServiceEvent};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

pub const SERVICE_TYPE: &str = "_http._tcp.local.";
pub const SERVICE_NAME: &str = "BRIGHTSIGN-LWS-SERVICE";

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct FoundPlayer {
    pub ip: String,
    pub serial: String,
    pub unit_name: String,
    pub description: String,
    pub functionality: String,
}

pub enum DiscoveryMsg {
    Found(FoundPlayer),
    Finished,
    Failed(String),
}

/// Browses for `seconds` and reports each player found.
pub fn search(tx: Sender<DiscoveryMsg>, seconds: u64, wake: impl Fn() + Send + 'static) {
    thread::spawn(move || {
        let daemon = match ServiceDaemon::new() {
            Ok(d) => d,
            Err(e) => {
                let _ = tx.send(DiscoveryMsg::Failed(crate::tf!("Gat ekki leitað á netinu: {e}", "Couldn't look on the network: {e}")));
                wake();
                return;
            }
        };
        let rx = match daemon.browse(SERVICE_TYPE) {
            Ok(r) => r,
            Err(e) => {
                let _ = tx.send(DiscoveryMsg::Failed(crate::tf!("Gat ekki leitað á netinu: {e}", "Couldn't look on the network: {e}")));
                wake();
                return;
            }
        };
        let end = Instant::now() + Duration::from_secs(seconds);
        while Instant::now() < end {
            let left = end.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left.min(Duration::from_millis(500))) {
                Ok(ServiceEvent::ServiceResolved(info)) => {
                    if !info.get_fullname().to_ascii_uppercase().contains(SERVICE_NAME) {
                        continue;
                    }
                    let prop = |k: &str| {
                        info.get_property_val_str(k)
                            .or_else(|| info.get_property_val_str(&format!("_{k}")))
                            .unwrap_or("")
                            .to_string()
                    };
                    let ip = info
                        .get_addresses()
                        .iter()
                        .find(|a| a.is_ipv4())
                        .or_else(|| info.get_addresses().iter().next())
                        .map(|a| a.to_string());
                    if let Some(ip) = ip {
                        let found = FoundPlayer {
                            ip,
                            serial: prop("serialnumber"),
                            unit_name: prop("unitname"),
                            description: prop("unitdescription"),
                            functionality: prop("functionality"),
                        };
                        let _ = tx.send(DiscoveryMsg::Found(found));
                        wake();
                    }
                }
                Ok(_) => {}
                Err(_) => {}
            }
        }
        let _ = daemon.stop_browse(SERVICE_TYPE);
        let _ = daemon.shutdown();
        let _ = tx.send(DiscoveryMsg::Finished);
        wake();
    });
}
