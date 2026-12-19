//! Unit tests for the internal cluster protocol and the ownership ring. The
//! cross-instance TURN behaviour itself is tested in `turn::tests` with two
//! real `serve_udp` instances.

use std::net::{Ipv4Addr, Ipv6Addr};

use super::*;

const SECRET: &[u8] = b"cluster-test-secret";

fn address(port: u16) -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port)
}

#[test]
fn frames_round_trip_with_and_without_a_secret() {
    for secret in [None, Some(SECRET)] {
        let payload = vec![0xAB; 40];
        let bytes = encode_frame(FrameType::Request, 7, &payload, secret);
        let frame = decode_datagram(&bytes, secret).expect("frame must decode");
        assert_eq!(
            frame,
            Frame {
                kind: FrameType::Request,
                session: 7,
                payload,
            }
        );
        // The reserved byte is 0 and the length covers payload + tag.
        assert_eq!(bytes[7], 0);
        let expected_tail = if secret.is_some() { HMAC_TAG_LEN } else { 0 };
        assert_eq!(
            u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize,
            40 + expected_tail
        );
    }
}

#[test]
fn a_wrong_hmac_is_refused_and_so_is_an_unsigned_frame() {
    let mut bytes = encode_frame(FrameType::PushData, 1, b"hello", Some(SECRET));
    let last = bytes.len() - 1;
    bytes[last] ^= 0xFF;
    assert_eq!(
        decode_datagram(&bytes, Some(SECRET)),
        Err(FrameError::BadHmac)
    );

    let unsigned = encode_frame(FrameType::PushData, 1, b"hello", None);
    assert_eq!(
        decode_datagram(&unsigned, Some(SECRET)),
        Err(FrameError::BadHmac)
    );
    assert!(decode_datagram(&unsigned, None).is_ok());
}

#[test]
fn unknown_types_and_flags_are_refused() {
    let mut bytes = encode_frame(FrameType::Ping, 1, &[], None);
    bytes[4] = 0x7F;
    assert_eq!(
        decode_datagram(&bytes, None),
        Err(FrameError::UnknownType(0x7F))
    );

    let mut bytes = encode_frame(FrameType::Ping, 1, &[], None);
    bytes[6] = 0x80;
    assert_eq!(
        decode_datagram(&bytes, None),
        Err(FrameError::UnknownFlags(0x0080))
    );

    let mut bytes = encode_frame(FrameType::Ping, 1, &[], None);
    bytes[..4].copy_from_slice(&(MAX_PAYLOAD as u32 + 1).to_be_bytes());
    assert_eq!(decode_datagram(&bytes, None), Err(FrameError::TooLarge));
}

#[test]
fn endpoint_and_payload_round_trip_both_families() {
    let v4 = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 7)), 5000);
    let v6 = SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 6000);
    let local_v4 = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 8)), 3478);
    let local_v6 = SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 3478);
    for (client, transport, local, payload) in [
        (v4, TransportClass::Udp, local_v4, b"v4".as_slice()),
        (v6, TransportClass::Tcp, local_v6, b"v6".as_slice()),
    ] {
        let endpoint = encode_endpoint(client);
        let expected_endpoint = if client.is_ipv4() { 10 } else { 22 };
        assert_eq!(endpoint.len(), expected_endpoint);
        let (decoded_client, rest) = decode_endpoint(&endpoint).expect("endpoint must decode");
        assert_eq!(decoded_client, client);
        assert!(rest.is_empty());

        // Full payload: session | endpoint | transport | entry_local | datagram.
        let encoded = encode_payload(42, client, transport, local, payload);
        let (session, decoded_client, decoded_transport, entry_local, datagram) =
            decode_payload(&encoded).expect("payload must decode");
        assert_eq!(session, 42);
        assert_eq!(decoded_client, client);
        assert_eq!(decoded_transport, transport);
        assert_eq!(entry_local, local);
        assert_eq!(datagram, payload);
    }
    // A truncated endpoint/payload is a refusal, never a panic.
    assert!(decode_endpoint(&[0x02, 0, 0, 0, 0, 1]).is_none());
    assert!(decode_endpoint(&[0x03, 0, 0, 0, 0, 1, 0, 0]).is_none());
    assert!(decode_payload(&[0, 0]).is_none());
}

#[test]
fn push_client_udp_frames_carry_both_endpoints_and_bytes() {
    let client: SocketAddr = "198.51.100.9:5000".parse().unwrap();
    let local: SocketAddr = "203.0.113.7:3478".parse().unwrap();
    let mut body = encode_endpoint(client);
    body.extend_from_slice(&encode_endpoint(local));
    body.extend_from_slice(b"indication-bytes");
    let bytes = encode_frame(FrameType::PushClientUdp, 0, &body, Some(SECRET));
    let frame = decode_datagram(&bytes, Some(SECRET)).expect("frame must decode");
    assert_eq!(frame.kind, FrameType::PushClientUdp);
    let (decoded_client, rest) = decode_endpoint(&frame.payload).expect("client endpoint");
    assert_eq!(decoded_client, client);
    let (decoded_local, datagram) = decode_endpoint(rest).expect("entry local endpoint");
    assert_eq!(decoded_local, local);
    assert_eq!(datagram, b"indication-bytes");
}

/// Design D2/D3: the wildcard address a UDP listener sees and the concrete
/// local address a TCP connection sees must normalize to the same key. This is
/// what makes a client's allocation findable on every instance.
#[test]
fn the_server_address_normalizes_to_the_listen_port() {
    let client = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 9)), 40000);
    let wildcard = NodeKey::new(client, TransportClass::Udp, normalized_server(3478));
    let concrete = NodeKey::new(client, TransportClass::Udp, address(3478));
    assert_eq!(wildcard, concrete);
    // The canonical Key.server value itself is identical too.
    assert_eq!(normalized_server(3478), normalized_server(3478));
    assert_eq!(
        normalized_server(3478).ip(),
        IpAddr::V4(Ipv4Addr::UNSPECIFIED)
    );
    // A different listen port is a different 5-tuple.
    assert_ne!(
        wildcard,
        NodeKey::new(client, TransportClass::Udp, address(3479))
    );
    // The transport class is part of the key.
    assert_ne!(
        wildcard,
        NodeKey::new(client, TransportClass::Tcp, normalized_server(3478))
    );
    // IPv4-mapped IPv6 is the same client.
    let mapped = SocketAddr::new(
        IpAddr::V6(Ipv6Addr::new(0, 0, 0, 0, 0, 0xffff, 0xc633, 0x6409)),
        40000,
    );
    assert_eq!(
        NodeKey::new(mapped, TransportClass::Udp, normalized_server(3478)),
        wildcard
    );
}

fn members(ids: &[(&str, u16)]) -> Vec<Member> {
    ids.iter()
        .map(|(id, port)| Member {
            id: (*id).to_string(),
            addr: address(*port),
        })
        .collect()
}

#[test]
fn the_ring_is_deterministic_and_never_names_a_non_member() {
    let forward = Membership::new(members(&[("a", 7001), ("b", 7002), ("c", 7003)])).unwrap();
    let shuffled = Membership::new(members(&[("c", 7003), ("a", 7001), ("b", 7002)])).unwrap();
    let ids: Vec<&str> = forward.members().iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, vec!["a", "b", "c"], "members are sorted by id");
    for client_port in 0..1000_u16 {
        let key = NodeKey::new(
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 1)), client_port),
            TransportClass::Udp,
            normalized_server(3478),
        );
        let owner = forward.owner(&key);
        assert_eq!(owner, shuffled.owner(&key), "same key, same owner");
        assert!(forward.members().contains(owner));
    }
}

#[test]
fn membership_rejects_duplicate_ids_and_empty_lists() {
    assert!(Membership::new(Vec::new()).is_err());
    let duplicate = members(&[("a", 7001), ("a", 7002)]);
    assert!(Membership::new(duplicate).is_err());
}

#[test]
fn config_needs_members_and_a_secret_on_public_addresses() {
    let private = Config {
        alt_peer: None,
        alt_port: None,
        listen_ipv4: Ipv4Addr::UNSPECIFIED,
        alt_other_ipv4: Ipv4Addr::UNSPECIFIED,
        instance_id: "a".to_string(),
        listen: address(7001),
        peers: members(&[("a", 7001), ("b", 7002)]),
        secret: None,
        listen_port: 3478,
        tls_port: None,
        dtls_port: None,
        tcp_relay_ports: None,
        tls_listen: Vec::new(),
        dtls_listen: Vec::new(),
    };
    assert!(private.validate().is_ok());

    let mut empty = private.clone();
    empty.peers.clear();
    assert!(empty.validate().is_err());

    let mut duplicate = private.clone();
    duplicate.peers.push(Member {
        id: "a".to_string(),
        addr: address(7001),
    });
    assert!(duplicate.validate().is_err());

    let mut self_conflict = private.clone();
    self_conflict.peers[0].addr = address(7999);
    assert!(self_conflict.validate().is_err());

    // Public listener without a secret: refused. With one: accepted.
    let public = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 5)), 7001);
    let mut exposed = private.clone();
    exposed.listen = public;
    exposed.peers = members(&[("a", 7001), ("b", 7002)]);
    exposed.peers[0].addr = public;
    assert!(exposed.validate().is_err());
    exposed.secret = Some(SECRET.to_vec());
    assert!(exposed.validate().is_ok());
}

#[test]
fn a_config_without_a_self_entry_adds_itself_to_the_ring() {
    let config = Config {
        alt_peer: None,
        alt_port: None,
        listen_ipv4: Ipv4Addr::UNSPECIFIED,
        alt_other_ipv4: Ipv4Addr::UNSPECIFIED,
        instance_id: "b".to_string(),
        listen: address(7002),
        peers: members(&[("a", 7001)]),
        secret: None,
        listen_port: 3478,
        tls_port: None,
        dtls_port: None,
        tcp_relay_ports: None,
        tls_listen: Vec::new(),
        dtls_listen: Vec::new(),
    };
    let membership = config.membership().unwrap();
    let ids: Vec<&str> = membership.members().iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, vec!["a", "b"]);
}

#[test]
fn hello_requires_identical_ports_and_disjoint_tcp_ranges() {
    let own = Hello {
        listen_ipv4: Ipv4Addr::UNSPECIFIED,
        alt_port: 0,
        alt_other_ipv4: Ipv4Addr::UNSPECIFIED,
        version: HELLO_VERSION,
        instance_id: "a".to_string(),
        listen_port: 3478,
        tls_port: 5349,
        dtls_port: 5350,
        tcp_relay_ports: (50000, 50099),
        member_count: 2,
        member_digest: [1; 8],
    };
    let mut peer = own.clone().with_id("b");
    peer.tcp_relay_ports = (50100, 50199);
    assert!(check_hello_ports(&own, &peer).is_ok());

    // A different plain port is exactly the shape that would split one client
    // into two allocations: refused with an actionable message.
    let mut other = own.clone().with_id("b");
    other.listen_port = 3479;
    let error = check_hello_ports(&own, &other).expect_err("port mismatch must fail");
    assert!(error.contains("same --listen port"), "{error}");

    let mut other = own.clone().with_id("b");
    other.tls_port = 0;
    assert!(check_hello_ports(&own, &other).is_err());

    let mut other = own.clone().with_id("b");
    other.tcp_relay_ports = (50050, 50149);
    let error = check_hello_ports(&own, &other).expect_err("overlapping TCP ranges must fail");
    assert!(error.contains("disjoint"), "{error}");

    let mut other = own.clone().with_id("b");
    other.tcp_relay_ports = (50100, 50199);
    assert!(check_hello_ports(&own, &other).is_ok());

    let mut other = own.clone().with_id("b");
    other.tcp_relay_ports = (0, 0);
    assert!(check_hello_ports(&own, &other).is_err());
}

impl Hello {
    fn with_id(mut self, id: &str) -> Self {
        self.instance_id = id.to_string();
        self
    }
}

// ---------------------------------------------------------------------------
// B3: the whole member set must match
// ---------------------------------------------------------------------------

#[test]
fn hello_requires_the_same_member_set() {
    let own = Hello {
        listen_ipv4: Ipv4Addr::UNSPECIFIED,
        alt_port: 0,
        alt_other_ipv4: Ipv4Addr::UNSPECIFIED,
        version: HELLO_VERSION,
        instance_id: "a".to_string(),
        listen_port: 3478,
        tls_port: 0,
        dtls_port: 0,
        tcp_relay_ports: (0, 0),
        member_count: 2,
        member_digest: [1; 8],
    };
    let mut peer = own.clone().with_id("b");
    assert!(check_hello_members(&own, &peer).is_ok());

    peer.member_count = 3;
    let error = check_hello_members(&own, &peer).expect_err("a missing member must fail");
    assert!(error.contains("--cluster-peer"), "{error}");

    peer.member_count = 2;
    peer.member_digest = [2; 8];
    assert!(check_hello_members(&own, &peer).is_err());

    // The port/range check stays independent of the member set.
    assert!(check_hello_ports(&own, &peer).is_ok());
}

// ---------------------------------------------------------------------------
// B4: wildcard listeners and frame provenance
// ---------------------------------------------------------------------------

fn cluster_config(id: &str, listen: &str) -> Config {
    let listen: SocketAddr = listen.parse().expect("cluster address");
    Config {
        instance_id: id.to_string(),
        listen,
        peers: vec![Member {
            id: id.to_string(),
            addr: listen,
        }],
        secret: None,
        listen_port: 3478,
        tls_port: None,
        dtls_port: None,
        tcp_relay_ports: None,
        tls_listen: Vec::new(),
        dtls_listen: Vec::new(),
        alt_peer: None,
        alt_port: None,
        listen_ipv4: Ipv4Addr::UNSPECIFIED,
        alt_other_ipv4: Ipv4Addr::UNSPECIFIED,
    }
}

/// A wildcard control listener is reachable from every interface, so it needs a
/// secret just like a public address (B4).
#[test]
fn a_wildcard_cluster_listener_needs_a_secret() {
    for listen in ["0.0.0.0:7001", "[::]:7001"] {
        let mut config = cluster_config("a", listen);
        // A distinct peer id so the self-conflict check does not mask this one.
        config.peers = members(&[("b", 7002)]);
        let error = config.validate().expect_err("wildcard without secret");
        assert!(error.contains("--cluster-secret"), "{error}");
        assert!(error.contains("wildcard"), "{error}");
        config.secret = Some(b"secret".to_vec());
        assert!(config.validate().is_ok());
    }
}

#[tokio::test]
async fn a_push_client_from_the_wrong_instance_is_dropped() {
    use tokio::sync::mpsc;

    let (cluster, _listener) = Cluster::bind(cluster_config("a", "127.0.0.1:0"))
        .await
        .expect("bind");
    let (sender, mut receiver) = mpsc::channel(4);
    let session = cluster.register_session(sender);
    let client: SocketAddr = "198.51.100.9:5000".parse().unwrap();
    cluster.claim_session_owner(session, "b");
    let mut body = encode_endpoint(client);
    body.extend_from_slice(b"payload");
    let frame = Frame {
        kind: FrameType::PushClient,
        session,
        payload: body,
    };
    let mut writer = Vec::new();
    // A third instance must not be able to write into this client connection.
    cluster
        .serve_inbound_frame(frame.clone(), &mut writer, Some("c"))
        .await
        .unwrap();
    assert!(receiver.try_recv().is_err());
    // The owner can.
    cluster
        .serve_inbound_frame(frame, &mut writer, Some("b"))
        .await
        .unwrap();
    assert_eq!(receiver.try_recv().unwrap(), b"payload");

    // A session that was never claimed has no legitimate sender either.
    let (sender, mut receiver) = mpsc::channel(1);
    let session = cluster.register_session(sender);
    let mut body = encode_endpoint(client);
    body.push(b'x');
    cluster
        .serve_inbound_frame(
            Frame {
                kind: FrameType::PushClient,
                session,
                payload: body,
            },
            &mut writer,
            Some("b"),
        )
        .await
        .unwrap();
    assert!(receiver.try_recv().is_err());
}

async fn start_cluster_with_context(
    config: Config,
    context: Arc<ServerContext>,
) -> (Arc<Cluster>, Arc<crate::turn::Turn>) {
    let (cluster, listener) = Cluster::bind(config).await.expect("bind");
    let turn = Arc::new(crate::turn::Turn::new(
        crate::turn::Config::default(),
        "rstun/test",
    ));
    cluster.start(Arc::downgrade(&turn), context, listener);
    (cluster, turn)
}

#[tokio::test]
async fn a_push_client_udp_from_the_wrong_instance_is_dropped() {
    let entry_socket = Arc::new(crate::udp_socket("127.0.0.1:0".parse().unwrap()).unwrap());
    let entry_local = entry_socket.local_addr().unwrap();
    let context = Arc::new(ServerContext {
        udp: vec![(entry_local, entry_socket.clone())],
        ..ServerContext::default()
    });
    let (cluster, _turn) =
        start_cluster_with_context(cluster_config("a", "127.0.0.1:0"), context).await;
    let client = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let client_addr = client.local_addr().unwrap();
    let mut body = encode_endpoint(client_addr);
    body.extend_from_slice(&encode_endpoint(entry_local));
    body.extend_from_slice(b"pushed");
    let mut writer = Vec::new();
    cluster
        .serve_inbound_frame(
            Frame {
                kind: FrameType::PushClientUdp,
                session: 0,
                payload: body.clone(),
            },
            &mut writer,
            Some("b"),
        )
        .await
        .unwrap();
    let mut buffer = [0_u8; 64];
    assert!(
        tokio::time::timeout(Duration::from_millis(100), client.recv_from(&mut buffer))
            .await
            .is_err(),
        "a non-owner must not be able to push datagrams through the entry"
    );
    cluster
        .serve_inbound_frame(
            Frame {
                kind: FrameType::PushClientUdp,
                session: 0,
                payload: body,
            },
            &mut writer,
            Some("a"),
        )
        .await
        .unwrap();
    let (length, source) =
        tokio::time::timeout(Duration::from_millis(500), client.recv_from(&mut buffer))
            .await
            .expect("pushed datagram")
            .expect("recv");
    assert_eq!(
        source, entry_local,
        "the entry's listener socket is the source"
    );
    assert_eq!(&buffer[..length], b"pushed");
    cluster.shutdown();
}

#[tokio::test]
async fn a_push_client_udp_for_an_unknown_entry_socket_is_dropped() {
    // A socket on the same loopback IP but different port: bound here, but not
    // present in `context.udp`. Avoids requiring the `127.0.0.2` alias on macOS.
    let bound_elsewhere = Arc::new(crate::udp_socket("127.0.0.1:0".parse().unwrap()).unwrap());
    let unknown_local = bound_elsewhere.local_addr().unwrap();
    let entry_socket = Arc::new(crate::udp_socket("127.0.0.1:0".parse().unwrap()).unwrap());
    let entry_local = entry_socket.local_addr().unwrap();
    let context = Arc::new(ServerContext {
        udp: vec![(entry_local, entry_socket.clone())],
        ..ServerContext::default()
    });
    let (cluster, _turn) =
        start_cluster_with_context(cluster_config("a", "127.0.0.1:0"), context).await;
    let client = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let client_addr = client.local_addr().unwrap();
    let mut body = encode_endpoint(client_addr);
    body.extend_from_slice(&encode_endpoint(unknown_local));
    body.extend_from_slice(b"dropped");
    let mut writer = Vec::new();
    cluster
        .serve_inbound_frame(
            Frame {
                kind: FrameType::PushClientUdp,
                session: 0,
                payload: body,
            },
            &mut writer,
            Some("a"),
        )
        .await
        .unwrap();
    let mut buffer = [0_u8; 64];
    assert!(
        tokio::time::timeout(Duration::from_millis(100), client.recv_from(&mut buffer))
            .await
            .is_err(),
        "a datagram naming a socket this process does not hold must be dropped"
    );
    cluster.shutdown();
}

/// N2: a full raw-relay queue must not silently truncate the byte stream; the
/// entry aborts the session instead (the client sees a closed connection).
#[tokio::test]
async fn a_full_raw_relay_queue_aborts_the_session() {
    use tokio::sync::mpsc;

    let (cluster, _listener) = Cluster::bind(cluster_config("a", "127.0.0.1:0"))
        .await
        .expect("bind");
    let (sender, _receiver) = mpsc::channel(1);
    let session = cluster.register_session(sender);
    cluster.claim_session_owner(session, "b");
    let mut close = cluster.session_close(session).expect("session close");
    let mut writer = Vec::new();
    // Capacity 1: the first frame fills the queue, the second overflows.
    for payload in [b"one".to_vec(), b"two".to_vec()] {
        cluster
            .serve_inbound_frame(
                Frame {
                    kind: FrameType::RawRelay,
                    session,
                    payload,
                },
                &mut writer,
                Some("b"),
            )
            .await
            .unwrap();
    }
    close.changed().await.expect("close signal");
    assert_eq!(*close.borrow(), RAW_CLOSE_ABORT);
}

// ---------------------------------------------------------------------------
// S1: the relay address is resolved from the right listener kind
// ---------------------------------------------------------------------------

#[test]
fn owner_local_resolves_each_transport_listener() {
    let mut config = cluster_config("a", "127.0.0.1:7001");
    config.tls_port = Some(5349);
    config.dtls_port = Some(5350);
    config.tls_listen = vec!["127.0.0.2:5349".parse().unwrap()];
    config.dtls_listen = vec!["127.0.0.3:5350".parse().unwrap()];
    let context = crate::ServerContext::default();
    assert_eq!(
        owner_local(&config, &context, ClientTransport::Tcp, 5349),
        "127.0.0.2:5349".parse().unwrap(),
        "a TLS request must resolve the TLS listener's own IP"
    );
    assert_eq!(
        owner_local(&config, &context, ClientTransport::Dtls, 5350),
        "127.0.0.3:5350".parse().unwrap()
    );
    // No listener on that port: the canonical wildcard is the loud fallback.
    assert_eq!(
        owner_local(&config, &context, ClientTransport::Udp, 3478),
        normalized_server(3478)
    );
}

/// N2 (owner side): if the data connection stops reading, a full inbound
/// `RAW_RELAY` queue must abort the relay instead of dropping bytes.
#[tokio::test]
async fn a_full_owner_raw_queue_aborts_the_relay() {
    let (cluster, _listener) = Cluster::bind(cluster_config("a", "127.0.0.1:0"))
        .await
        .expect("bind");
    let entry = Member {
        id: "b".to_string(),
        addr: "127.0.0.1:7999".parse().unwrap(),
    };
    let session = 7;
    let _raw = cluster.open_raw(&entry, session);
    let key = (entry.id.clone(), session);
    assert!(lock_lock(&cluster.raw_in).contains_key(&key));
    // Capacity RAW_CAPACITY: fill it and then one more.
    let mut writer = Vec::new();
    for _ in 0..=RAW_CAPACITY {
        cluster
            .serve_inbound_frame(
                Frame {
                    kind: FrameType::RawRelay,
                    session,
                    payload: b"chunk".to_vec(),
                },
                &mut writer,
                Some("b"),
            )
            .await
            .unwrap();
    }
    assert!(
        !lock_lock(&cluster.raw_in).contains_key(&key),
        "an overflowing raw relay must be torn down, not truncated"
    );
}

/// N-c: the HELLO payload grew with the member digest; a v1 peer must get a
/// clear "version not supported" instead of "malformed HELLO".
#[test]
fn a_hello_from_another_protocol_version_is_refused() {
    let own = Hello {
        listen_ipv4: Ipv4Addr::UNSPECIFIED,
        alt_port: 0,
        alt_other_ipv4: Ipv4Addr::UNSPECIFIED,
        version: HELLO_VERSION,
        instance_id: "a".to_string(),
        listen_port: 3478,
        tls_port: 0,
        dtls_port: 0,
        tcp_relay_ports: (0, 0),
        member_count: 2,
        member_digest: [1; 8],
    };
    let mut peer = own.clone().with_id("b");
    assert!(check_hello_version(&peer).is_ok());
    peer.version = 1;
    let error = check_hello_version(&peer).expect_err("v1 must be refused");
    assert!(
        error.contains("version 1 is not supported (expected 4)"),
        "{error}"
    );
    peer.version = 2;
    let error = check_hello_version(&peer).expect_err("v2 must be refused");
    assert!(
        error.contains("version 2 is not supported (expected 4)"),
        "{error}"
    );
}

/// N-f: the derived HELLO port and the listener address list must agree.
#[test]
fn config_rejects_a_port_listener_mismatch() {
    let mut config = cluster_config("a", "127.0.0.1:7001");
    config.tls_port = Some(5349);
    let error = config.validate().expect_err("port without a listener");
    assert!(error.contains("disagree"), "{error}");
    config.tls_listen = vec!["127.0.0.1:5349".parse().unwrap()];
    assert!(config.validate().is_ok());

    let mut config = cluster_config("a", "127.0.0.1:7001");
    config.dtls_listen = vec!["127.0.0.1:5350".parse().unwrap()];
    assert!(config.validate().is_err());
    config.dtls_port = Some(5350);
    assert!(config.validate().is_ok());
}

// ---------------------------------------------------------------------------
// RFC 5780 federation: HELLO v4 metadata and permutation-ring validation
// ---------------------------------------------------------------------------

fn federation_hello(id: &str, listen_ip: &str, alt_port: u16, other_ip: &str) -> Hello {
    Hello {
        version: HELLO_VERSION,
        instance_id: id.to_string(),
        listen_port: 3478,
        tls_port: 0,
        dtls_port: 0,
        tcp_relay_ports: (0, 0),
        member_count: 3,
        member_digest: [7; 8],
        listen_ipv4: listen_ip.parse().unwrap(),
        alt_port,
        alt_other_ipv4: other_ip.parse().unwrap(),
    }
}

fn ring_hellos(entries: &[(&str, &str, u16, &str)]) -> HashMap<String, Hello> {
    entries
        .iter()
        .map(|(id, listen, port, other)| {
            (id.to_string(), federation_hello(id, listen, *port, other))
        })
        .collect()
}

#[test]
fn hello_v4_round_trips_federation_metadata_and_rejects_old_lengths() {
    let hello = federation_hello("b", "10.0.0.2", 3479, "10.0.0.3");
    let encoded = hello.encode();
    assert_eq!(Hello::decode(&encoded), Ok(hello.clone()));

    // A genuine v3 payload (22 + id bytes, version 3) gets the explicit
    // unsupported-version error, not a generic malformed decode.
    let old = v3_hello_payload(&hello);
    assert_eq!(
        Hello::decode(&old),
        Err(HelloDecodeError::UnsupportedVersion(3))
    );
    // A v4-shaped payload with the federation bytes removed is merely malformed.
    let mut stripped = encoded.clone();
    stripped.drain(21..31);
    assert_eq!(Hello::decode(&stripped), Err(HelloDecodeError::Malformed));
    // Trailing bytes are not silently accepted either.
    let mut extra = encoded.clone();
    extra.push(0);
    assert_eq!(Hello::decode(&extra), Err(HelloDecodeError::Malformed));
    // Truncated payload and empty payload.
    assert_eq!(
        Hello::decode(&encoded[..encoded.len() - 1]),
        Err(HelloDecodeError::Malformed)
    );
    assert_eq!(Hello::decode(&[]), Err(HelloDecodeError::Malformed));
}

fn v3_hello_payload(hello: &Hello) -> Vec<u8> {
    let id = hello.instance_id.as_bytes();
    let mut out = Vec::with_capacity(22 + id.len());
    out.push(3);
    out.extend_from_slice(&hello.listen_port.to_be_bytes());
    out.extend_from_slice(&hello.tls_port.to_be_bytes());
    out.extend_from_slice(&hello.dtls_port.to_be_bytes());
    out.extend_from_slice(&hello.tcp_relay_ports.0.to_be_bytes());
    out.extend_from_slice(&hello.tcp_relay_ports.1.to_be_bytes());
    out.extend_from_slice(&hello.member_count.to_be_bytes());
    out.extend_from_slice(&hello.member_digest);
    out.push(id.len().min(u8::MAX as usize) as u8);
    out.extend_from_slice(&id[..id.len().min(u8::MAX as usize)]);
    out
}

#[test]
fn federation_fields_are_refused_when_inconsistent() {
    let zero = federation_hello("a", "0.0.0.0", 0, "0.0.0.0");
    assert!(check_hello_federation_fields(&zero).is_ok());
    // Non-zero alt port without a listen IPv4.
    let mut missing_ip = zero.clone();
    missing_ip.alt_port = 3479;
    missing_ip.alt_other_ipv4 = "10.0.0.2".parse().unwrap();
    assert!(check_hello_federation_fields(&missing_ip).is_err());
    // Points at itself.
    let mut self_target = federation_hello("a", "10.0.0.1", 3479, "10.0.0.1");
    assert!(check_hello_federation_fields(&self_target).is_err());
    self_target.alt_other_ipv4 = "10.0.0.2".parse().unwrap();
    assert!(check_hello_federation_fields(&self_target).is_ok());
    // Same port twice.
    let same_port = federation_hello("a", "10.0.0.1", 3478, "10.0.0.2");
    assert!(check_hello_federation_fields(&same_port).is_err());
    // Non-participant must advertise zero fields.
    let mut stray = zero.clone();
    stray.listen_ipv4 = "10.0.0.1".parse().unwrap();
    assert!(check_hello_federation_fields(&stray).is_err());
}

#[test]
fn federation_ring_accepts_two_and_three_member_cycles() {
    let two = ring_hellos(&[
        ("a", "127.0.0.1", 3479, "127.0.0.2"),
        ("b", "127.0.0.2", 3479, "127.0.0.1"),
    ]);
    validate_federation_ring(&two).expect("2-cycle");

    let three = ring_hellos(&[
        ("a", "10.0.0.1", 3479, "10.0.0.2"),
        ("b", "10.0.0.2", 3479, "10.0.0.3"),
        ("c", "10.0.0.3", 3479, "10.0.0.1"),
    ]);
    validate_federation_ring(&three).expect("3-cycle");

    // Non-participating members (alt_port 0) are allowed alongside a ring.
    let mut with_bystander = three.clone();
    with_bystander.insert(
        "d".to_string(),
        federation_hello("d", "0.0.0.0", 0, "0.0.0.0"),
    );
    validate_federation_ring(&with_bystander).expect("ring + bystander");
}

#[test]
fn federation_ring_rejects_invalid_shapes() {
    // Self target.
    let self_target = ring_hellos(&[("a", "10.0.0.1", 3479, "10.0.0.1")]);
    let error = validate_federation_ring(&self_target).unwrap_err();
    assert!(
        error.contains("own listen IP") || error.contains("self"),
        "{error}"
    );

    // Missing target IP.
    let missing = ring_hellos(&[
        ("a", "10.0.0.1", 3479, "10.0.0.2"),
        ("b", "10.0.0.2", 3479, "10.0.0.9"),
    ]);
    let error = validate_federation_ring(&missing).unwrap_err();
    assert!(error.contains("matches no participating member"), "{error}");

    // Target is a real non-participating member: `Cluster::hello` emits zero
    // federation fields for bystanders, so the target IPv4 matches no
    // participating member even though the id is in the member list.
    let mut nonparticipant = ring_hellos(&[
        ("a", "10.0.0.1", 3479, "10.0.0.2"),
        ("b", "10.0.0.2", 3479, "10.0.0.1"),
    ]);
    nonparticipant.insert(
        "c".to_string(),
        federation_hello("c", "0.0.0.0", 0, "0.0.0.0"),
    );
    nonparticipant.get_mut("a").unwrap().alt_other_ipv4 = "10.0.0.3".parse().unwrap();
    let error = validate_federation_ring(&nonparticipant).unwrap_err();
    assert!(error.contains("matches no participating member"), "{error}");

    // Malformed non-participant metadata (addresses without an alt port) is
    // still refused.
    let mut malformed_bystander = ring_hellos(&[
        ("a", "10.0.0.1", 3479, "10.0.0.2"),
        ("b", "10.0.0.2", 3479, "10.0.0.1"),
    ]);
    malformed_bystander.insert(
        "c".to_string(),
        federation_hello("c", "10.0.0.3", 0, "0.0.0.0"),
    );
    let error = validate_federation_ring(&malformed_bystander).unwrap_err();
    assert!(error.contains("without an --alt-port"), "{error}");

    // Duplicate target (indegree 2).
    let duplicate_target = ring_hellos(&[
        ("a", "10.0.0.1", 3479, "10.0.0.3"),
        ("b", "10.0.0.2", 3479, "10.0.0.3"),
        ("c", "10.0.0.3", 3479, "10.0.0.1"),
    ]);
    let error = validate_federation_ring(&duplicate_target).unwrap_err();
    assert!(error.contains("more than one participant"), "{error}");

    // Another duplicate-target shape (a -> b, b -> a, c -> a): a has
    // indegree 2, which is reported before the zero-indegree check can run.
    let duplicate_target_indegree_two = ring_hellos(&[
        ("a", "10.0.0.1", 3479, "10.0.0.2"),
        ("b", "10.0.0.2", 3479, "10.0.0.1"),
        ("c", "10.0.0.3", 3479, "10.0.0.1"),
    ]);
    let error = validate_federation_ring(&duplicate_target_indegree_two).unwrap_err();
    assert!(error.contains("more than one participant"), "{error}");

    // Different alt ports.
    let port_mismatch = ring_hellos(&[
        ("a", "10.0.0.1", 3479, "10.0.0.2"),
        ("b", "10.0.0.2", 3480, "10.0.0.1"),
    ]);
    let error = validate_federation_ring(&port_mismatch).unwrap_err();
    assert!(error.contains("same --alt-port"), "{error}");

    // Duplicate listen IPv4.
    let duplicate_ip = ring_hellos(&[
        ("a", "10.0.0.1", 3479, "10.0.0.2"),
        ("b", "10.0.0.1", 3479, "10.0.0.2"),
    ]);
    let error = validate_federation_ring(&duplicate_ip).unwrap_err();
    assert!(error.contains("unique --listen IPv4"), "{error}");
}

#[test]
fn hello_v4_rejects_pair_port_mismatch_and_accepts_nonparticipant() {
    let own = federation_hello("a", "10.0.0.1", 3479, "10.0.0.2");
    let peer = federation_hello("b", "10.0.0.2", 3479, "10.0.0.1");
    assert!(check_hello_federation(&own, &peer).is_ok());

    let mut mismatch = peer.clone();
    mismatch.alt_port = 3480;
    let error = check_hello_federation(&own, &mismatch).unwrap_err();
    assert!(error.contains("same --alt-port"), "{error}");

    // A pair with a non-participating peer is pair-wise valid; ring validation
    // rejects any pointer to it.
    let bystander = federation_hello("c", "0.0.0.0", 0, "0.0.0.0");
    assert!(check_hello_federation(&own, &bystander).is_ok());
}

// ---------------------------------------------------------------------------
// RFC 5780 federation: EmitBinding frame and receiver-side validation
// ---------------------------------------------------------------------------

#[test]
fn emit_binding_frame_round_trips() {
    let payload = b"target|client|bytes";
    let frame = encode_frame(FrameType::EmitBinding, 77, payload, Some(SECRET));
    let decoded = decode_frame(&frame[..HEADER_LEN], &frame[HEADER_LEN..], Some(SECRET))
        .expect("decode EmitBinding");
    assert_eq!(decoded.kind, FrameType::EmitBinding);
    assert_eq!(decoded.session, 77);
    assert_eq!(decoded.payload, payload);
    assert_eq!(
        FrameHead::parse(&frame[..HEADER_LEN]).unwrap().kind,
        FrameType::EmitBinding
    );
}

#[test]
fn valid_emitted_binding_requires_a_success_response_with_matching_origin() {
    let target: SocketAddr = "127.0.0.1:3478".parse().unwrap();
    let other: SocketAddr = "127.0.0.2:3479".parse().unwrap();
    let client: SocketAddr = "127.0.0.1:5000".parse().unwrap();
    let transaction_id = crate::protocol::TransactionId([9; 12]);
    let good = crate::protocol::binding_success_response(&crate::protocol::SuccessResponse {
        transaction_id: &transaction_id,
        peer: client,
        software: "rstun/test",
        addresses: Some(crate::protocol::ResponseAddresses {
            origin: target,
            other,
        }),
        mapped_address: false,
        padding: None,
    });
    assert!(valid_emitted_binding(&good, target));
    // Same bytes for a different target are refused (origin mismatch).
    assert!(!valid_emitted_binding(
        &good,
        "127.0.0.1:3479".parse().unwrap()
    ));
    // Error responses are not valid emitted Binding successes.
    let error = crate::protocol::error_response(
        &transaction_id,
        0x0001,
        crate::protocol::ERROR_SERVER_ERROR,
        "Server Error",
    );
    assert!(!valid_emitted_binding(&error, target));
    // Binding requests are not responses.
    let request = {
        let mut bytes = Vec::with_capacity(20);
        bytes.extend_from_slice(&crate::protocol::BINDING_REQUEST.to_be_bytes());
        bytes.extend_from_slice(&0_u16.to_be_bytes());
        bytes.extend_from_slice(&crate::protocol::MAGIC_COOKIE.to_be_bytes());
        bytes.extend_from_slice(&[9; 12]);
        bytes
    };
    assert!(!valid_emitted_binding(&request, target));
    // Trailing bytes break the exact-frame check.
    let mut trailing = good.clone();
    trailing.push(0);
    assert!(!valid_emitted_binding(&trailing, target));
}

fn federation_config_for_sockets(primary_port: u16, alt_port: u16, secret: &[u8]) -> Config {
    Config {
        instance_id: "a".to_string(),
        listen: "127.0.0.1:0".parse().unwrap(),
        peers: vec![
            Member {
                id: "a".to_string(),
                addr: "127.0.0.1:0".parse().unwrap(),
            },
            Member {
                id: "b".to_string(),
                addr: "127.0.0.2:7002".parse().unwrap(),
            },
        ],
        secret: Some(secret.to_vec()),
        listen_port: primary_port,
        tls_port: None,
        dtls_port: None,
        tcp_relay_ports: None,
        tls_listen: Vec::new(),
        dtls_listen: Vec::new(),
        alt_peer: Some("b".to_string()),
        alt_port: Some(alt_port),
        listen_ipv4: Ipv4Addr::new(127, 0, 0, 1),
        alt_other_ipv4: Ipv4Addr::new(127, 0, 0, 2),
    }
}

fn emitted_response(origin: SocketAddr, other: SocketAddr, client: SocketAddr) -> Vec<u8> {
    let transaction_id = crate::protocol::TransactionId([3; 12]);
    crate::protocol::binding_success_response(&crate::protocol::SuccessResponse {
        transaction_id: &transaction_id,
        peer: client,
        software: "rstun/test",
        addresses: Some(crate::protocol::ResponseAddresses { origin, other }),
        mapped_address: false,
        padding: None,
    })
}

fn emit_reply_status(bytes: &[u8], secret: &[u8]) -> Option<u8> {
    let frame = decode_frame(&bytes[..HEADER_LEN], &bytes[HEADER_LEN..], Some(secret)).ok()?;
    assert_eq!(frame.kind, FrameType::Response);
    frame.payload.first().copied()
}

fn peer_hello_from(
    cluster: &Cluster,
    id: &str,
    listen_ip: &str,
    alt_port: u16,
    other_ip: &str,
) -> Hello {
    let mut hello = cluster.hello();
    hello.instance_id = id.to_string();
    hello.listen_ipv4 = listen_ip.parse().unwrap();
    hello.alt_port = alt_port;
    hello.alt_other_ipv4 = other_ip.parse().unwrap();
    hello
}

fn seed_federation_state(cluster: &Cluster, peers: &[Hello], validated: bool) {
    let mut state = lock_lock(&cluster.federation);
    state.peers = peers
        .iter()
        .map(|hello| (hello.instance_id.clone(), hello.clone()))
        .collect();
    state.ring_validated = validated;
    state.pending.clear();
}

#[tokio::test]
async fn emit_binding_sends_from_a_federated_local_socket() {
    let primary_socket = Arc::new(crate::udp_socket("127.0.0.1:0".parse().unwrap()).unwrap());
    let alt_socket = Arc::new(crate::udp_socket("127.0.0.1:0".parse().unwrap()).unwrap());
    let primary = primary_socket.local_addr().unwrap();
    let alt = alt_socket.local_addr().unwrap();
    let secret = b"federation-secret";
    let config = federation_config_for_sockets(primary.port(), alt.port(), secret);
    let context = Arc::new(ServerContext {
        udp: vec![(primary, primary_socket.clone()), (alt, alt_socket.clone())],
        ..ServerContext::default()
    });
    let (cluster, _turn) = start_cluster_with_context(config, context.clone()).await;
    let peer_hello = peer_hello_from(&cluster, "b", "127.0.0.2", alt.port(), "127.0.0.1");
    cluster
        .accept_peer_hello(&peer_hello, Some("b"))
        .expect("two-member ring validates");
    let plan = cluster
        .federation_plan()
        .expect("plan builds")
        .expect("instance participates");
    context.set_federation(plan);

    let client = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let client_addr = client.local_addr().unwrap();

    for target in [primary, alt] {
        let other: SocketAddr = if target == primary {
            "127.0.0.2:3479".parse().unwrap()
        } else {
            "127.0.0.2:3478".parse().unwrap()
        };
        let response = emitted_response(target, other, client_addr);
        let mut payload = encode_endpoint(target);
        payload.extend_from_slice(&encode_endpoint(client_addr));
        payload.extend_from_slice(&response);
        let mut writer = Vec::new();
        cluster
            .serve_inbound_frame(
                Frame {
                    kind: FrameType::EmitBinding,
                    session: 9,
                    payload,
                },
                &mut writer,
                Some("b"),
            )
            .await
            .unwrap();
        assert_eq!(emit_reply_status(&writer, secret), Some(0));
        let mut buffer = [0_u8; 1024];
        let (length, source) =
            tokio::time::timeout(Duration::from_millis(500), client.recv_from(&mut buffer))
                .await
                .expect("emitted datagram")
                .expect("recv");
        assert_eq!(
            source, target,
            "the datagram leaves from the requested socket"
        );
        assert_eq!(&buffer[..length], &response[..]);
    }
    cluster.shutdown();
}

#[tokio::test]
async fn emit_binding_rejects_bad_sender_target_and_payload() {
    let primary_socket = Arc::new(crate::udp_socket("127.0.0.1:0".parse().unwrap()).unwrap());
    let alt_socket = Arc::new(crate::udp_socket("127.0.0.1:0".parse().unwrap()).unwrap());
    let extra_socket = Arc::new(crate::udp_socket("127.0.0.1:0".parse().unwrap()).unwrap());
    let primary = primary_socket.local_addr().unwrap();
    let alt = alt_socket.local_addr().unwrap();
    let extra = extra_socket.local_addr().unwrap();
    let secret = b"federation-secret";
    let config = federation_config_for_sockets(primary.port(), alt.port(), secret);
    let context = Arc::new(ServerContext {
        udp: vec![
            (primary, primary_socket.clone()),
            (alt, alt_socket.clone()),
            (extra, extra_socket.clone()),
        ],
        ..ServerContext::default()
    });
    let (cluster, _turn) = start_cluster_with_context(config, context.clone()).await;
    let b_hello = peer_hello_from(&cluster, "b", "127.0.0.2", alt.port(), "127.0.0.1");
    let c_hello = peer_hello_from(&cluster, "c", "0.0.0.0", 0, "0.0.0.0");
    seed_federation_state(&cluster, &[b_hello, c_hello], true);

    let client = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let client_addr = client.local_addr().unwrap();
    let other: SocketAddr = "127.0.0.2:3479".parse().unwrap();
    let good = emitted_response(primary, other, client_addr);

    async fn attempt(
        cluster: &Arc<Cluster>,
        sender: Option<&str>,
        target: SocketAddr,
        client: SocketAddr,
        bytes: &[u8],
    ) -> Option<u8> {
        let secret = b"federation-secret";
        let mut payload = encode_endpoint(target);
        payload.extend_from_slice(&encode_endpoint(client));
        payload.extend_from_slice(bytes);
        let mut writer = Vec::new();
        cluster
            .serve_inbound_frame(
                Frame {
                    kind: FrameType::EmitBinding,
                    session: 1,
                    payload,
                },
                &mut writer,
                sender,
            )
            .await
            .unwrap();
        emit_reply_status(&writer, secret)
    }

    // Before the validated federation plan is installed in the context, even a
    // bound plan socket and a validated participant cannot trigger emission.
    assert_eq!(
        attempt(&cluster, Some("b"), primary, client_addr, &good).await,
        Some(1)
    );
    let plan = cluster
        .federation_plan()
        .expect("plan builds")
        .expect("instance participates");
    context.set_federation(plan);

    // Not a federated local socket (foreign IP) -> status 1, no datagram.
    let foreign: SocketAddr = "127.0.0.9:3478".parse().unwrap();
    assert_eq!(
        attempt(&cluster, Some("b"), foreign, client_addr, &good).await,
        Some(1)
    );
    // A bound extra socket outside the validated plan -> refused.
    let extra_good = emitted_response(extra, other, client_addr);
    assert_eq!(
        attempt(&cluster, Some("b"), extra, client_addr, &extra_good).await,
        Some(1)
    );
    // Same IP but a port not in the plan -> refused.
    let wrong_port: SocketAddr = SocketAddr::new(primary.ip(), primary.port().wrapping_add(11));
    assert_eq!(
        attempt(&cluster, Some("b"), wrong_port, client_addr, &good).await,
        Some(1)
    );
    // A malformed/error STUN payload or an origin mismatch -> refused.
    let wrong_origin = emitted_response(other, primary, client_addr);
    assert_eq!(
        attempt(&cluster, Some("b"), primary, client_addr, &wrong_origin).await,
        Some(1)
    );
    assert_eq!(
        attempt(&cluster, Some("b"), primary, client_addr, b"not-stun").await,
        Some(1)
    );
    // Non-participating sender and missing HELLO identity -> refused.
    assert_eq!(
        attempt(&cluster, Some("c"), primary, client_addr, &good).await,
        Some(1)
    );
    assert_eq!(
        attempt(&cluster, Some("x"), primary, client_addr, &good).await,
        Some(1)
    );
    assert_eq!(
        attempt(&cluster, None, primary, client_addr, &good).await,
        Some(1)
    );
    // IPv6 client is outside federation scope.
    let v6_client: SocketAddr = "[::1]:5000".parse().unwrap();
    assert_eq!(
        attempt(&cluster, Some("b"), primary, v6_client, &good).await,
        Some(1)
    );

    let mut buffer = [0_u8; 1024];
    assert!(
        tokio::time::timeout(Duration::from_millis(150), client.recv_from(&mut buffer))
            .await
            .is_err(),
        "refused EmitBinding frames must not transmit anything"
    );
    cluster.shutdown();
}

#[tokio::test]
async fn emit_binding_refuses_before_ring_is_validated() {
    let primary_socket = Arc::new(crate::udp_socket("127.0.0.1:0".parse().unwrap()).unwrap());
    let alt_socket = Arc::new(crate::udp_socket("127.0.0.1:0".parse().unwrap()).unwrap());
    let primary = primary_socket.local_addr().unwrap();
    let alt = alt_socket.local_addr().unwrap();
    let secret = b"federation-secret";
    let config = federation_config_for_sockets(primary.port(), alt.port(), secret);
    let context = Arc::new(ServerContext {
        udp: vec![(primary, primary_socket.clone()), (alt, alt_socket.clone())],
        ..ServerContext::default()
    });
    let (cluster, _turn) = start_cluster_with_context(config, context.clone()).await;
    let b_hello = peer_hello_from(&cluster, "b", "127.0.0.2", alt.port(), "127.0.0.1");
    // Peer metadata exists in the cache, but the ring has not validated and
    // the context has no validated plan.
    seed_federation_state(&cluster, std::slice::from_ref(&b_hello), false);
    let client = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let client_addr = client.local_addr().unwrap();
    let other: SocketAddr = "127.0.0.2:3479".parse().unwrap();
    let good = emitted_response(primary, other, client_addr);
    let mut payload = encode_endpoint(primary);
    payload.extend_from_slice(&encode_endpoint(client_addr));
    payload.extend_from_slice(&good);
    let mut writer = Vec::new();
    cluster
        .serve_inbound_frame(
            Frame {
                kind: FrameType::EmitBinding,
                session: 1,
                payload,
            },
            &mut writer,
            Some("b"),
        )
        .await
        .unwrap();
    assert_eq!(emit_reply_status(&writer, secret), Some(1));
    assert!(
        tokio::time::timeout(Duration::from_millis(150), client.recv_from(&mut [0u8; 64]))
            .await
            .is_err()
    );
    cluster.shutdown();
}

#[test]
fn emit_binding_ack_status_is_mandatory_and_exact() {
    assert!(parse_emit_ack(&[0]).is_ok());
    let error = parse_emit_ack(&[1]).unwrap_err();
    assert!(error.contains("status 1"), "{error}");
    let error = parse_emit_ack(&[2]).unwrap_err();
    assert!(error.contains("status 2"), "{error}");
    let error = parse_emit_ack(&[]).unwrap_err();
    assert!(error.contains("without a status byte"), "{error}");
    for malformed in [&[0_u8, 0][..], &[1, 0][..], &[255][..], &[0, 1, 2][..]] {
        let error = parse_emit_ack(malformed).unwrap_err();
        assert!(
            error.contains("malformed status"),
            "status {malformed:?}: {error}"
        );
    }
}

#[tokio::test]
async fn federation_handshake_requires_every_member_reachable() {
    let mut config = cluster_config("a", "127.0.0.1:0");
    config.peers = vec![Member {
        id: "b".to_string(),
        addr: "127.0.0.1:1".parse().unwrap(),
    }];
    config.secret = Some(SECRET.to_vec());
    config.alt_peer = Some("b".to_string());
    config.alt_port = Some(3479);
    config.listen_ipv4 = Ipv4Addr::new(127, 0, 0, 1);
    config.alt_other_ipv4 = Ipv4Addr::new(127, 0, 0, 2);
    let (cluster, _listener) = Cluster::bind(config).await.expect("bind");
    let error = cluster
        .handshake()
        .await
        .expect_err("federation needs all members reachable");
    assert!(error.contains("every cluster member reachable"), "{error}");
}

#[tokio::test]
async fn unreachable_peer_still_only_warns_without_federation() {
    let mut config = cluster_config("a", "127.0.0.1:0");
    config.peers = vec![Member {
        id: "b".to_string(),
        addr: "127.0.0.1:1".parse().unwrap(),
    }];
    let (cluster, _listener) = Cluster::bind(config).await.expect("bind");
    cluster
        .handshake()
        .await
        .expect("without federation an unreachable peer is only a warning");
}

// ---------------------------------------------------------------------------
// Wire-level HELLO compatibility, handshake ring rejection and reconnect
// ---------------------------------------------------------------------------

async fn read_test_frame<R>(
    reader: &mut R,
    frames: &mut FrameReader,
    chunk: &mut [u8],
    secret: Option<&[u8]>,
) -> io::Result<Frame>
where
    R: AsyncRead + Unpin,
{
    loop {
        if let Some(frame) = frames
            .next(secret)
            .map_err(|error| io::Error::other(format!("{error:?}")))?
        {
            return Ok(frame);
        }
        if !frames.read_more(reader, chunk).await? {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "connection closed before a frame arrived",
            ));
        }
    }
}

async fn fake_hello_connection(
    stream: TcpStream,
    hello: Hello,
    secret: Option<Vec<u8>>,
    emit_ack: Option<Vec<u8>>,
) -> io::Result<()> {
    let (mut reader, mut writer) = tokio::io::split(stream);
    let mut frames = FrameReader::new();
    let mut chunk = [0_u8; 4096];
    let first = read_test_frame(&mut reader, &mut frames, &mut chunk, secret.as_deref()).await?;
    if first.kind != FrameType::Hello {
        return Ok(());
    }
    let reply = encode_frame(
        FrameType::Hello,
        first.session,
        &hello.encode(),
        secret.as_deref(),
    );
    writer.write_all(&reply).await?;
    if let Some(status) = emit_ack {
        loop {
            let frame = match read_test_frame(
                &mut reader,
                &mut frames,
                &mut chunk,
                secret.as_deref(),
            )
            .await
            {
                Ok(frame) => frame,
                Err(_) => break,
            };
            if frame.kind == FrameType::EmitBinding {
                let ack = encode_frame(
                    FrameType::Response,
                    frame.session,
                    &status,
                    secret.as_deref(),
                );
                writer.write_all(&ack).await?;
            }
        }
    }
    Ok(())
}

/// A fake cluster peer that only completes the HELLO exchange (and optionally
/// ACKs one EmitBinding with `ack_status`).
async fn spawn_fake_peer(
    hello: Hello,
    secret: Option<Vec<u8>>,
    ack_status: Option<Vec<u8>>,
) -> (SocketAddr, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind fake");
    let address = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let hello = hello.clone();
            let secret = secret.clone();
            let ack_status = ack_status.clone();
            tokio::spawn(async move {
                let _ = fake_hello_connection(stream, hello, secret, ack_status).await;
            });
        }
    });
    (address, handle)
}

async fn spawn_federation_a(
    a_alt_port: u16,
    a_alt_peer: &str,
    a_other_ip: &str,
    fake_peers: Vec<(&str, &str, u16, &str)>,
) -> (Arc<Cluster>, Vec<JoinHandle<()>>) {
    let mut ids: Vec<&str> = vec!["a"];
    ids.extend(fake_peers.iter().map(|(id, _, _, _)| *id));
    let dummy_members: Vec<Member> = ids
        .iter()
        .enumerate()
        .map(|(index, id)| Member {
            id: (*id).to_string(),
            addr: address(7000 + index as u16),
        })
        .collect();
    let (member_count, member_digest) = member_digest(&dummy_members);
    let mut peers = Vec::with_capacity(fake_peers.len() + 1);
    let listen: SocketAddr = "127.0.0.1:0".parse().unwrap();
    peers.push(Member {
        id: "a".to_string(),
        addr: listen,
    });
    let mut handles = Vec::new();
    for (id, listen_ip, alt_port, other_ip) in fake_peers {
        let hello = Hello {
            version: HELLO_VERSION,
            instance_id: id.to_string(),
            listen_port: 3478,
            tls_port: 0,
            dtls_port: 0,
            tcp_relay_ports: (0, 0),
            member_count,
            member_digest,
            listen_ipv4: listen_ip.parse().unwrap(),
            alt_port,
            alt_other_ipv4: other_ip.parse().unwrap(),
        };
        let (addr, handle) = spawn_fake_peer(hello, Some(SECRET.to_vec()), None).await;
        peers.push(Member {
            id: id.to_string(),
            addr,
        });
        handles.push(handle);
    }
    let config = Config {
        instance_id: "a".to_string(),
        listen,
        peers,
        secret: Some(SECRET.to_vec()),
        listen_port: 3478,
        tls_port: None,
        dtls_port: None,
        tcp_relay_ports: None,
        tls_listen: Vec::new(),
        dtls_listen: Vec::new(),
        alt_peer: Some(a_alt_peer.to_string()),
        alt_port: Some(a_alt_port),
        listen_ipv4: Ipv4Addr::new(127, 0, 0, 1),
        alt_other_ipv4: a_other_ip.parse().unwrap(),
    };
    let (cluster, _listener) = Cluster::bind(config).await.expect("bind a");
    (cluster, handles)
}

#[tokio::test]
async fn v3_hello_payloads_get_an_explicit_version_error_on_the_wire() {
    let config = cluster_config("a", "127.0.0.1:0");
    let (cluster, listener) = Cluster::bind(config.clone()).await.expect("bind");
    let own = cluster.hello();

    // Inbound: a real v3 payload sent to a v4 server's serve_control.
    let client = TcpStream::connect(cluster.listen()).await.unwrap();
    let (server_stream, peer) = listener.accept().await.unwrap();
    let server_cluster = cluster.clone();
    let server =
        tokio::spawn(async move { server_cluster.serve_control(server_stream, peer).await });
    let (_reader, mut writer) = tokio::io::split(client);
    let old = v3_hello_payload(&own.clone().with_id("b"));
    let frame = encode_frame(FrameType::Hello, 0, &old, None);
    writer.write_all(&frame).await.unwrap();
    let error = server.await.unwrap().expect_err("v3 HELLO must be refused");
    assert!(
        error
            .to_string()
            .contains("cluster HELLO version 3 is not supported (expected 4)"),
        "{error}"
    );

    // Outbound: a legacy v3 server replying with its old HELLO layout.
    let legacy = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let legacy_addr = legacy.local_addr().unwrap();
    let legacy_own = own.clone();
    let legacy_task = tokio::spawn(async move {
        let (stream, _) = legacy.accept().await.unwrap();
        let (mut reader, mut writer) = tokio::io::split(stream);
        let mut frames = FrameReader::new();
        let mut chunk = [0_u8; 1024];
        let _ = read_test_frame(&mut reader, &mut frames, &mut chunk, None).await;
        let payload = v3_hello_payload(&legacy_own.with_id("b"));
        let frame = encode_frame(FrameType::Hello, 0, &payload, None);
        writer.write_all(&frame).await.unwrap();
    });
    let error = exchange_hello(&legacy_addr, &own, None, &cluster)
        .await
        .expect_err("legacy reply must be refused");
    match error {
        HelloError::Invalid(message) => assert!(
            message.contains("cluster HELLO version 3 is not supported (expected 4)"),
            "{message}"
        ),
        HelloError::Unreachable(message) => panic!("unexpected unreachable: {message}"),
    }
    legacy_task.await.unwrap();
    cluster.shutdown();
}

#[tokio::test]
async fn handshake_rejects_invalid_federation_rings_from_real_peer_hellos() {
    type FakePeerSpec<'a> = (&'a str, &'a str, u16, &'a str);
    type RingCase<'a> = (u16, &'a str, &'a str, Vec<FakePeerSpec<'a>>, &'a str);
    let cases: Vec<RingCase<'_>> = vec![
        // Pair-level alt-port mismatch.
        (
            3479,
            "b",
            "127.0.0.2",
            vec![("b", "127.0.0.2", 3480, "127.0.0.1")],
            "same --alt-port",
        ),
        // Self target.
        (
            3479,
            "b",
            "127.0.0.2",
            vec![("b", "127.0.0.2", 3479, "127.0.0.2")],
            "own listen IP",
        ),
        // Duplicate target (indegree 2): a->c, b->c, c->a.
        (
            3479,
            "c",
            "127.0.0.3",
            vec![
                ("b", "127.0.0.2", 3479, "127.0.0.3"),
                ("c", "127.0.0.3", 3479, "127.0.0.1"),
            ],
            "more than one participant",
        ),
        // Target is a non-participating member (real zero federation fields).
        (
            3479,
            "c",
            "127.0.0.3",
            vec![
                ("b", "127.0.0.2", 3479, "127.0.0.1"),
                ("c", "0.0.0.0", 0, "0.0.0.0"),
            ],
            "matches no participating member",
        ),
        // Target IPv4 matches no member at all.
        (
            3479,
            "b",
            "127.0.0.9",
            vec![("b", "127.0.0.2", 3479, "127.0.0.1")],
            "matches no participating member",
        ),
        // Non-participant advertising malformed non-zero federation fields.
        (
            3479,
            "b",
            "127.0.0.2",
            vec![
                ("b", "127.0.0.2", 3479, "127.0.0.1"),
                ("c", "127.0.0.3", 0, "0.0.0.0"),
            ],
            "without an --alt-port",
        ),
    ];
    for (alt_port, alt_peer, other_ip, peers, expected) in cases {
        let (cluster, handles) =
            spawn_federation_a(alt_port, alt_peer, other_ip, peers.clone()).await;
        let error = cluster
            .handshake()
            .await
            .expect_err("invalid federation ring must fail handshake");
        assert!(error.contains(expected), "{peers:?}: {error}");
        for handle in handles {
            handle.abort();
        }
        cluster.shutdown();
    }
}

#[test]
fn reconnect_rejects_changed_federation_metadata_and_accepts_matching_hello() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let secret = b"federation-secret";
        let config = federation_config_for_sockets(3478, 3479, secret);
        let (cluster, _listener) = Cluster::bind(config).await.expect("bind");
        let hello = peer_hello_from(&cluster, "b", "127.0.0.2", 3479, "127.0.0.1");
        cluster
            .accept_peer_hello(&hello, Some("b"))
            .expect("initial ring");
        assert!(lock_lock(&cluster.federation).ring_validated);
        assert_eq!(lock_lock(&cluster.federation).peers.get("b"), Some(&hello));

        let changed: Vec<Hello> = vec![
            Hello {
                listen_ipv4: "127.0.0.9".parse().unwrap(),
                ..hello.clone()
            },
            Hello {
                alt_other_ipv4: "127.0.0.9".parse().unwrap(),
                ..hello.clone()
            },
            Hello {
                alt_port: 3480,
                ..hello.clone()
            },
            Hello {
                tcp_relay_ports: (50000, 50099),
                ..hello.clone()
            },
        ];
        for mutated in changed {
            let error = cluster
                .accept_peer_hello(&mutated, Some("b"))
                .expect_err("changed metadata must be rejected on reconnect");
            assert!(
                error.contains("changed HELLO metadata")
                    || error.contains("same --alt-port")
                    || error.contains("enable or all disable"),
                "{error}"
            );
            assert_eq!(
                lock_lock(&cluster.federation).peers.get("b"),
                Some(&hello),
                "rejected metadata must not overwrite the validated cache"
            );
        }
        cluster
            .accept_peer_hello(&hello, Some("b"))
            .expect("matching reconnect accepted");
        assert_eq!(lock_lock(&cluster.federation).peers.get("b"), Some(&hello));
        cluster.shutdown();
    });
}

#[tokio::test]
async fn failed_ring_validation_replaces_stale_pending_hello() {
    let mut config = cluster_config("a", "127.0.0.1:0");
    config.peers = vec![
        Member {
            id: "b".to_string(),
            addr: "127.0.0.2:7002".parse().unwrap(),
        },
        Member {
            id: "c".to_string(),
            addr: "127.0.0.3:7003".parse().unwrap(),
        },
    ];
    let (cluster, _listener) = Cluster::bind(config).await.expect("bind");
    let b_stale = peer_hello_from(&cluster, "b", "127.0.0.2", 3479, "127.0.0.3");
    let c_good = peer_hello_from(&cluster, "c", "127.0.0.3", 3479, "127.0.0.2");
    {
        let mut state = lock_lock(&cluster.federation);
        state.pending.insert("b".to_string(), b_stale.clone());
        state.pending.insert("c".to_string(), c_good.clone());
    }

    // b's newest HELLO targets an unknown IPv4, so validating the complete
    // candidate ring fails. It must replace the older pending b metadata so a
    // later round can never validate with the stale `b_stale` entry.
    let b_bad = peer_hello_from(&cluster, "b", "127.0.0.2", 3479, "127.0.0.9");
    let error = cluster
        .accept_peer_hello(&b_bad, Some("b"))
        .expect_err("invalid ring must fail validation");
    assert!(error.contains("matches no participating member"), "{error}");
    {
        let state = lock_lock(&cluster.federation);
        assert_eq!(state.pending.get("b"), Some(&b_bad));
        assert!(!state.ring_validated);
    }

    let error = cluster
        .accept_peer_hello(&c_good, None)
        .expect_err("stale pending b metadata must not complete a ring");
    assert!(error.contains("matches no participating member"), "{error}");
    assert!(!lock_lock(&cluster.federation).ring_validated);
    cluster.shutdown();
}

#[tokio::test]
async fn nonparticipant_starting_first_waits_for_full_ring_and_rejects_invalid_ring() {
    let mut config = cluster_config("a", "127.0.0.1:0");
    config.peers = vec![
        Member {
            id: "b".to_string(),
            addr: "127.0.0.1:1".parse().unwrap(),
        },
        Member {
            id: "c".to_string(),
            addr: "127.0.0.1:2".parse().unwrap(),
        },
    ];
    let (cluster, _listener) = Cluster::bind(config).await.expect("bind");
    cluster
        .handshake()
        .await
        .expect("non-federation startup only warns on unreachable peers");
    assert!(!lock_lock(&cluster.federation).ring_validated);

    let b = peer_hello_from(&cluster, "b", "127.0.0.2", 3479, "127.0.0.3");
    let c = peer_hello_from(&cluster, "c", "127.0.0.3", 3479, "127.0.0.2");
    let error = cluster
        .accept_peer_hello(&b, None)
        .expect_err("partial ring must not be accepted");
    assert!(error.contains("still waiting for"), "{error}");
    {
        let state = lock_lock(&cluster.federation);
        assert!(!state.ring_validated);
        assert!(!state.peers.contains_key("b"), "not cached as validated");
        assert!(state.pending.contains_key("b"));
    }
    cluster
        .accept_peer_hello(&c, None)
        .expect("all member HELLOs complete the ring");
    {
        let state = lock_lock(&cluster.federation);
        assert!(state.ring_validated);
        assert_eq!(state.peers.get("b"), Some(&b));
        assert_eq!(state.peers.get("c"), Some(&c));
        assert!(state.pending.is_empty());
    }
    cluster
        .accept_peer_hello(&b, None)
        .expect("matching reconnect accepted");
    let changed = Hello {
        alt_other_ipv4: "127.0.0.9".parse().unwrap(),
        ..c.clone()
    };
    let error = cluster
        .accept_peer_hello(&changed, None)
        .expect_err("changed replica metadata rejected");
    assert!(error.contains("changed HELLO metadata"), "{error}");
    cluster.shutdown();

    // A wrong late ring (c points at itself) must never become validated.
    let mut config = cluster_config("a", "127.0.0.1:0");
    config.peers = vec![
        Member {
            id: "b".to_string(),
            addr: "127.0.0.1:1".parse().unwrap(),
        },
        Member {
            id: "c".to_string(),
            addr: "127.0.0.1:2".parse().unwrap(),
        },
    ];
    let (cluster, _listener) = Cluster::bind(config).await.expect("bind");
    cluster.handshake().await.expect("warn-only startup");
    let b = peer_hello_from(&cluster, "b", "127.0.0.2", 3479, "127.0.0.3");
    let c_bad = peer_hello_from(&cluster, "c", "127.0.0.3", 3479, "127.0.0.3");
    let _ = cluster.accept_peer_hello(&b, None);
    let error = cluster
        .accept_peer_hello(&c_bad, None)
        .expect_err("self-target ring rejected");
    assert!(error.contains("own listen IP"), "{error}");
    let state = lock_lock(&cluster.federation);
    assert!(!state.ring_validated);
    assert!(!state.peers.contains_key("b"));
    assert!(!state.peers.contains_key("c"));
    drop(state);
    cluster.shutdown();
}

#[tokio::test]
async fn emit_binding_ack_wire_statuses_are_strict() {
    let secret = b"emit-ack-secret";
    let cases: Vec<(Vec<u8>, bool, &str)> = vec![
        (vec![0], true, ""),
        (vec![1], false, "status 1"),
        (vec![2], false, "status 2"),
        (Vec::new(), false, "without a status byte"),
        (vec![0, 0], false, "malformed status"),
    ];
    for (status, expect_ok, expected_error) in cases {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind fake");
        let fake_addr = listener.local_addr().unwrap();
        let config = Config {
            instance_id: "a".to_string(),
            listen: "127.0.0.1:0".parse().unwrap(),
            peers: vec![
                Member {
                    id: "a".to_string(),
                    addr: "127.0.0.1:0".parse().unwrap(),
                },
                Member {
                    id: "b".to_string(),
                    addr: fake_addr,
                },
            ],
            secret: Some(secret.to_vec()),
            listen_port: 3478,
            tls_port: None,
            dtls_port: None,
            tcp_relay_ports: None,
            tls_listen: Vec::new(),
            dtls_listen: Vec::new(),
            alt_peer: None,
            alt_port: None,
            listen_ipv4: Ipv4Addr::UNSPECIFIED,
            alt_other_ipv4: Ipv4Addr::UNSPECIFIED,
        };
        let (cluster, _listener) = Cluster::bind(config).await.expect("bind a");
        let members = vec![
            Member {
                id: "a".to_string(),
                addr: cluster.listen(),
            },
            Member {
                id: "b".to_string(),
                addr: fake_addr,
            },
        ];
        cluster.set_peers(members).unwrap();
        let hello = cluster.hello().with_id("b");
        let server_hello = hello.clone();
        let server_secret = secret.to_vec();
        let server_status = status.clone();
        let handle = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let _ = fake_hello_connection(
                stream,
                server_hello,
                Some(server_secret),
                Some(server_status),
            )
            .await;
        });
        let peer = cluster.member_by_id("b").expect("peer member exists");
        let result = cluster
            .emit_binding(
                &peer,
                "127.0.0.1:3478".parse().unwrap(),
                "127.0.0.1:5000".parse().unwrap(),
                b"bytes",
            )
            .await;
        match (expect_ok, result) {
            (true, Ok(())) => {}
            (false, Err(message)) => assert!(message.contains(expected_error), "{message}"),
            (_, other) => panic!("status {status:?}: unexpected result {other:?}"),
        }
        let _ = tokio::time::timeout(Duration::from_millis(200), handle).await;
        cluster.shutdown();
    }
}
