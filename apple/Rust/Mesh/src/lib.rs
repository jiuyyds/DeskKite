//! EasyTier v2.6.4 for the SteedDesk Apple apps. Each Swift actor owns a
//! single instance and serializes the C calls declared in Mesh.h.
#[cfg(not(any(target_os = "ios", target_os = "macos")))]
compile_error!("Only build this crate for the Apple apps.");

mod forward;
mod stack;
#[cfg(test)]
mod tests;

use easytier::{
    common::config::{ConfigLoader, NetworkIdentity, PeerConfig, TomlConfigLoader},
    instance::instance::Instance,
};
use forward::{Forwards, Ports};
use freedesk_core::connection::DEFAULT_GATEWAY_PORT;
use serde::Deserialize;
use std::{
    ffi::{CStr, c_char},
    net::Ipv4Addr,
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
    sync::Arc,
    time::Duration,
};
pub use steeddesk_apple::*;
use tokio::runtime::{Builder, Runtime};
use tokio_smoltcp::Net;

const PUBLIC_NODES: &[&str] = &[
    "tcp://183.230.36.171:11010",
    "tcp://easytier.weiai.org.cn:11010",
    "tcp://et-cn-02.kivotos.online:11010",
    "tcp://et1.fuis.top:11010",
    "wss://et.chinokou.cn",
    "tcp://et.sumnight.top:11010",
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Configuration {
    network_name: String,
    network_secret: String,
    hostname: String,
    #[serde(rename = "ipv4CIDR")]
    ipv4_cidr: String,
    peers: Vec<String>,
    #[serde(default)]
    direct_only: bool,
}

fn target_address(address: &str) -> Result<Ipv4Addr, ()> {
    let ip: Ipv4Addr = address.parse().map_err(|_| ())?;
    mesh_address(ip).then_some(ip).ok_or(())
}

fn mesh_address(ip: Ipv4Addr) -> bool {
    match ip.octets() {
        [10, 144, 0, 0] | [10, 144, 255, 255] => false,
        [10, 144, _, _] => true,
        _ => false,
    }
}

impl Configuration {
    fn config(self) -> Option<TomlConfigLoader> {
        if self.network_name.trim().is_empty() || self.network_secret.is_empty() {
            return None;
        }
        target_address(self.ipv4_cidr.strip_suffix("/16")?).ok()?;
        let config = TomlConfigLoader::default();
        config.set_network_identity(NetworkIdentity::new(self.network_name, self.network_secret));
        config.set_hostname(Some(self.hostname));
        config.set_ipv4(Some(self.ipv4_cidr.parse().ok()?));
        let mut flags = config.get_flags();
        // Both Apple targets use EasyTier's mobile build, which waits for
        // the app to supply a device. Never supply an OS TUN descriptor, and
        // keep no_tun=false so EasyTier does not proxy arbitrary local ports.
        flags.no_tun = false;
        flags.latency_first = !self.direct_only;
        flags.p2p_only = self.direct_only;
        flags.bind_device = false;
        flags.disable_upnp = true;
        flags.disable_relay_data = true;
        flags.relay_network_whitelist.clear();
        config.set_flags(flags);
        config.set_listeners(vec![
            "tcp://0.0.0.0:0".parse().ok()?,
            "udp://0.0.0.0:0".parse().ok()?,
        ]);

        let mut peers: Vec<_> = self.peers.iter().map(String::as_str).collect();
        if peers.is_empty() {
            peers.extend_from_slice(PUBLIC_NODES);
        }
        let peers: Vec<_> = peers
            .into_iter()
            .filter_map(|url| {
                let peer = PeerConfig {
                    uri: url.parse().ok()?,
                    peer_public_key: None,
                };
                let scheme = peer.uri.scheme();
                let supported = matches!(scheme, "tcp" | "udp" | "ws" | "wss" | "wg");
                (supported
                    && peer.uri.host().is_some()
                    && (matches!(scheme, "ws" | "wss")
                        || peer.uri.port().is_some_and(|port| port > 0)))
                .then_some(peer)
            })
            .collect();
        if peers.is_empty() {
            return None;
        }
        config.set_peers(peers);
        Some(config)
    }
}

struct Mesh {
    instance: Instance,
    ip: Ipv4Addr,
    net: Arc<Net>,
    forwards: Option<Forwards>,
    hosting: Option<(Ports, tokio::task::JoinSet<()>)>,
}

impl Mesh {
    async fn start(config: TomlConfigLoader) -> Option<Self> {
        let ip = config.get_ipv4()?.address();
        let mut instance = Instance::new(config);
        #[cfg(test)]
        instance
            .get_global_ctx()
            .replace_stun_info_collector(Box::new(easytier::common::stun::StunInfoCollector::new(
                vec![],
                vec![],
                vec![],
            )));
        instance.run().await.ok()?;
        let net = Arc::new(stack::attach(&instance, ip).await);
        Some(Self {
            instance,
            ip,
            net,
            forwards: None,
            hosting: None,
        })
    }

    async fn set_hosting(&mut self, target: Option<Ports>) -> std::io::Result<()> {
        use freedesk_core::protocol::DEFAULT_STREAM_PORT;
        if self.hosting.as_ref().map(|(ports, _)| *ports) == target {
            return Ok(());
        }
        if let Some((_, mut listeners)) = self.hosting.take() {
            listeners.shutdown().await;
        }
        if let Some(ports) = target {
            if cfg!(target_os = "ios") && !self.instance.get_global_ctx().p2p_only() {
                return Err(std::io::ErrorKind::PermissionDenied.into());
            }
            if ports.gateway == 0 || ports.stream == 0 || ports.gateway == ports.stream {
                return Err(std::io::ErrorKind::InvalidInput.into());
            }
            let mut listeners = tokio::task::JoinSet::new();
            for (port, local_port) in [
                (DEFAULT_GATEWAY_PORT, ports.gateway),
                (DEFAULT_STREAM_PORT, ports.stream),
            ] {
                let listener = self.net.tcp_bind((self.ip, port).into()).await?;
                listeners.spawn(forward::receive(
                    listener,
                    local_port,
                    port == DEFAULT_STREAM_PORT,
                ));
            }
            self.hosting = Some((ports, listeners));
        }
        Ok(())
    }

    async fn route(&self, ip: Ipv4Addr) -> Option<bool> {
        let manager = self.instance.get_peer_manager();
        let (peers, _) = manager.get_msg_dst_peer_ipv4(&ip).await;
        let [peer] = peers.as_slice() else {
            return None;
        };
        if self.instance.get_global_ctx().p2p_only() {
            // EasyTier's has_directly_connected_conn excludes hole-punched
            // connections. Both kinds of live peer-map tunnel are one hop.
            let peer = manager.get_peer_map().get_peer_by_id(*peer)?;
            return peer.has_live_conns().then_some(true);
        }
        Some(manager.has_directly_connected_conn(*peer))
    }

    async fn forward(&mut self, ip: Ipv4Addr, stream: u16) -> Result<Option<(Ports, bool)>, ()> {
        if ip == self.ip || stream == 0 {
            return Err(());
        }
        let Some(direct) = self.route(ip).await else {
            return Ok(None);
        };
        if let Some(active) = &self.forwards
            && active.target == (ip, stream)
        {
            return Ok(Some((active.ports, direct)));
        }
        let forwards = Forwards::bind(&self.net, ip, stream)
            .await
            .map_err(|_| ())?;
        let ports = forwards.ports;
        self.forwards = Some(forwards);
        Ok(Some((ports, direct)))
    }
}

struct Handle {
    runtime: Runtime,
    mesh: Mesh,
}

#[unsafe(no_mangle)]
unsafe extern "C" fn dk_mesh_start(json: *const c_char) -> *mut Handle {
    catch_unwind(|| {
        if json.is_null() {
            return None;
        }
        let config: Configuration =
            serde_json::from_slice(unsafe { CStr::from_ptr(json) }.to_bytes()).ok()?;
        let runtime = Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .ok()?;
        let mesh = runtime.block_on(Mesh::start(config.config()?))?;
        Some(Box::into_raw(Box::new(Handle { runtime, mesh })))
    })
    .ok()
    .flatten()
    .unwrap_or(ptr::null_mut())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn dk_mesh_forward(
    handle: *mut Handle,
    ipv4: *const c_char,
    stream: u16,
    ports: *mut Ports,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if ipv4.is_null() {
            return -1;
        }
        let Some(handle) = (unsafe { handle.as_mut() }) else {
            return -1;
        };
        let Some(out) = (unsafe { ports.as_mut() }) else {
            return -1;
        };
        let Ok(ip) = target_address(unsafe { CStr::from_ptr(ipv4) }.to_str().unwrap_or("")) else {
            return -1;
        };
        match handle.runtime.block_on(handle.mesh.forward(ip, stream)) {
            Ok(Some((ports, direct))) => {
                *out = ports;
                if direct { 2 } else { 1 }
            }
            Ok(None) => 0,
            Err(()) => -1,
        }
    }))
    .unwrap_or(-1)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn dk_mesh_close_forwards(handle: *mut Handle) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if let Some(handle) = unsafe { handle.as_mut() } {
            handle.mesh.forwards = None;
        }
    }));
}

#[unsafe(no_mangle)]
unsafe extern "C" fn dk_mesh_has_direct_route(handle: *mut Handle, ipv4: *const c_char) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(handle) = (unsafe { handle.as_ref() }) else {
            return 0;
        };
        if ipv4.is_null() {
            return 0;
        }
        let Ok(ip) = target_address(unsafe { CStr::from_ptr(ipv4) }.to_str().unwrap_or("")) else {
            return 0;
        };
        i32::from(
            ip != handle.mesh.ip && handle.runtime.block_on(handle.mesh.route(ip)) == Some(true),
        )
    }))
    .unwrap_or(0)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn dk_mesh_set_hosting(
    handle: *mut Handle,
    enabled: i32,
    gateway: u16,
    stream: u16,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(handle) = (unsafe { handle.as_mut() }) else {
            return 0;
        };
        let target = (enabled != 0).then_some(Ports { gateway, stream });
        i32::from(
            handle
                .runtime
                .block_on(handle.mesh.set_hosting(target))
                .is_ok(),
        )
    }))
    .unwrap_or(0)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn dk_mesh_stop(handle: *mut Handle) {
    if handle.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Handle { runtime, mesh } = *unsafe { Box::from_raw(handle) };
        // EasyTier's Instance destructor schedules cleanup on the current runtime.
        runtime.block_on(async move { drop(mesh) });
        runtime.shutdown_timeout(Duration::from_secs(1));
    }));
}
