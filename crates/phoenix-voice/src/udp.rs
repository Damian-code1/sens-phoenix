use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::net::UdpSocket;

use crate::crypto::TransportCipher;
use crate::{Error, Result};

pub const DISCOVERY_LEN: usize = 74;

pub const DSCP_EF_TOS: u32 = 0xB8;

pub const DISCOVERY_WAITS: [Duration; 5] =
    [Duration::from_millis(300), Duration::from_millis(500), Duration::from_millis(800), Duration::from_millis(1200), Duration::from_millis(2000)];

static QOS: AtomicBool = AtomicBool::new(false);

pub fn set_qos(on: bool) {
    QOS.store(on, Ordering::Relaxed);
}

pub fn qos() -> bool {
    QOS.load(Ordering::Relaxed)
}

fn mark_priority(socket: &UdpSocket, v4: bool) {
    let r = if v4 {
        socket.set_tos_v4(DSCP_EF_TOS)
    } else {
        #[cfg(windows)]
        return;
        #[cfg(not(windows))]
        socket.set_tclass_v6(DSCP_EF_TOS)
    };
    if let Err(e) = r {
        tracing::warn!("voice QoS marking failed: {e}");
    }
}

pub fn discovery_request(ssrc: u32) -> [u8; DISCOVERY_LEN] {
    let mut b = [0u8; DISCOVERY_LEN];
    b[0..2].copy_from_slice(&1u16.to_be_bytes());
    b[2..4].copy_from_slice(&70u16.to_be_bytes());
    b[4..8].copy_from_slice(&ssrc.to_be_bytes());
    b
}

pub fn discovery_response(ssrc: u32, ip: &str, port: u16) -> Result<[u8; DISCOVERY_LEN]> {
    let mut b = [0u8; DISCOVERY_LEN];
    b[0..2].copy_from_slice(&2u16.to_be_bytes());
    b[2..4].copy_from_slice(&70u16.to_be_bytes());
    b[4..8].copy_from_slice(&ssrc.to_be_bytes());
    let ipb = ip.as_bytes();
    if ipb.len() > 63 {
        return Err(Error::Malformed("ip too long"));
    }
    b[8..8 + ipb.len()].copy_from_slice(ipb);
    b[72..74].copy_from_slice(&port.to_be_bytes());
    Ok(b)
}

pub fn parse_discovery_response(b: &[u8]) -> Result<(String, u16)> {
    if b.len() < DISCOVERY_LEN || u16::from_be_bytes([b[0], b[1]]) != 2 {
        return Err(Error::Malformed("ip discovery response"));
    }
    let addr = &b[8..72];
    let end = addr.iter().position(|&c| c == 0).unwrap_or(addr.len());
    let ip = std::str::from_utf8(&addr[..end]).map_err(|_| Error::Malformed("ip discovery utf8"))?;
    Ok((ip.to_string(), u16::from_be_bytes([b[72], b[73]])))
}

pub async fn source_ip(peer: SocketAddr) -> Option<IpAddr> {
    let bind: SocketAddr = if peer.is_ipv4() { ([0, 0, 0, 0], 0).into() } else { ([0u16; 8], 0).into() };
    let s = UdpSocket::bind(bind).await.ok()?;
    s.connect(peer).await.ok()?;
    s.local_addr().ok().map(|a| a.ip()).filter(|ip| !ip.is_unspecified())
}

pub struct MediaSocket {
    socket: UdpSocket,
    cipher: Option<TransportCipher>,
}

impl MediaSocket {
    pub async fn connect(server: SocketAddr) -> Result<Self> {
        let bind: SocketAddr = if server.is_ipv4() { ([0, 0, 0, 0], 0).into() } else { ([0u16; 8], 0).into() };
        let socket = UdpSocket::bind(bind).await?;
        if qos() {
            mark_priority(&socket, server.is_ipv4());
        }
        socket.connect(server).await?;
        Ok(Self { socket, cipher: None })
    }

    pub async fn discover(&self, ssrc: u32) -> Result<(String, u16)> {
        let req = discovery_request(ssrc);
        let mut buf = [0u8; 128];
        for wait in DISCOVERY_WAITS {
            if let Err(e) = self.socket.send(&req).await {
                tracing::debug!(error = %e, "voice: ip discovery send failed");
            }
            let answer = async {
                loop {
                    match self.socket.recv(&mut buf).await {
                        Ok(n) => {
                            if let Ok(v) = parse_discovery_response(&buf[..n]) {
                                return v;
                            }
                        }
                        Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                    }
                }
            };
            if let Ok(v) = tokio::time::timeout(wait, answer).await {
                return Ok(v);
            }
        }
        Err(Error::Timeout("ip discovery"))
    }

    pub async fn route_changed(&self) -> bool {
        let (Ok(peer), Ok(local)) = (self.socket.peer_addr(), self.socket.local_addr()) else { return false };
        peer.is_ipv4() && source_ip(peer).await.is_some_and(|ip| ip != local.ip())
    }

    pub fn set_cipher(&mut self, c: TransportCipher) {
        self.cipher = Some(c);
    }

    pub async fn send_rtp(&mut self, packet: &[u8]) -> Result<()> {
        let c = self.cipher.as_mut().ok_or(Error::Protocol("no session description yet".into()))?;
        let enc = c.encrypt_rtp(packet)?;
        self.socket.send(&enc).await?;
        Ok(())
    }

    pub async fn send_rtcp(&mut self, packet: &[u8]) -> Result<()> {
        let c = self.cipher.as_mut().ok_or(Error::Protocol("no session description yet".into()))?;
        let enc = c.encrypt_rtcp(packet)?;
        self.socket.send(&enc).await?;
        Ok(())
    }

    pub async fn recv(&self) -> Result<Incoming> {
        let mut buf = vec![0u8; 2048];
        let n = self.socket.recv(&mut buf).await?;
        buf.truncate(n);
        classify_and_decrypt(self.cipher.as_ref(), &buf)
    }
}

#[derive(Debug)]
pub enum Incoming {
    Rtp(Vec<u8>),
    Rtcp(Vec<u8>),
}

pub fn classify_and_decrypt(cipher: Option<&TransportCipher>, buf: &[u8]) -> Result<Incoming> {
    let c = cipher.ok_or(Error::Protocol("no session description yet".into()))?;
    if buf.len() < 2 || buf[0] >> 6 != 2 {
        return Err(Error::Malformed("not rtp/rtcp"));
    }
    if (192..=223).contains(&buf[1]) {
        Ok(Incoming::Rtcp(c.decrypt_rtcp(buf)?))
    } else {
        Ok(Incoming::Rtp(c.decrypt_rtp(buf)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_roundtrip() {
        let r = discovery_response(42, "203.0.113.7", 50004).unwrap();
        assert_eq!(parse_discovery_response(&r).unwrap(), ("203.0.113.7".into(), 50004));
        let q = discovery_request(42);
        assert_eq!(&q[..8], &[0, 1, 0, 70, 0, 0, 0, 42]);
    }

    #[tokio::test]
    async fn discovery_against_local_server() {
        let srv = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = srv.local_addr().unwrap();
        tokio::spawn(async move {
            let mut b = [0u8; 128];
            if let Ok((n, from)) = srv.recv_from(&mut b).await {
                assert_eq!(n, DISCOVERY_LEN);
                let ssrc = u32::from_be_bytes([b[4], b[5], b[6], b[7]]);
                let r = discovery_response(ssrc, &from.ip().to_string(), from.port()).unwrap();
                let _ = srv.send_to(&r, from).await;
            }
        });
        let s = MediaSocket::connect(addr).await.unwrap();
        let (ip, _port) = s.discover(7).await.unwrap();
        assert_eq!(ip, "127.0.0.1");
    }

    #[tokio::test]
    async fn discovery_survives_a_lost_request_and_stray_packets() {
        let srv = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = srv.local_addr().unwrap();
        tokio::spawn(async move {
            let mut b = [0u8; 128];
            let _ = srv.recv_from(&mut b).await;
            let (_, from) = srv.recv_from(&mut b).await.unwrap();
            let _ = srv.send_to(&[0x80, 0x78, 1, 2], from).await;
            let r = discovery_response(7, &from.ip().to_string(), from.port()).unwrap();
            let _ = srv.send_to(&r, from).await;
        });
        let s = MediaSocket::connect(addr).await.unwrap();
        let t = std::time::Instant::now();
        assert_eq!(s.discover(7).await.unwrap().0, "127.0.0.1");
        assert!(t.elapsed() < Duration::from_millis(900), "one lost packet cost {:?}", t.elapsed());
    }

    #[tokio::test]
    async fn an_unreachable_port_is_a_timeout_and_not_a_socket_error() {
        let gone = UdpSocket::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap();
        let s = MediaSocket::connect(gone).await.unwrap();
        assert!(matches!(s.discover(7).await, Err(Error::Timeout("ip discovery"))));
    }

    #[tokio::test]
    async fn a_stable_network_is_not_a_route_change() {
        let s = MediaSocket::connect("127.0.0.1:9".parse().unwrap()).await.unwrap();
        assert!(!s.route_changed().await);
        assert_eq!(source_ip("127.0.0.1:9".parse().unwrap()).await, Some(IpAddr::from([127, 0, 0, 1])));
    }

    #[tokio::test]
    async fn qos_marks_the_media_socket_expedited() {
        set_qos(true);
        let s = MediaSocket::connect("127.0.0.1:9".parse().unwrap()).await.unwrap();
        assert_eq!(s.socket.tos_v4().unwrap(), DSCP_EF_TOS);
        set_qos(false);
    }
}
