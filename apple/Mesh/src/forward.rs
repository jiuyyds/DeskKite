use crate::DEFAULT_GATEWAY_PORT;
use std::{io, net::Ipv4Addr, sync::Arc, time::Duration};
use tokio::{io::copy_bidirectional, net::TcpListener, task::JoinSet, time::timeout};
use tokio_smoltcp::Net;

const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;
const MAX_CONNECTIONS: usize = 16;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Ports {
    pub gateway: u16,
    pub stream: u16,
}

pub struct Forwards {
    pub target: (Ipv4Addr, u16),
    pub ports: Ports,
    // Dropping the listeners also drops each one's set of live streams.
    _listeners: JoinSet<()>,
}

impl Forwards {
    pub async fn bind(net: &Arc<Net>, ip: Ipv4Addr, stream: u16) -> io::Result<Self> {
        let mut listeners = JoinSet::new();
        let mut ports = [0; 2];
        for (output, remote) in ports.iter_mut().zip([DEFAULT_GATEWAY_PORT, stream]) {
            let listener = TcpListener::bind((LOCAL, 0)).await?;
            *output = listener.local_addr()?.port();
            let net = net.clone();
            listeners.spawn(async move {
                let mut connections = JoinSet::new();
                while let Ok((mut socket, _)) = listener.accept().await {
                    while connections.try_join_next().is_some() {}
                    if connections.len() >= MAX_CONNECTIONS {
                        continue;
                    }
                    let net = net.clone();
                    connections.spawn(async move {
                        let connect = net.tcp_connect((ip, remote).into());
                        if let Ok(Ok(mut peer)) = timeout(Duration::from_secs(10), connect).await {
                            let _ = socket.set_nodelay(true);
                            let _ = copy_bidirectional(&mut socket, &mut peer).await;
                        }
                    });
                }
            });
        }
        Ok(Self {
            target: (ip, stream),
            ports: Ports {
                gateway: ports[0],
                stream: ports[1],
            },
            _listeners: listeners,
        })
    }
}

// Only these two smoltcp listeners can reach local services. iOS never installs
// a listener. Incoming virtual addresses are never used as native destinations.
#[cfg(target_os = "macos")]
pub async fn receive(mut listener: tokio_smoltcp::TcpListener, local_port: u16, is_stream: bool) {
    let mut connections = JoinSet::new();
    let mut owner = None;
    while let Ok((mut peer, address)) = listener.accept().await {
        while connections.try_join_next().is_some() {}
        if connections.len() >= MAX_CONNECTIONS {
            continue;
        }
        // The local WebSocket server sees only 127.0.0.1. Keep video and
        // clipboard on the same peer until the last stream connection ends.
        if is_stream {
            if !connections.is_empty() && owner != Some(address.ip()) {
                continue;
            }
            owner = Some(address.ip());
        }
        connections.spawn(async move {
            if let Ok(mut socket) = tokio::net::TcpStream::connect((LOCAL, local_port)).await {
                let _ = socket.set_nodelay(true);
                if is_stream {
                    // WebSockets end at EOF in either direction. Give the TCP
                    // stack a chance to send FIN, without retaining ownership
                    // throughout smoltcp's TIME_WAIT.
                    use tokio::io::{AsyncWriteExt, copy, split};
                    let (mut app_read, mut app_write) = socket.split();
                    let (mut mesh_read, mut mesh_write) = split(peer);
                    tokio::select! {
                        _ = copy(&mut app_read, &mut mesh_write) => {},
                        _ = copy(&mut mesh_read, &mut app_write) => {},
                    }
                    let _ = timeout(Duration::from_millis(50), mesh_write.shutdown()).await;
                } else {
                    let _ = copy_bidirectional(&mut socket, &mut peer).await;
                }
            }
        });
    }
}
