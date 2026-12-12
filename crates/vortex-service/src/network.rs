use crate::manager::DownloadManager;
use crate::models::ManagerEvent;
use std::net::{IpAddr, UdpSocket};
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Probes the OS routing table without sending any network packet to determine
/// whether a default outbound interface is currently up and what its local IP is.
pub fn probe_outbound_local_ip() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("1.1.1.1:80").ok()?;
    socket.local_addr().ok().map(|addr| addr.ip())
}

/// Watches for OS connectivity recovery or interface switches (Wi-Fi/VPN reconnect)
/// and immediately pulses `DownloadManager::notify_network_up()` to wake `WaitingForNetwork` tasks.
pub fn spawn_network_monitor(manager: Arc<DownloadManager>, shutdown: CancellationToken) {
    tokio::spawn(async move {
        let mut prev_ip = probe_outbound_local_ip();
        let mut ticker = tokio::time::interval(Duration::from_secs(2));

        loop {
            tokio::select! {
                _ = shutdown.cancelled() => break,
                _ = ticker.tick() => {
                    let current_ip = probe_outbound_local_ip();
                    match (prev_ip, current_ip) {
                        (None, Some(_)) => {
                            manager.emit_event(ManagerEvent::NetworkStatusChanged { online: true });
                            manager.notify_network_up();
                        }
                        (Some(old), Some(new)) if old != new => {
                            // Interface / VPN IP changed: wake waiting workers immediately.
                            manager.emit_event(ManagerEvent::NetworkStatusChanged { online: true });
                            manager.notify_network_up();
                        }
                        (Some(_), None) => {
                            manager.emit_event(ManagerEvent::NetworkStatusChanged { online: false });
                        }
                        _ => {}
                    }
                    prev_ip = current_ip;
                }
            }
        }
    });
}
