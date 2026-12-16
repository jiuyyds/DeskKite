use super::*;

#[test]
fn reject_external_targets() {
    assert!(target_address("127.0.0.1").is_err());
    assert!(target_address("192.168.1.1").is_err());
    assert!(target_address("8.8.8.8").is_err());
}

fn local_config(id: u8) -> TomlConfigLoader {
    local_config_with_policy(id, false)
}

fn local_config_with_policy(id: u8, direct_only: bool) -> TomlConfigLoader {
    let input = serde_json::json!({
        "networkName": "desk-mesh-test",
        "networkSecret": "local-tests-only",
        "hostname": format!("node-{id}"),
        "ipv4CIDR": format!("10.144.252.{id}/16"),
        "peers": [],
        "directOnly": direct_only,
    });
    let config = serde_json::from_value::<Configuration>(input)
        .unwrap()
        .config()
        .unwrap();
    config.set_listeners(vec!["tcp://127.0.0.1:0".parse().unwrap()]);
    config.set_peers(vec![]);
    let mut flags = config.get_flags();
    flags.disable_tcp_hole_punching = true;
    flags.disable_udp_hole_punching = true;
    flags.enable_ipv6 = false;
    flags.disable_p2p = true;
    config.set_flags(flags);
    config
}

#[test]
fn apple_config_keeps_native_proxy_and_tun_off() {
    let config = local_config(1);
    assert!(!config.get_flags().no_tun);
    assert!(config.get_flags().enable_encryption);
    assert!(!config.get_flags().p2p_only);
    assert!(config.get_proxy_cidrs().is_empty());
    assert!(config.get_socks5_portal().is_none());
    let direct = local_config_with_policy(1, true);
    assert!(direct.get_flags().p2p_only);
    assert!(!direct.get_flags().latency_first);
    assert!(direct.get_flags().enable_encryption);
}

#[cfg(target_os = "macos")]
async fn loopback_peer(host: &Mesh) -> PeerConfig {
    loop {
        if let Some(uri) = host
            .instance
            .get_global_ctx()
            .get_running_listeners()
            .into_iter()
            .find(|uri| uri.scheme() == "tcp")
        {
            return PeerConfig {
                uri,
                peer_public_key: None,
            };
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[cfg(target_os = "macos")]
async fn route(client: &mut Mesh, host: &Mesh, port: u16) -> Ports {
    loop {
        if let Some(ports) = client.forward(host.ip, port).await.unwrap() {
            return ports.0;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn mesh_routes_gateway_and_stream_only_when_hosting() {
    use freedesk_core::protocol::DEFAULT_STREAM_PORT;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
        time::timeout,
    };

    timeout(Duration::from_secs(15), async {
        let local = Ipv4Addr::LOCALHOST;
        let gateway = TcpListener::bind((local, 0)).await.unwrap();
        let stream = TcpListener::bind((local, 0)).await.unwrap();
        let destinations = Ports {
            gateway: gateway.local_addr().unwrap().port(),
            stream: stream.local_addr().unwrap().port(),
        };
        let mut host = Mesh::start(local_config(1)).await.unwrap();
        let controller = local_config(2);
        controller.set_peers(vec![loopback_peer(&host).await]);
        let mut client = Mesh::start(controller).await.unwrap();
        assert!(
            client
                .forward(client.ip, DEFAULT_STREAM_PORT)
                .await
                .is_err()
        );
        let ports = route(&mut client, &host, DEFAULT_STREAM_PORT).await;
        assert!(
            client
                .forward(host.ip, DEFAULT_STREAM_PORT)
                .await
                .unwrap()
                .unwrap()
                .1
        );
        let blocked = client
            .net
            .tcp_connect((host.ip, DEFAULT_GATEWAY_PORT).into())
            .await;
        assert!(blocked.is_err());
        host.set_hosting(Some(destinations)).await.unwrap();
        for (listener, port) in [(&gateway, ports.gateway), (&stream, ports.stream)] {
            let mut socket = TcpStream::connect((local, port)).await.unwrap();
            let (mut service, addr) = listener.accept().await.unwrap();
            assert!(addr.ip().is_loopback());
            socket.write_all(b"ping").await.unwrap();
            let mut buf = [0; 4];
            service.read_exact(&mut buf).await.unwrap();
            assert_eq!(&buf, b"ping");
            let payload = vec![42; 384 * 1024];
            let mut result = vec![0; payload.len()];
            tokio::try_join!(service.write_all(&payload), socket.read_exact(&mut result)).unwrap();
            assert_eq!(result, payload);
        }
        let other = local_config(4);
        other.set_peers(vec![loopback_peer(&host).await]);
        let mut other = Mesh::start(other).await.unwrap();
        let other_ports = route(&mut other, &host, DEFAULT_STREAM_PORT).await;
        let session = TcpStream::connect((local, ports.stream)).await.unwrap();
        let (video, _) = stream.accept().await.unwrap();
        let clipboard = TcpStream::connect((local, ports.stream)).await.unwrap();
        let (sync, _) = stream.accept().await.unwrap();
        // Gateway probes remain available to other devices, but clipboard
        // and streaming sockets must all be from the same virtual IP.
        let _probe = TcpStream::connect((local, other_ports.gateway))
            .await
            .unwrap();
        let _gateway = gateway.accept().await.unwrap();
        drop((session, video));
        let _foreign = TcpStream::connect((local, other_ports.stream))
            .await
            .unwrap();
        assert!(
            timeout(Duration::from_millis(300), stream.accept())
                .await
                .is_err()
        );
        drop((clipboard, sync));
        tokio::time::sleep(Duration::from_millis(150)).await;
        let _next = TcpStream::connect((local, other_ports.stream))
            .await
            .unwrap();
        let (mut active, _) = stream.accept().await.unwrap();
        host.set_hosting(None).await.unwrap();
        assert_eq!(active.read(&mut [0; 1]).await.unwrap(), 0);
        assert!(
            client
                .net
                .tcp_connect((host.ip, DEFAULT_STREAM_PORT).into())
                .await
                .is_err()
        );
        client.forwards = None;
        tokio::task::yield_now().await;
        assert!(TcpStream::connect((local, ports.gateway)).await.is_err());
    })
    .await
    .expect("two local EasyTier peers did not exchange TCP traffic");
}

#[cfg(target_os = "macos")]
async fn relay_node() -> Mesh {
    let public = local_config(3);
    public.set_network_identity(NetworkIdentity::new(
        "test-bootstrap".into(),
        "local".into(),
    ));
    let mut flags = public.get_flags();
    flags.disable_relay_data = false;
    flags.relay_network_whitelist = "*".into();
    public.set_flags(flags);
    Mesh::start(public).await.unwrap()
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn stream_port_can_be_reached_through_a_local_public_node() {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpStream,
        time::timeout,
    };
    timeout(Duration::from_secs(20), async {
        let node = relay_node().await;
        let peer = loopback_peer(&node).await;
        let host = local_config(1);
        let controller = local_config(2);
        host.set_peers(vec![peer.clone()]);
        controller.set_peers(vec![peer]);
        let host = Mesh::start(host).await.unwrap();
        let mut client = Mesh::start(controller).await.unwrap();
        let mut service = host.net.tcp_bind((host.ip, 50123).into()).await.unwrap();
        let ports = route(&mut client, &host, 50123).await;
        assert!(!client.forward(host.ip, 50123).await.unwrap().unwrap().1);
        let mut socket = TcpStream::connect((Ipv4Addr::LOCALHOST, ports.stream))
            .await
            .unwrap();
        let (mut stream, addr) = service.accept().await.unwrap();
        assert_eq!(addr.ip(), client.ip);
        socket.write_all(b"ping").await.unwrap();
        let mut buf = [0; 4];
        stream.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"ping");
    })
    .await
    .expect("a third local EasyTier node did not relay traffic");
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn direct_only_waits_for_a_punched_tunnel_and_blocks_relay_after_it_closes() {
    use easytier::tunnel::ring::create_ring_tunnel_pair;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpStream,
        time::{sleep, timeout},
    };
    timeout(Duration::from_secs(20), async {
        let node = relay_node().await;
        let peer = loopback_peer(&node).await;
        let host = local_config_with_policy(1, true);
        let controller = local_config_with_policy(2, true);
        host.set_peers(vec![peer.clone()]);
        controller.set_peers(vec![peer]);
        let host = Mesh::start(host).await.unwrap();
        let mut client = Mesh::start(controller).await.unwrap();
        let mut service = host.net.tcp_bind((host.ip, 50123).into()).await.unwrap();
        let sender = host.instance.get_peer_manager();
        let viewer = client.instance.get_peer_manager();

        // A viable relay exists. The application must wait for hole punching.
        while viewer.get_msg_dst_peer_ipv4(&host.ip).await.0.is_empty()
            || sender.get_msg_dst_peer_ipv4(&client.ip).await.0.is_empty()
        {
            sleep(Duration::from_millis(50)).await;
        }
        assert!(client.forward(host.ip, 50123).await.unwrap().is_none());
        assert_eq!(host.route(client.ip).await, None);

        // EasyTier marks NAT-punched connections with is_directly_connected=false.
        let (a, b) = create_ring_tunnel_pair();
        let ((), (peer, conn)) = tokio::try_join!(
            sender.add_tunnel_as_server(a, false),
            viewer.add_client_tunnel(b, false),
        )
        .unwrap();
        // Each side publishes the newly reachable peer independently.
        let ports = route(&mut client, &host, 50123).await;
        assert_eq!(client.route(host.ip).await, Some(true));
        while host.route(client.ip).await != Some(true) {
            sleep(Duration::from_millis(50)).await;
        }
        let mut socket = TcpStream::connect((Ipv4Addr::LOCALHOST, ports.stream))
            .await
            .unwrap();
        let (mut stream, _) = service.accept().await.unwrap();
        stream.write_all(b"video").await.unwrap();
        let mut buf = [0; 5];
        socket.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"video");

        viewer.close_peer_conn(peer, &conn).await.unwrap();
        while sender.get_peer_map().has_peer(viewer.my_peer_id())
            || viewer.get_peer_map().has_peer(sender.my_peer_id())
            || sender.get_msg_dst_peer_ipv4(&client.ip).await.0.is_empty()
            || viewer.get_msg_dst_peer_ipv4(&host.ip).await.0.is_empty()
        {
            sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(host.route(client.ip).await, None);
        assert!(client.forward(host.ip, 50123).await.unwrap().is_none());
        stream.write_all(b"next!").await.unwrap();
        assert!(
            timeout(Duration::from_millis(500), socket.read(&mut buf))
                .await
                .is_err()
        );
    })
    .await
    .expect("P2P-only session did not follow direct tunnel changes");
}

#[test]
fn ffi_rejects_empty_secret_and_non_mesh_addresses() {
    // The actor may resume on a different thread between calls.
    fn assert_send<T: Send>() {}
    assert_send::<Handle>();
    let invalid = c"{\"networkName\":\"test\",\"networkSecret\":\"\",\"hostname\":\"test\",\"ipv4CIDR\":\"10.144.252.1/16\",\"peers\":[]}";
    assert!(unsafe { dk_mesh_start(invalid.as_ptr()) }.is_null());
    let mut config: Configuration = serde_json::from_slice(invalid.to_bytes()).unwrap();
    config.network_secret = "test".into();
    config.ipv4_cidr = "10.144.252.1/8".into();
    assert!(config.config().is_none());
}

#[test]
fn ffi_starts_and_stops_offline_without_hosting() {
    let config = c"{\"networkName\":\"desk-test\",\"networkSecret\":\"tests-only\",\"hostname\":\"test\",\"ipv4CIDR\":\"10.144.252.1/16\",\"peers\":[\"tcp://127.0.0.1:1\"]}";
    unsafe {
        let handle = dk_mesh_start(config.as_ptr());
        assert!(!handle.is_null());
        let mut ports = Ports {
            gateway: 0,
            stream: 0,
        };
        assert_eq!(
            dk_mesh_forward(handle, c"10.144.252.2".as_ptr(), 48191, &mut ports),
            0
        );
        assert_eq!(
            dk_mesh_forward(handle, c"127.0.0.1".as_ptr(), 48191, &mut ports),
            -1
        );
        assert_eq!(
            dk_mesh_has_direct_route(handle, c"10.144.252.2".as_ptr()),
            0
        );
        assert_eq!(
            dk_mesh_has_direct_route(handle, c"10.144.252.1".as_ptr()),
            0
        );
        assert_eq!(dk_mesh_has_direct_route(handle, c"127.0.0.1".as_ptr()), 0);
        assert_eq!(dk_mesh_has_direct_route(handle, ptr::null()), 0);
        dk_mesh_close_forwards(handle);
        dk_mesh_stop(handle);
    }
}
