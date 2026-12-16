use std::sync::Arc;

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(super) fn online(state: u32) -> Option<bool> {
    match state {
        50.. => Some(true),
        10 | 20 | 30 => Some(false),
        _ => None,
    }
}

#[cfg(not(target_os = "linux"))]
const ROUTE_POLL: std::time::Duration = std::time::Duration::from_secs(2);
#[cfg(not(target_os = "linux"))]
const ROUTE_PROBE: (std::net::Ipv4Addr, u16) = (std::net::Ipv4Addr::new(162, 159, 128, 233), 443);

#[cfg(not(target_os = "linux"))]
async fn source_ip() -> Option<std::net::IpAddr> {
    let s = tokio::net::UdpSocket::bind((std::net::Ipv4Addr::UNSPECIFIED, 0)).await.ok()?;
    s.connect(ROUTE_PROBE).await.ok()?;
    s.local_addr().ok().map(|a| a.ip()).filter(|ip| !ip.is_unspecified())
}

#[cfg_attr(target_os = "linux", allow(dead_code))]
pub(super) fn route_event<T: PartialEq>(last: &mut Option<T>, now: Option<T>) -> Option<bool> {
    if *last == now {
        return None;
    }
    *last = now;
    Some(last.is_some())
}

#[cfg(not(target_os = "linux"))]
pub(super) fn watch(inner: &Arc<super::Inner>) {
    static WATCH: std::sync::Once = std::sync::Once::new();
    WATCH.call_once(|| {
        let inner = inner.clone();
        tokio::spawn(async move {
            let mut last = source_ip().await;
            loop {
                tokio::time::sleep(ROUTE_POLL).await;
                let Some(up) = route_event(&mut last, source_ip().await) else { continue };
                tracing::info!(up, "network route changed");
                if let Some(s) = inner.session.lock().clone() {
                    let _ = s.gateway.network_changed(up);
                }
            }
        });
    });
}

#[cfg(target_os = "linux")]
pub(super) fn watch(inner: &Arc<super::Inner>) {
    static WATCH: std::sync::Once = std::sync::Once::new();
    WATCH.call_once(|| {
        let inner = inner.clone();
        let _ = std::thread::Builder::new().name("net-watch".into()).spawn(move || {
            let on = move |up: bool| {
                if let Some(s) = inner.session.lock().clone() {
                    let _ = s.gateway.network_changed(up);
                }
            };
            if let Err(e) = zbus::block_on(run(&on)) {
                tracing::info!("no network state notifier: {e}");
            }
        });
    });
}

#[cfg(target_os = "linux")]
async fn run(on: &dyn Fn(bool)) -> zbus::Result<()> {
    use futures::StreamExt;
    let conn = zbus::Connection::system().await?;
    let proxy = zbus::Proxy::new(&conn, "org.freedesktop.NetworkManager", "/org/freedesktop/NetworkManager", "org.freedesktop.NetworkManager").await?;
    let mut changes = proxy.receive_signal("StateChanged").await?;
    let mut last = None;
    while let Some(m) = changes.next().await {
        let Some(up) = m.body().deserialize::<u32>().ok().and_then(online) else { continue };
        if last.replace(up) != Some(up) {
            on(up);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{online, route_event};

    #[test]
    fn only_a_different_route_is_reported() {
        let mut last = Some("wifi");
        assert_eq!(route_event(&mut last, Some("wifi")), None);
        assert_eq!(route_event(&mut last, Some("ethernet")), Some(true));
        assert_eq!(route_event(&mut last, None), Some(false));
        assert_eq!(route_event(&mut last, None), None);
        assert_eq!(route_event(&mut last, Some("wifi")), Some(true));
    }

    #[test]
    fn network_manager_states_map_to_online_and_offline() {
        assert_eq!(online(70), Some(true));
        assert_eq!(online(50), Some(true));
        assert_eq!(online(40), None);
        assert_eq!(online(20), Some(false));
        assert_eq!(online(10), Some(false));
        assert_eq!(online(0), None);
    }
}
