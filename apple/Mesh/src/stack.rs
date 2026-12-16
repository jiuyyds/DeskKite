//! The application is EasyTier's IP endpoint. There is no kernel route, SOCKS
//! endpoint or native TCP fallback when the remote peer is offline.
use easytier::{
    instance::instance::Instance,
    peers::PeerPacketFilter,
    tunnel::packet_def::{PacketType, ZCPacket},
};
use futures::{Sink, Stream, StreamExt, channel::mpsc};
use std::{
    io,
    net::Ipv4Addr,
    pin::Pin,
    task::{Context, Poll},
};
use tokio_smoltcp::{
    Net, NetConfig,
    device::AsyncDevice,
    smoltcp::{
        iface::Config,
        phy::{DeviceCapabilities, Medium},
        wire::{HardwareAddress, IpCidr, IpProtocol, Ipv4Packet},
    },
};

struct Incoming {
    local: Ipv4Addr,
    packets: tokio::sync::mpsc::Sender<Vec<u8>>,
}

#[async_trait::async_trait]
impl PeerPacketFilter for Incoming {
    async fn try_process_packet_from_peer(&self, packet: ZCPacket) -> Option<ZCPacket> {
        let header = packet.peer_manager_header()?;
        if header.packet_type != PacketType::Data as u8 {
            return Some(packet);
        }
        if !header.is_encrypted() && !header.is_compressed() && !header.is_not_send_to_tun() {
            let ip = Ipv4Packet::new_checked(packet.payload()).ok()?;
            if ip.version() == 4
                && ip.next_header() == IpProtocol::Tcp
                && ip.dst_addr() == self.local
                && ip.src_addr() != self.local
                && crate::mesh_address(ip.src_addr())
            {
                // Do not stall EasyTier's peer/control plane on TCP congestion.
                let _ = self.packets.try_send(packet.payload().to_vec());
            }
        }
        None
    }
}

struct Device {
    rx: tokio::sync::mpsc::Receiver<Vec<u8>>,
    tx: mpsc::Sender<Vec<u8>>,
    caps: DeviceCapabilities,
}

impl AsyncDevice for Device {
    fn capabilities(&self) -> &DeviceCapabilities {
        &self.caps
    }
}

impl Stream for Device {
    type Item = io::Result<Vec<u8>>;
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.rx.poll_recv(cx).map(|p| p.map(Ok))
    }
}

impl Sink<Vec<u8>> for Device {
    type Error = io::Error;
    fn poll_ready(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.tx.poll_ready(cx).map_err(io::Error::other)
    }
    fn start_send(mut self: Pin<&mut Self>, item: Vec<u8>) -> io::Result<()> {
        self.tx.start_send(item).map_err(io::Error::other)
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_close(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.tx.close_channel();
        Poll::Ready(Ok(()))
    }
}

pub async fn attach(instance: &Instance, ip: Ipv4Addr) -> Net {
    let peers = instance.get_peer_manager();
    let (incoming, rx) = tokio::sync::mpsc::channel(512);
    peers
        .add_packet_process_pipeline(Box::new(Incoming {
            local: ip,
            packets: incoming,
        }))
        .await;
    let (tx, mut outgoing) = mpsc::channel::<Vec<u8>>(512);
    tokio::spawn(async move {
        while let Some(bytes) = outgoing.next().await {
            if let Ok(packet) = Ipv4Packet::new_checked(bytes.as_slice()) {
                let dst = packet.dst_addr().into();
                let _ = peers
                    .send_msg_by_ip(ZCPacket::new_with_payload(&bytes), dst, true)
                    .await;
            }
        }
    });

    let mut caps = DeviceCapabilities::default();
    caps.medium = Medium::Ip;
    caps.max_transmission_unit = 1284; // EasyTier's user-space TCP MTU.
    let mut interface = Config::new(HardwareAddress::Ip);
    interface.random_seed = rand::random();
    let mut config = NetConfig::new(interface, IpCidr::new(ip.into(), 16), vec![]);
    config.buffer_size.tcp_rx_size = 256 * 1024;
    config.buffer_size.tcp_tx_size = 256 * 1024;
    Net::new(Device { rx, tx, caps }, config)
}
