//! `rstun`: a standalone RFC 5389 Binding server, with optional RFC 5780
//! NAT behaviour discovery.
//!
//! Why this crate exists: full STUN/TURN servers (coturn et al.) are heavy and
//! need external TLS/libevent stacks plus multi-hundred-line config, while the
//! one thing most deployments actually need — mapping discovery and NAT
//! behaviour discovery — fits in a small dedicated binary. It can run on any
//! host, on whatever NIC that host already has.
//!
//! Naming: crate and binary are both `rstun` — **never** `stun`, because
//! Debian's `stun-client` package already owns `/usr/bin/stun`.
//!
//! License: this repository is MPL-2.0 (see `LICENSE`). MPL is file-level
//! copyleft: changes to these source files stay MPL-2.0, but linking the binary
//! into a larger product does not relicense that product.
//!
//! Scope: `Binding Request` → `Binding Success` with `XOR-MAPPED-ADDRESS`
//! (+ `SOFTWARE`, and the legacy `MAPPED-ADDRESS` with `--mapped-address`),
//! `420 Unknown Attribute` + `UNKNOWN-ATTRIBUTES` when the request carries an
//! attribute this server does not implement, `400 Bad Request` for any other
//! method (unless `--turn` handles it), ignore indications/responses, and (with
//! `--auth-user` / `--realm`) RFC 5389 §10 / RFC 8489 §9.2 authentication.
//! With `--turn` the RFC 8656 relay is enabled ([`turn`]): Allocate / Refresh /
//! CreatePermission / ChannelBind + Send/Data + ChannelData, always behind
//! long-term credentials or TURN REST credentials (startup fails without them).
//! The relay itself is always UDP; the **client** transport may be UDP, TCP,
//! `turns:` (TLS, `tls` feature) or DTLS (`dtls` feature). Without `--turn`
//! nothing TURN-related is parsed, allocated or emitted.
//!
//! With `--alt-listen` the server additionally speaks RFC 5780 (§5 behaviour
//! discovery): responses carry `RESPONSE-ORIGIN` + `OTHER-ADDRESS`, and a
//! `CHANGE-REQUEST` makes the answer leave from the other IP and/or the other
//! port. That needs two public IPs, so it is **opt-in**: without `--alt-listen`
//! the emitted bytes are exactly the pre-RFC-5780 ones.
//!
//! The primary is the **first IPv4 `--listen` in command line order**; every
//! other address (extra IPv4 `--listen`, all `--listen-v6`) is bound as a plain
//! RFC 5389 socket: no `RESPONSE-ORIGIN`/`OTHER-ADDRESS`, and a UDP
//! `CHANGE-REQUEST` there is answered with `420` + `UNKNOWN-ATTRIBUTES` listing
//! `CHANGE-REQUEST` (RFC 5780 §6: this socket cannot honour the change). See
//! [`rfc5780`] for why the four sockets exist and [`protocol`] for the wire
//! format.
//!
//! Two RFC 5780 attributes work without `--alt-listen`, because they are not
//! part of address discovery: `PADDING` (§7.6) is echoed back at the same length
//! so an MTU probe sees an equally large answer, and `RESPONSE-PORT` (§7.5)
//! delivers the answer to a different **destination** port — the reply still
//! leaves from the socket the request arrived on.

use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::PathBuf,
    process::ExitCode,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime},
};

#[cfg(feature = "tls")]
use std::sync::atomic::{AtomicBool, AtomicI64};
#[cfg(feature = "tls")]
use std::time::UNIX_EPOCH;

use clap::{CommandFactory as _, FromArgMatches as _, Parser, Subcommand};
use socket2::{Domain, Protocol, SockAddr, Socket, Type};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::{TcpListener, TcpStream, UdpSocket},
};

mod auth;
/// 多实例：allocation 归属（一致性哈希）与跨实例转发（M1：UDP 客户端）。
mod cluster;
mod crc32;
pub mod limit;
/// 运维面：可选的 `/healthz` + `/metrics`、drain 信号、`RSTUN_*` 映射。
mod ops;
pub mod protocol;
pub mod rfc5780;
/// T1 互操作证据：RFC 5769 向量 + `stun-types` 双向（只在测试构建里编译）。
#[cfg(test)]
mod tests_interop;
/// TURN（RFC 8656）中继：`--turn` 显式开启，强制长期/REST 凭据。
/// 中继本身恒为 UDP；客户端传输可以是 UDP / TCP / `turns:`(TLS) / DTLS。
mod turn;

use protocol::MessageClass;

/// 构建版本串：`26.410.100`，CI 下是 `<标准版本>[-<channel>.<n>][+<sha6>]`。
///
/// 新仓（`github.com/exvlan/rstun`）用 **`RSTUN_BUILD_VERSION`** 注入：CI 与
/// `Dockerfile` 的 `--build-arg` 都写这一个名字；本地构建没有该变量时回落到
/// crate 版本（`Cargo.toml` 的 `version`）。
///
/// `EXVLAN_BUILD_VERSION` **保留为兼容旧构建链路**（记录历史：本 crate 曾作为
/// `exvlan` monorepo 的 workspace member，由 `script/ci/build-version.sh` 只写那一个
/// 变量）。新仓不依赖它，改动时也不要删——删掉会让仍在用旧变量的外部构建静默
/// 掉回 crate 版本。
const BUILD_VERSION: &str = match option_env!("RSTUN_BUILD_VERSION") {
    Some(version) => version,
    None => match option_env!("EXVLAN_BUILD_VERSION") {
        Some(version) => version,
        None => env!("CARGO_PKG_VERSION"),
    },
};

/// Port RFC 5389 assigns to STUN, also coturn's default.
const DEFAULT_PORT: u16 = 3478;
/// Binding requests are tiny — except when they carry RFC 5780 `PADDING` (§7.6),
/// whose whole purpose is to grow the datagram past the path MTU. The buffer is
/// therefore the largest UDP payload a datagram can have: anything smaller would
/// silently truncate (and so drop) exactly the MTU probes `PADDING` exists for.
const UDP_RECV_BUFFER: usize = 65535;
/// A datagram read that fails repeatedly must not spin the runtime.
const RECV_ERROR_BACKOFF: Duration = Duration::from_millis(20);
/// How long a TCP peer may take to deliver one STUN frame.
const TCP_READ_TIMEOUT: Duration = Duration::from_secs(30);
const TCP_LISTEN_BACKLOG: i32 = 1024;
/// Default `--drain-timeout`: how long SIGTERM may take to finish in-flight
/// work before the process exits anyway (design §5).
const DEFAULT_DRAIN_TIMEOUT_SECONDS: u64 = 5;
/// `Binding` method, the only one this server implements.
const BINDING_METHOD: u16 = 0x0001;

/// Which optional transports this binary was compiled with. The startup log
/// prints it so an operator (or a bug report) can tell the lean artifact from
/// the full one without running `cargo tree` — the `--version` string is the same
/// in both builds on purpose (one release, one version).
const BUILD_FEATURES: &str = if cfg!(feature = "dtls") {
    "tls,dtls"
} else if cfg!(feature = "tls") {
    "tls"
} else {
    "lean"
};

/// Command line of `rstun`.
///
/// Two levels on purpose: `rstun server [flags]` leaves room for future
/// subcommands without renaming the binary, and keeps the flag surface
/// identical to the pre-rename CLI (only the subcommand word is new).
///
/// Bare `rstun` prints help and exits **2** (clap's
/// `arg_required_else_help` + `subcommand_required`): no arguments is a usage
/// error, not a request to start a wildcard listener.
#[derive(Parser, Debug, Clone)]
#[command(
    name = "rstun",
    version = BUILD_VERSION,
    about = "Standalone STUN/TURN server (RFC 5389 Binding; RFC 5780 with --alt-listen; RFC 8656 relay over UDP/TCP, turns: (TLS) and DTLS with --turn; standalone STUN over TLS/DTLS)",
    long_about = None,
    arg_required_else_help = true,
    subcommand_required = true,
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug, Clone)]
enum Command {
    /// Serve STUN Binding over UDP (and TCP with --tcp), standalone STUN over
    /// TLS/DTLS (--stun-tls-listen/--stun-dtls-listen); TURN relay with --turn
    /// (UDP/TCP, turns: with the `tls` feature, DTLS with the `dtls` feature)
    Server(Args),
}

/// Flags of `rstun server` (unchanged from the pre-rename CLI).
#[derive(clap::Args, Debug, Clone, Default)]
struct Args {
    /// address to bind over UDP (and TCP with --tcp), repeatable; defaults to 0.0.0.0:3478.
    /// With --alt-listen the first IPv4 address here is the RFC 5780 primary; every other
    /// address (and all --listen-v6) only serves plain Binding
    #[arg(long, value_name = "ADDR")]
    listen: Vec<SocketAddr>,

    /// IPv6 address to bind, repeatable; bound v6-only so it can coexist with --listen.
    /// Never part of RFC 5780: these sockets only serve plain Binding
    #[arg(long, value_name = "ADDR")]
    listen_v6: Vec<SocketAddr>,

    /// second public IP (RFC 5780 "other address"); enables CHANGE-REQUEST,
    /// RESPONSE-ORIGIN and OTHER-ADDRESS. Only the IP is used: the port comes
    /// from --alt-port. Primary = the first IPv4 --listen address; other addresses
    /// (including --listen-v6) stay plain Binding
    #[arg(long, value_name = "ADDR")]
    alt_listen: Option<SocketAddr>,

    /// RFC 5780 "other port"; defaults to the --listen port + 1 with --alt-listen.
    /// With --alt-peer it is mandatory and must be the same on every participating
    /// member. Used as the source port of a `CHANGE-REQUEST` answer and as half of
    /// `OTHER-ADDRESS`. (`RESPONSE-PORT` names a *destination* port and never
    /// refers to this.)
    #[arg(long, value_name = "PORT")]
    alt_port: Option<u16>,

    /// RFC 5780 federation in a cluster: the member id whose listen IP is this
    /// instance's "other address". Needs --cluster-listen, an explicit --alt-port
    /// and a non-empty --cluster-secret; cannot be combined with --alt-listen
    #[arg(long, value_name = "ID")]
    alt_peer: Option<String>,

    /// also answer STUN Binding over TCP on every listen address
    #[arg(long)]
    tcp: bool,

    /// also emit the legacy MAPPED-ADDRESS (0x0001) next to XOR-MAPPED-ADDRESS,
    /// for RFC 3489-era clients; off by default (response bytes stay unchanged).
    /// This only adds an attribute to a modern response; it does not accept
    /// RFC 3489 clients without a magic cookie (see --rfc3489-compat)
    #[arg(long)]
    mapped_address: bool,

    /// accept RFC 3489 classic (no magic cookie) Binding requests over plain
    /// UDP; off by default. Answers only MAPPED-ADDRESS, copying the request's
    /// 4-byte cookie field and 16-byte transaction id. Unauthenticated basic
    /// STUN only: cannot be combined with authentication, --turn or
    /// --alternate-server. UDP only (never TCP/TLS/DTLS)
    #[arg(long)]
    rfc3489_compat: bool,

    /// allow unauthenticated Binding even with credentials/TURN (coturn's
    /// default with --secure-stun off); opt-in, unsigned 200. Needs --turn;
    /// TURN methods still require long-term credentials. Cannot combine with
    /// --no-stun or --alternate-server / --alternate-allow-anonymous
    #[arg(long)]
    allow_anonymous_stun: bool,

    /// TURN-only: ignore STUN Binding requests (no response) on every TURN
    /// listener, including DTLS; TURN methods unchanged. Needs --turn and
    /// cannot combine with STUN-only listeners/options
    #[arg(long)]
    no_stun: bool,

    /// do not bind plain UDP listeners (STUN/TURN UDP); TCP and explicit
    /// TLS/DTLS listeners are unchanged. Needs at least one other client
    /// listener; cannot combine with --rfc3489-compat or RFC 5780 --alt-* flags
    #[arg(long)]
    no_udp: bool,

    /// omit SOFTWARE from STUN Binding success responses (coturn
    /// --no-software-attribute); off by default (response bytes stay
    /// unchanged). TURN responses still carry SOFTWARE
    #[arg(long)]
    no_software_attribute: bool,

    /// validate FINGERPRINT (RFC 5389 §15.5) when a request carries one: it must
    /// be the last attribute and its CRC must match. Off by default, so a request
    /// without FINGERPRINT is answered exactly as before
    #[arg(long)]
    check_fingerprint: bool,

    /// what a FINGERPRINT with a wrong CRC gets: `answer` = 400 Bad Request (the
    /// default), `drop` = no response. `drop` needs --check-fingerprint
    #[arg(long, value_name = "ACTION", value_enum, default_value = "answer")]
    fingerprint_action: FingerprintAction,

    /// append FINGERPRINT (RFC 5389 §15.5) as the last attribute of STUN
    /// Binding responses (success and error paths); off by default (response
    /// bytes stay unchanged). Independent of --check-fingerprint, which
    /// validates requests. 500 Server Error and TURN responses are not changed
    #[arg(long)]
    fingerprint: bool,

    /// answer authenticated Binding requests with `300 Try Alternate` +
    /// ALTERNATE-SERVER (RFC 5389 §15.6 / §15.11, RFC 8489 §14.8) after
    /// successful authentication, signed with the request's integrity key;
    /// repeatable, only the first address is used. Requires authentication (or
    /// --alternate-allow-anonymous); redirect wins over RFC 5780 and 420
    #[arg(long, value_name = "ADDR")]
    alternate_server: Vec<SocketAddr>,

    /// allow anonymous 300 Try Alternate before authentication (still needs
    /// --alternate-server). This keeps the pre-compliance unsigned redirect and
    /// deviates from RFC 5389 §15.6 / RFC 8489 §14.8 (which require credentials
    /// and a signed response); off by default
    #[arg(long)]
    alternate_allow_anonymous: bool,

    /// log every Binding request with its source and mapped address
    #[arg(long)]
    verbose: bool,

    /// per-source-IP token bucket (req/s), UDP and TCP; bare flag = 200.
    /// Sources named by --allow skip this bucket; off by default
    #[arg(long, value_name = "REQ/S", num_args = 0..=1, default_missing_value = "200")]
    rate_limit: Option<u32>,

    /// burst size of the --rate-limit bucket; defaults to 2x its rate
    #[arg(long, value_name = "N")]
    rate_burst: Option<u32>,

    /// per source IP+port token bucket (req/s); bare flag = 20
    #[arg(long, value_name = "REQ/S", num_args = 0..=1, default_missing_value = "20")]
    rate_limit_port: Option<u32>,

    /// server-wide token bucket (req/s): the last line before the sockets
    #[arg(long, value_name = "REQ/S")]
    global_rate: Option<u32>,

    /// cap on work held at once: one slot per UDP datagram (until answered) and
    /// per TCP connection (until closed). Over the cap, datagrams are dropped
    /// and connections refused
    #[arg(long, value_name = "N")]
    max_inflight: Option<u32>,

    /// refuse RESPONSE-PORT / CHANGE-REQUEST requests shorter than BYTES
    /// (default 20 = the STUN header; a 28-byte RFC 5780 probe must pass).
    /// Raising it trades RFC 5780 compatibility for a stricter floor
    #[arg(long, value_name = "BYTES")]
    reflect_min_request: Option<usize>,

    /// refuse RESPONSE-PORT / CHANGE-REQUEST requests whose answer would exceed
    /// `max(request x RATIO, request + 48)` (default 2.0; the 48 bytes are the
    /// fixed XOR + MAPPED + RFC 5780 address attributes, SOFTWARE is omitted
    /// for small probes). Enables the guard
    #[arg(long, value_name = "RATIO")]
    reflect_ratio: Option<f64>,

    /// CIDR whose sources bypass the per-source rate limits and the reflection
    /// guard, repeatable
    #[arg(long = "allow", value_name = "CIDR")]
    allow: Vec<limit::IpNet>,

    /// CIDR whose sources are refused outright, repeatable; wins ties with --allow
    #[arg(long = "deny", value_name = "CIDR")]
    deny: Vec<limit::IpNet>,

    /// short-term credential user name (RFC 5389 §10.1); needs --auth-pass.
    /// Short-term only applies without --realm: the key is the password itself
    #[arg(long, value_name = "USER")]
    auth_user: Option<String>,

    /// password of --auth-user (short-term) or of the single long-term user
    #[arg(long, value_name = "PASS")]
    auth_pass: Option<String>,

    /// file with one `user:password` per line ('#' comments and blank lines
    /// ignored); repeatable users for long-term, or several short-term users
    #[arg(long, value_name = "PATH")]
    auth_file: Option<PathBuf>,

    /// long-term credential realm (RFC 5389 §10.2); turns on the 401/438 flow.
    /// Needs --auth-secret and at least one user
    #[arg(long, value_name = "REALM")]
    realm: Option<String>,

    /// secret that signs the stateless NONCE (any string; the same value on
    /// every instance makes nonces interchangeable). Required with --realm
    #[arg(long, value_name = "SECRET")]
    auth_secret: Option<String>,

    /// NONCE lifetime in seconds (default 3600); only meaningful with --realm
    #[arg(long, value_name = "SECONDS")]
    nonce_lifetime: Option<u64>,

    /// long-term only: refuse legacy MD5 credentials (401 unless the client
    /// uses SHA256); an explicit PASSWORD-ALGORITHM=MD5 is not advertised and
    /// gets 400, while explicit SHA256 negotiation is accepted. Needs --realm
    #[arg(long)]
    auth_require_sha256: bool,

    /// serve `GET /healthz` (readiness) and `GET /metrics` (Prometheus text) on
    /// this TCP address, e.g. 127.0.0.1:9100. Off by default: without it no
    /// HTTP listener, no extra task and no change to the STUN paths
    #[arg(long, value_name = "ADDR")]
    health_listen: Option<SocketAddr>,

    /// cap on concurrent connections to the ops endpoint (default 64). A
    /// connection over the cap gets an immediate 503 and is closed, never
    /// queued — queueing would keep the fd the flood is trying to exhaust.
    /// Only meaningful with --health-listen
    #[arg(long, value_name = "N")]
    health_max_connections: Option<usize>,

    /// how long a SIGTERM may take to drain in-flight work before exiting
    /// anyway (seconds, default 5; 0 = stop immediately). The exit code stays 0
    #[arg(long, value_name = "SECONDS")]
    drain_timeout: Option<u64>,

    /// enable the TURN (RFC 8656) relay on the STUN sockets (UDP/TCP client
    /// transports; turns:/DTLS need the tls/dtls build features). Requires
    /// long-term credentials: --realm, --auth-secret and at least one user
    #[arg(long)]
    turn: bool,

    /// TURN relay port range, inclusive (`LO-HI`, default 49152-65535).
    /// Choose a range outside `net.ipv4.ip_local_port_range`
    #[arg(long, value_name = "LO-HI")]
    relay_ports: Option<String>,

    /// TURN: cap on concurrent allocations per authenticated user (default 8)
    #[arg(long, value_name = "N")]
    max_allocations_per_user: Option<usize>,

    /// TURN: cap on concurrent allocations per client IP (default 16)
    #[arg(long, value_name = "N")]
    max_allocations_per_ip: Option<usize>,

    /// TURN: cap on permissions per allocation (default 10)
    #[arg(long, value_name = "N")]
    permission_limit: Option<usize>,

    /// TURN: allocation lifetime in seconds (default 600, max 3600). Also caps
    /// whatever LIFETIME a client asks for
    #[arg(long, value_name = "SECONDS")]
    allocation_lifetime: Option<u64>,

    /// TURN over TLS (`turns:`) listen address, repeatable. Needs --tls-cert,
    /// --tls-key and a build with the `tls` feature (cargo build --features
    /// tls,dtls); TLS and plaintext never share a port (no ALPN sniffing)
    #[arg(long, value_name = "ADDR")]
    turn_tls_listen: Vec<SocketAddr>,

    /// TURN over DTLS (1.2) listen address, repeatable. Needs --tls-cert,
    /// --tls-key (ECDSA P-256 or Ed25519: what webrtc-dtls supports) and a
    /// build with the `dtls` feature
    #[arg(long, value_name = "ADDR")]
    turn_dtls_listen: Vec<SocketAddr>,

    /// Standalone STUN over TLS (STUN Binding only, no --turn or credentials
    /// needed) listen address, repeatable. Needs --tls-cert, --tls-key and a
    /// build with the `tls` feature (cargo build --features tls,dtls);
    /// advertises ALPN `stun.nat-discovery`
    #[arg(long, value_name = "ADDR")]
    stun_tls_listen: Vec<SocketAddr>,

    /// Standalone STUN over DTLS (1.2, STUN Binding only, no --turn or
    /// credentials needed) listen address, repeatable. Needs --tls-cert,
    /// --tls-key (ECDSA P-256 or Ed25519) and a build with the `dtls` feature
    #[arg(long, value_name = "ADDR")]
    stun_dtls_listen: Vec<SocketAddr>,

    /// PEM certificate chain for --turn-tls-listen / --turn-dtls-listen /
    /// --stun-tls-listen / --stun-dtls-listen
    #[arg(long, value_name = "PATH")]
    tls_cert: Option<PathBuf>,

    /// PEM private key for --turn-tls-listen / --turn-dtls-listen /
    /// --stun-tls-listen / --stun-dtls-listen (unencrypted PKCS#8, e.g.
    /// `openssl genpkey`)
    #[arg(long, value_name = "PATH")]
    tls_key: Option<PathBuf>,

    /// Certificate rotation poll interval in seconds (default 30; 0 = no
    /// polling, SIGHUP only). Needs a secure listener: --turn-tls-listen /
    /// --turn-dtls-listen / --stun-tls-listen / --stun-dtls-listen. Windows
    /// has no SIGHUP, so 0 is refused there
    #[arg(long, value_name = "SECONDS")]
    tls_cert_poll: Option<u64>,

    /// TURN REST API shared secret (coturn `use-auth-secret`):
    /// username = `<expiry>:<label>`, password = base64(HMAC-SHA1(secret,
    /// username)). Needs --realm and --auth-secret; wins over stored users
    #[arg(long, value_name = "SECRET")]
    rest_secret: Option<String>,

    /// TURN: per-allocation bandwidth cap in bytes/second, each direction
    /// (default 1 MiB/s; 0 = unlimited). Over the cap packets are dropped
    #[arg(long, value_name = "BYTES/S")]
    turn_bandwidth: Option<u64>,

    /// TURN: also serve RFC 6062 **TCP allocations** (`REQUESTED-TRANSPORT=6`):
    /// outbound `Connect` + `ConnectionBind`, plus the inbound half — a peer
    /// dialling the relay address is accepted, checked against the permission
    /// table and announced with a `ConnectionAttempt` on the control connection.
    /// Off by default: without it a TCP Allocate is still `442` and the
    /// byte-frozen path is untouched
    #[arg(long)]
    turn_tcp_relay: bool,

    /// TURN RFC 6062 **TCP** relay port range (`LO-HI`, default: same as
    /// --relay-ports). In a cluster this is required and must be disjoint from
    /// --relay-ports and from the other members' ranges (each instance owns a
    /// segment; the TCP listener uses SO_REUSEPORT, so an overlap would let two
    /// instances accept the same peer)
    #[arg(long, value_name = "LO-HI")]
    tcp_relay_ports: Option<String>,

    /// multi-instance TURN: bind the internal control/data channel here (TCP,
    /// plus UDP on the same port). Every instance must agree on the member list.
    /// Needs --turn; without it nothing changes
    #[arg(long, value_name = "ADDR")]
    cluster_listen: Option<SocketAddr>,

    /// multi-instance TURN member, repeatable: `id@addr` naming that instance's
    /// --cluster-listen address. List the whole cluster on every instance
    #[arg(long, value_name = "ID@ADDR")]
    cluster_peer: Vec<String>,

    /// multi-instance TURN: HMAC-SHA256 secret shared by every member. Required
    /// when --cluster-listen / --cluster-peer use a public address
    #[arg(long, value_name = "SECRET")]
    cluster_secret: Option<String>,

    /// multi-instance TURN: this instance's id (default: the
    /// --cluster-listen address). Must match the id other members list for it
    #[arg(long, value_name = "ID")]
    cluster_instance_id: Option<String>,
}

/// What an invalid `FINGERPRINT` gets (`--fingerprint-action`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum)]
enum FingerprintAction {
    /// `400 Bad Request` (RFC 5389 §15.5 makes a bad fingerprint a bad message).
    #[default]
    Answer,
    /// No response at all — for deployments that do not want to answer probes
    /// with a broken fingerprint (still counted, see `ServerStats`).
    Drop,
}

/// Counters reported when the server stops; also what `--verbose` helps debug.
///
/// It also carries the [`ops::Lifecycle`] (drain signal + in-flight count). That
/// is deliberate: every listener already holds `Arc<ServerStats>`, so putting it
/// here keeps `serve_udp` / `serve_tcp` signatures — and therefore the default,
/// byte-frozen path — untouched.
#[derive(Debug, Default)]
pub struct ServerStats {
    received: AtomicU64,
    answered: AtomicU64,
    dropped: AtomicU64,
    /// Requests rejected because of a bad `FINGERPRINT` (`--check-fingerprint`).
    fingerprint_rejected: AtomicU64,
    /// `recv_from` / `accept` failures (one listener read, one metric label).
    udp: TransportCounts,
    tcp: TransportCounts,
    /// Connections refused by the ops endpoint's `--health-max-connections`.
    /// Kept apart from the STUN counters on purpose: it says nothing about STUN
    /// traffic (and never fires without `--health-listen`).
    ops_rejected: AtomicU64,
    lifecycle: ops::Lifecycle,
    /// TURN table, set once at startup when `--turn` is on. `None` (the
    /// default) means the whole TURN path is skipped: no parse, no table, no
    /// `/metrics` lines — the pre-TURN bytes stay frozen.
    turn: std::sync::OnceLock<Arc<turn::Turn>>,
    /// TLS/DTLS certificate material bookkeeping, set once at startup when a
    /// secure listener is configured. Absent in a lean build, and `None` for a
    /// `--turn` server without `turns:`/DTLS, so the non-TLS label set keeps
    /// exactly the T1 rows.
    #[cfg(feature = "tls")]
    secure: std::sync::OnceLock<Arc<SecureStats>>,
}

/// Per-transport outcome buckets for `rstun_requests_total`.
///
/// Every message is counted **once** per bucket, so `ok + error + ignored +
/// dropped` is the number of messages the transport saw — except that a
/// `--fingerprint-action drop` request is counted in `dropped` (the guard's
/// bucket) *and* in `ignored` (the decision). The rows are independent
/// counters; the exit log's `received/answered/dropped` triple keeps its
/// existing meaning, including the documented `received != answered + dropped`
/// cases (`.trellis/spec/backend/abuse-guard.md` §4).
#[derive(Debug, Default)]
struct TransportCounts {
    ok: AtomicU64,
    error: AtomicU64,
    ignored: AtomicU64,
    dropped: AtomicU64,
    socket_errors: AtomicU64,
}

/// A snapshot of one transport's buckets (`/metrics`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Buckets {
    pub ok: u64,
    pub error: u64,
    pub ignored: u64,
    pub dropped: u64,
    pub socket_errors: u64,
}

impl TransportCounts {
    fn bump(&self, counter: &AtomicU64) -> u64 {
        counter.fetch_add(1, Ordering::Relaxed) + 1
    }

    fn snapshot(&self) -> Buckets {
        Buckets {
            ok: self.ok.load(Ordering::Relaxed),
            error: self.error.load(Ordering::Relaxed),
            ignored: self.ignored.load(Ordering::Relaxed),
            dropped: self.dropped.load(Ordering::Relaxed),
            socket_errors: self.socket_errors.load(Ordering::Relaxed),
        }
    }
}

impl ServerStats {
    /// `(received, answered, dropped)`.
    pub fn counters(&self) -> (u64, u64, u64) {
        (
            self.received.load(Ordering::Relaxed),
            self.answered.load(Ordering::Relaxed),
            self.dropped.load(Ordering::Relaxed),
        )
    }

    /// Requests whose `FINGERPRINT` was absent-but-invalid, misplaced or wrong.
    pub fn fingerprint_rejected(&self) -> u64 {
        self.fingerprint_rejected.load(Ordering::Relaxed)
    }

    /// `ok/error/ignored/dropped` (+ socket errors) for one transport.
    pub(crate) fn buckets(&self, transport: Transport) -> Buckets {
        self.buckets_of(transport).snapshot()
    }

    fn buckets_of(&self, transport: Transport) -> &TransportCounts {
        match transport {
            Transport::Udp => &self.udp,
            Transport::Tcp => &self.tcp,
        }
    }

    /// The drain signal every listener selects on.
    pub fn lifecycle(&self) -> &ops::Lifecycle {
        &self.lifecycle
    }

    pub fn is_draining(&self) -> bool {
        self.lifecycle.is_draining()
    }

    pub fn begin_drain(&self) {
        self.lifecycle.begin();
    }

    pub fn subscribe_drain(&self) -> tokio::sync::watch::Receiver<bool> {
        self.lifecycle.subscribe()
    }

    /// One unit of in-flight work; see [`ops::Lifecycle::enter`].
    pub fn enter(&self) -> ops::InFlight {
        self.lifecycle.enter()
    }

    pub async fn wait_idle(&self, deadline: tokio::time::Instant) -> u64 {
        self.lifecycle.wait_idle(deadline).await
    }

    fn transport(&self, transport: Transport) -> &TransportCounts {
        self.buckets_of(transport)
    }

    fn count_received(&self, _transport: Transport) {
        self.received.fetch_add(1, Ordering::Relaxed);
    }

    /// A response was sent.
    fn count_answered(&self, transport: Transport) {
        self.answered.fetch_add(1, Ordering::Relaxed);
        let counts = self.transport(transport);
        counts.bump(&counts.ok);
    }

    /// Refused by policy (rate limit, in-flight cap, reflection guard, unframable
    /// payload). Part of the legacy `dropped` total.
    fn count_dropped(&self, transport: Transport) {
        self.dropped.fetch_add(1, Ordering::Relaxed);
        let counts = self.transport(transport);
        counts.bump(&counts.dropped);
    }

    /// malformed / internal failure: also a `dropped` in the legacy total, but
    /// its own bucket so `/metrics` can tell "we refused it" from "we could not
    /// read it".
    fn count_error(&self, transport: Transport) {
        self.dropped.fetch_add(1, Ordering::Relaxed);
        let counts = self.transport(transport);
        counts.bump(&counts.error);
    }

    /// Well-formed message we deliberately stay silent about.
    fn count_ignored(&self, transport: Transport) {
        let counts = self.transport(transport);
        counts.bump(&counts.ignored);
    }

    /// A socket read/accept failure (not a message: no request is counted).
    fn count_socket_error(&self, transport: Transport) {
        let counts = self.transport(transport);
        counts.bump(&counts.socket_errors);
    }

    fn count_fingerprint_rejected(&self) {
        self.fingerprint_rejected.fetch_add(1, Ordering::Relaxed);
    }

    /// `/metrics`: connections the ops endpoint refused over its cap.
    pub fn ops_rejected(&self) -> u64 {
        self.ops_rejected.load(Ordering::Relaxed)
    }

    pub(crate) fn count_ops_rejected(&self) {
        self.ops_rejected.fetch_add(1, Ordering::Relaxed);
    }

    /// The TURN table, when `--turn` was given. `None` keeps every TURN path —
    /// request dispatch, relay tasks and `/metrics` — out of the process.
    pub(crate) fn turn(&self) -> Option<&Arc<turn::Turn>> {
        self.turn.get()
    }

    /// Install the TURN table once, at startup.
    pub(crate) fn set_turn(&self, turn: Arc<turn::Turn>) {
        let _ = self.turn.set(turn);
    }

    /// Certificate reload bookkeeping, when a secure listener is configured.
    #[cfg(feature = "tls")]
    pub(crate) fn secure(&self) -> Option<&Arc<SecureStats>> {
        self.secure.get()
    }

    /// Install the certificate bookkeeping once, at startup.
    #[cfg(feature = "tls")]
    pub(crate) fn set_secure(&self, secure: Arc<SecureStats>) {
        let _ = self.secure.set(secure);
    }
}

/// Certificate reload bookkeeping for the secure listeners (`turns:`, TURN
/// DTLS, standalone STUN TLS and standalone STUN DTLS).
///
/// Deliberately separate from [`turn::Counters`]: a `--turn` server without a
/// secure listener must not grow these metric families, and a lean build does
/// not compile this type at all.
///
/// The two metric families (`rstun_turn_tls_*` and `rstun_stun_tls_*`) share
/// the same counters and expiry value; `turn_scope` / `stun_scope` record which
/// listener roles this start actually configured, so `/metrics` emits only the
/// families that match (both when both roles are configured).
#[cfg(feature = "tls")]
#[derive(Debug, Default)]
pub struct SecureStats {
    reload_ok: AtomicU64,
    reload_failed: AtomicU64,
    /// Unix seconds of the current leaf certificate's `notAfter`; `0` means
    /// "could not parse", which the gauge reports as `-1` (design §3.1).
    not_after: AtomicI64,
    turn_scope: AtomicBool,
    stun_scope: AtomicBool,
}

/// One consistent read of [`SecureStats`] (`/metrics` and the exit log).
#[cfg(feature = "tls")]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SecureSnapshot {
    pub reload_ok: u64,
    pub reload_failed: u64,
    /// `notAfter - now` in seconds; negative means already expired, `-1` means
    /// the validity could not be parsed.
    pub cert_expires_seconds: i64,
}

#[cfg(feature = "tls")]
impl SecureStats {
    /// A reload parsed and swapped in a complete new material set.
    pub fn count_reload_ok(&self) {
        self.reload_ok.fetch_add(1, Ordering::Relaxed);
    }

    /// A reload was rejected after its retry: old material stays in service.
    pub fn count_reload_failure(&self) {
        self.reload_failed.fetch_add(1, Ordering::Relaxed);
    }

    /// Record the current leaf's `notAfter`; `None` marks it unparseable.
    pub fn set_not_after(&self, not_after: Option<i64>) {
        self.not_after
            .store(not_after.unwrap_or(0), Ordering::Relaxed);
    }

    /// This start configured a TURN secure listener (`--turn-tls-listen` /
    /// `--turn-dtls-listen`): emit `rstun_turn_tls_*`.
    pub fn set_turn_scope(&self) {
        self.turn_scope.store(true, Ordering::Relaxed);
    }

    /// This start configured a standalone STUN secure listener
    /// (`--stun-tls-listen` / `--stun-dtls-listen`): emit `rstun_stun_tls_*`.
    pub fn set_stun_scope(&self) {
        self.stun_scope.store(true, Ordering::Relaxed);
    }

    pub fn turn_scope(&self) -> bool {
        self.turn_scope.load(Ordering::Relaxed)
    }

    pub fn stun_scope(&self) -> bool {
        self.stun_scope.load(Ordering::Relaxed)
    }

    pub fn snapshot(&self) -> SecureSnapshot {
        let not_after = self.not_after.load(Ordering::Relaxed);
        let cert_expires_seconds = if not_after == 0 {
            -1
        } else {
            not_after - unix_seconds_now()
        };
        SecureSnapshot {
            reload_ok: self.reload_ok.load(Ordering::Relaxed),
            reload_failed: self.reload_failed.load(Ordering::Relaxed),
            cert_expires_seconds,
        }
    }
}

/// Current Unix time in whole seconds (saturating on a pre-1970 clock).
#[cfg(feature = "tls")]
fn unix_seconds_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// What to do with one inbound message.
#[derive(Debug)]
enum Decision {
    /// Send these bytes back to the peer from the socket that received them.
    Respond(Vec<u8>),
    /// RFC 5780: the answer must leave from *another* socket — `CHANGE-REQUEST`
    /// (§7.2), because the client asserts on that socket's source address —
    /// and/or be delivered to *another destination port* — `RESPONSE-PORT`
    /// (§7.5), which never changes the source address.
    RespondFrom {
        from: SocketAddr,
        to: SocketAddr,
        bytes: Vec<u8>,
    },
    /// Well-formed STUN that a Binding-only server must stay silent about.
    Ignore(&'static str),
    /// RFC 6062 §5.4: a `ConnectionBind` succeeded. Write `response` on this
    /// stream, then stop parsing STUN frames: the connection is now the raw-byte
    /// **client data connection** identified by `id`. Only reachable on a
    /// TCP/TLS TURN connection with `--turn-tcp-relay`.
    Bind { response: Vec<u8>, id: u32 },
    /// Multi-instance `ConnectionBind`: the pending peer data connection lives
    /// on `owner`; write `response`, then relay raw bytes over the cluster.
    BoundRemote { response: Vec<u8>, owner: String },
}

/// Which transport a message arrived on; RFC 5780 `CHANGE-REQUEST` is UDP-only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Transport {
    Udp,
    Tcp,
}

/// Everything a listener needs besides its own socket: which addresses this
/// process serves, and which optional response shapes are enabled.
///
/// The `udp` table answers "where did this datagram arrive?" and "which socket
/// may answer it?": RFC 5780 `CHANGE-REQUEST` (§7.2) can only pick a socket we
/// actually hold, so a requested address that is not in this table is ignored
/// rather than faked. `RESPONSE-PORT` (§7.5) needs no table at all — it names a
/// *destination* port, which this process does not have to hold.
#[derive(Debug, Default)]
struct ServerContext {
    /// `Some` iff `--alt-listen`: enables `RESPONSE-ORIGIN`, `OTHER-ADDRESS` and
    /// `CHANGE-REQUEST` (the "other address" pair that needs a second IP).
    plan: Option<rfc5780::Plan>,
    /// `Some` after cluster startup validation iff this instance participates in
    /// an RFC 5780 federation ring (`--alt-peer`). A federated instance never
    /// also has a local `plan`.
    federation: OnceLock<rfc5780::FederationPlan>,
    /// Every bound UDP socket, keyed by its bound local address.
    udp: Vec<(SocketAddr, Arc<UdpSocket>)>,
    /// `--mapped-address`: also emit the pre-XOR `MAPPED-ADDRESS`.
    mapped_address: bool,
    /// `--rfc3489-compat`: accept classic no-magic-cookie Binding over plain
    /// UDP and answer with a classic frame (only `MAPPED-ADDRESS`).
    rfc3489_compat: bool,
    /// `--no-software-attribute`: omit `SOFTWARE` from STUN Binding success
    /// responses (TURN responses keep their own `SOFTWARE`).
    hide_software: bool,
    /// `--fingerprint`: append `FINGERPRINT` as the last attribute of STUN
    /// Binding responses (`decide_guarded` finalize). Off = byte-frozen default.
    respond_fingerprint: bool,
    /// Abuse guard; `None` unless at least one `--rate-limit`-family flag was
    /// given, so the default path allocates nothing and checks nothing.
    admission: Option<Arc<limit::Admission>>,
    /// `--check-fingerprint`: validate `FINGERPRINT` and pick what an invalid one
    /// gets. `None` = off (the attribute is ignored, as before).
    fingerprint: Option<FingerprintAction>,
    /// `--alternate-server`: answer Binding requests with `300 Try Alternate` +
    /// `ALTERNATE-SERVER` pointing here. Strict by default: only after an
    /// authenticated request, signed, and only to a target of the peer's
    /// address family.
    alternate_server: Option<SocketAddr>,
    /// `--alternate-allow-anonymous`: keep the legacy pre-auth, unsigned 300
    /// (an explicit RFC 5389 §15.6 / RFC 8489 §14.8 deviation). Off by default.
    alternate_allow_anonymous: bool,
    /// Configured credentials; `None` (the default) means the authentication
    /// attributes are ignored exactly as before (RFC 5389 §10.2.2 allows a
    /// client to send them unprompted).
    auth: Option<auth::Auth>,
    /// `--allow-anonymous-stun`: treat every Binding request as anonymous even
    /// with credentials/TURN configured (unsigned 200, no auth counting). TURN
    /// methods still require long-term credentials via `auth`.
    allow_anonymous_stun: bool,
    /// `--no-stun`: ignore modern Binding requests (no response) on every
    /// TURN listener; TURN methods and ChannelData are unchanged.
    no_stun: bool,
}

impl ServerContext {
    /// Binding requires authentication iff credentials are configured and
    /// `--allow-anonymous-stun` is not set. TURN methods always use `auth`.
    fn binding_requires_auth(&self) -> bool {
        self.auth.is_some() && !self.allow_anonymous_stun
    }
}

impl ServerContext {
    /// UDP: one datagram = one unit of work, so in-flight slot + rate checks
    /// happen together.
    ///
    /// `None` = guard off (the caller keeps the plain path). `Some(Err)` = do
    /// not process the datagram. `Some(Ok(permit))` = the caller must keep the
    /// permit alive until the answer has been sent (that is what the in-flight
    /// cap counts).
    fn admit(&self, peer: SocketAddr) -> Option<Result<limit::Permit, limit::Refusal>> {
        self.admission
            .as_ref()
            .map(|admission| admission.admit(peer, std::time::Instant::now()))
    }

    /// TCP `accept`: take an in-flight slot for the connection's lifetime.
    /// One idle connection holds no request, but it does hold an fd and a task.
    fn acquire_inflight(&self) -> Option<Result<limit::Permit, limit::Refusal>> {
        self.admission
            .as_ref()
            .map(|admission| admission.acquire_inflight())
    }

    /// TCP per request: the rate buckets only (the slot is already held by the
    /// connection, and re-counting it would halve `--max-inflight`).
    fn check_rates(&self, peer: SocketAddr) -> Option<Result<(), limit::Refusal>> {
        self.admission
            .as_ref()
            .map(|admission| admission.check_rates(peer, std::time::Instant::now()))
    }
}

impl ServerContext {
    fn socket_for(&self, address: SocketAddr) -> Option<&Arc<UdpSocket>> {
        self.udp
            .iter()
            .find(|(local, _)| *local == address)
            .map(|(_, socket)| socket)
    }

    /// Store the validated federated RFC 5780 plan (startup only).
    fn set_federation(&self, plan: rfc5780::FederationPlan) {
        let _ = self.federation.set(plan);
    }

    fn federation(&self) -> Option<&rfc5780::FederationPlan> {
        self.federation.get()
    }

    fn is_federated(&self) -> bool {
        self.federation.get().is_some()
    }

    /// Is `local` the federated alt-port socket (STUN Binding only, no TURN)?
    fn is_federation_alt_socket(&self, local: SocketAddr) -> bool {
        self.federation
            .get()
            .is_some_and(|plan| plan.alt() == local)
    }

    /// The socket a `CHANGE-REQUEST` arriving on `local` should answer from.
    /// `None` when `local` is not an RFC 5780 plan socket or no change applies.
    fn changed_socket(
        &self,
        local: SocketAddr,
        request: protocol::ChangeRequest,
    ) -> Option<SocketAddr> {
        if let Some(plan) = self.plan {
            if plan.is_plan_socket(local) {
                return Some(plan.changed(local, request));
            }
            return None;
        }
        self.federation.get()?.changed(local, request)
    }

    /// RFC 5780 attributes for a request arriving on `incoming_local` and
    /// answered from `from`.
    ///
    /// Only the sockets belonging to the active plan (local four-socket plan or
    /// the two federated local sockets and their pairs) get them. Extra
    /// `--listen` addresses and every `--listen-v6` socket answer as plain
    /// RFC 5389: they have no defined "other address", and pairing a v6 `local`
    /// with a v4 `OTHER-ADDRESS` would be a protocol error.
    fn addresses(
        &self,
        incoming_local: SocketAddr,
        from: SocketAddr,
    ) -> Option<protocol::ResponseAddresses> {
        if let Some(plan) = self.plan {
            if !plan.is_plan_socket(incoming_local) || !plan.is_plan_socket(from) {
                return None;
            }
            return Some(protocol::ResponseAddresses {
                origin: from,
                other: plan.other_of(from),
            });
        }
        let plan = self.federation.get()?;
        let pair = plan.pair_for_local(incoming_local)?;
        if !pair.is_plan_socket(from) {
            return None;
        }
        Some(protocol::ResponseAddresses {
            origin: from,
            other: pair.other_of(from),
        })
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    // Two-phase parse: the `ArgMatches` are what tell [`ops::apply_env`] which
    // flags the operator actually wrote (as opposed to clap's defaults), so the
    // command line can win over `RSTUN_*` without a second, divergent parser.
    let matches = Cli::command().get_matches();
    let cli = match Cli::from_arg_matches(&matches) {
        Ok(cli) => cli,
        Err(error) => error.exit(),
    };
    let server_matches = matches
        .subcommand_matches("server")
        .cloned()
        .unwrap_or_else(|| unreachable!("clap requires a subcommand"));

    match cli.command {
        Command::Server(mut args) => {
            // `RSTUN_*` 必须在日志初始化**之前**应用：`RSTUN_VERBOSE=1` 要和
            // `--verbose` 一样把过滤器调到 debug，晚一步就只影响服务而不影响日志。
            // （`apply_env` 只在成功时才改 `args`，所以失败路径仍能用命令行值初始化日志。）
            let applied =
                ops::apply_env(&mut args, &server_matches, &|name| std::env::var(name).ok());

            // 日志初始化失败不阻断服务：与内核主路径一致，没有日志也好过起不来。
            if let Err(error) = init_logging(args.verbose) {
                eprintln!("[rstun] failed to initialize logging: {error:#}");
            }

            let applied = match applied {
                Ok(applied) => applied,
                Err(message) => {
                    tracing::error!(%message, "rstun: invalid environment configuration");
                    return ExitCode::FAILURE;
                }
            };

            run(args, applied).await
        }
    }
}

/// 控制台日志：`RUST_LOG` 优先，否则 `--verbose` 决定 info/debug。
///
/// 不再写滚动文件（内核那套 `exvlan_rpc::log` 会把文件日志的路径/轮转一起
/// 拖进来）：容器与 systemd 都直接采 stdout/stderr。
fn init_logging(verbose: bool) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let default_level = if verbose { "debug" } else { "info" };
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(default_level));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .try_init()?;
    Ok(())
}

/// Work out which addresses to bind, and whether RFC 5780 is on.
///
/// Split from [`run`] so the CLI contract is unit-testable without binding
/// anything or touching the process exit path. Three rules matter:
///
/// * the returned list is **every** `--listen` / `--listen-v6` address (sorted,
///   deduped) — [`bind`] adds the RFC 5780 four-socket set on top;
/// * with `--alt-listen`, the primary is the **first IPv4 `--listen` in command
///   line order** — sorting is for binding only, never for choosing it;
/// * `--listen-v6` never participates in RFC 5780 (change-ip is IPv4): those
///   addresses only serve plain Binding.
fn resolve_listen(args: &Args) -> Result<(Vec<SocketAddr>, Option<rfc5780::Plan>), String> {
    let mut addresses = args.listen.clone();
    addresses.extend(args.listen_v6.iter().copied());
    if addresses.is_empty() {
        addresses.push(SocketAddr::from(([0, 0, 0, 0], DEFAULT_PORT)));
    }
    // 排序/去重只服务「绑定」这一步。primary 必须在排序**之前**按 CLI 顺序取，
    // 否则 `--listen .8 --listen .5` 会静默把 primary 变成 .5。
    addresses.sort_unstable();
    addresses.dedup();

    if args.alt_peer.is_some() && args.alt_listen.is_some() {
        return Err(
            "--alt-peer cannot be combined with --alt-listen: --alt-peer uses another cluster \
             member's IP (cluster federation), --alt-listen binds a second local IP"
                .to_string(),
        );
    }
    if args.cluster_listen.is_some() && args.alt_listen.is_some() {
        return Err(
            "--alt-listen cannot be used with --cluster-listen: a member only owns one IP in a \
             cluster; use --alt-peer <ID> --alt-port <PORT> for federated RFC 5780, or run a \
             standalone single-instance RFC 5780 endpoint without --cluster-listen"
                .to_string(),
        );
    }
    if args.cluster_listen.is_some() && args.alt_peer.is_none() && args.alt_port.is_some() {
        return Err(
            "--alt-port in a cluster needs --alt-peer <ID>: a standalone --alt-port has no \
             second IP; use --alt-peer <ID> --alt-port <PORT> for federated RFC 5780, or run a \
             standalone single-instance RFC 5780 endpoint with --alt-listen"
                .to_string(),
        );
    }

    let Some(other) = args.alt_listen else {
        if args.alt_peer.is_none() && args.alt_port.is_some() {
            return Err(
                "--alt-port only makes sense together with --alt-listen or --alt-peer (RFC 5780)"
                    .to_string(),
            );
        }
        return Ok((addresses, None));
    };

    // primary = 命令行顺序里第一个 IPv4 `--listen`。
    let primary = match args.listen.iter().copied().find(SocketAddr::is_ipv4) {
        Some(primary) => primary,
        // `--listen` 里只有 v6（含 v6 通配）：交给 `Plan::from_cli`，它给出的
        // 「concrete --listen」/ 同族错误与改造前一致，比「缺 v4」更准确。
        None => match args.listen.first().copied() {
            Some(first) => first,
            // 完全没给地址：沿用默认通配，仍由 `Plan::from_cli` 报 wildcard。
            None if args.listen_v6.is_empty() => addresses[0],
            None => {
                return Err(format!(
                    "--alt-listen needs an IPv4 --listen address: RFC 5780 CHANGE-REQUEST flips \
                     between two IPv4 addresses, and --listen-v6 ({}) only serves plain Binding",
                    args.listen_v6
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        },
    };
    let plan = rfc5780::Plan::from_cli(primary, other, args.alt_port)?;
    Ok((addresses, Some(plan)))
}

/// Sockets bound before any task is spawned.
struct Bound {
    udp: Vec<(SocketAddr, Arc<UdpSocket>)>,
    tcp: Vec<(SocketAddr, TcpListener)>,
}

/// Bind every UDP socket (and TCP listener with `tcp`) the server needs.
///
/// The set is `plan`'s four sockets (if RFC 5780 is on) **plus** every address
/// from [`resolve_listen`] that is not already one of them: extra `--listen`
/// addresses and all `--listen-v6` serve plain Binding. Membership checks are
/// what keep a repeated address from being bound twice (`Address in use`) —
/// e.g. `--listen <alt-ip>:3478 --alt-listen <alt-ip>:3478`, or a `--listen`
/// that names a primary-port/alt-port socket explicitly.
///
/// Binding happens up front so a half-started server never announces itself:
/// if any socket fails, nothing is served at all.
fn bind(
    addresses: &[SocketAddr],
    plan: Option<rfc5780::Plan>,
    federation_socket: Option<SocketAddr>,
    tcp: bool,
    udp_enabled: bool,
) -> std::io::Result<Bound> {
    let mut udp_addresses: Vec<SocketAddr> = Vec::with_capacity(addresses.len() + 5);
    let mut tcp_addresses: Vec<SocketAddr> = Vec::with_capacity(addresses.len() + 4);
    if let Some(plan) = plan {
        if udp_enabled {
            udp_addresses.extend(plan.sockets());
        }
        if tcp {
            tcp_addresses.extend(plan.tcp_listeners());
        }
    }
    if udp_enabled
        && let Some(address) = federation_socket
        && !udp_addresses.contains(&address)
    {
        // Federated RFC 5780: the participant's own alt-port socket (STUN
        // Binding only; no TURN, no TCP listener).
        udp_addresses.push(address);
    }
    if udp_enabled {
        // 普通 Binding 的地址（多 v4 / 全部 v6）：已在计划的 socket 集合里就跳过。
        for address in addresses {
            if !udp_addresses.contains(address) {
                udp_addresses.push(*address);
            }
        }
    }
    if tcp {
        for address in addresses {
            if !tcp_addresses.contains(address) {
                tcp_addresses.push(*address);
            }
        }
    }

    let mut bound = Bound {
        udp: Vec::with_capacity(udp_addresses.len()),
        tcp: Vec::with_capacity(tcp_addresses.len()),
    };
    for address in udp_addresses {
        let socket = Arc::new(udp_socket(address)?);
        // The bound address is what identifies the socket in
        // `ServerContext::socket_for`, so keep the kernel's answer.
        bound.udp.push((socket.local_addr()?, socket));
    }
    for address in tcp_addresses {
        bound.tcp.push((address, tcp_listener(address)?));
    }
    Ok(bound)
}

/// Turn the abuse-guard flags into a policy, or explain why they are unusable.
///
/// `Ok(None)` means "no flag given": the caller then never builds an
/// [`limit::Admission`], so nothing is allocated and no task is spawned.
/// Values that parse but cannot work (`0` tokens, a burst below one, a
/// `--reflect-min-request` under the 20-byte header) are startup errors — a
/// silent no-op guard is worse than a refused start.
fn build_policy(args: &Args) -> Result<Option<limit::Policy>, String> {
    if args.rate_limit.is_none() && args.rate_burst.is_some() {
        return Err("--rate-burst needs --rate-limit".to_string());
    }
    let per_ip = args.rate_limit.map(|rate| {
        // The design's default is 200 req/s with a burst of 400: a household
        // NAT with tens of devices (ICE connectivity checks) must not trip it.
        limit::Rate::new(
            f64::from(rate),
            f64::from(args.rate_burst.unwrap_or_else(|| rate.saturating_mul(2))),
        )
    });
    let per_port = args
        .rate_limit_port
        .map(|rate| limit::Rate::new(f64::from(rate), f64::from(rate.saturating_mul(2))));
    let global = args
        .global_rate
        .map(|rate| limit::Rate::new(f64::from(rate), f64::from(rate.saturating_mul(2))));
    let reflect = match (args.reflect_min_request, args.reflect_ratio) {
        (None, None) => None,
        (min_request, ratio) => Some(limit::Reflect {
            min_request: min_request.unwrap_or(limit::DEFAULT_REFLECT_MIN_REQUEST),
            ratio: ratio.unwrap_or(limit::DEFAULT_REFLECT_RATIO),
        }),
    };
    let policy = limit::Policy {
        per_ip,
        per_port,
        global,
        max_inflight: args.max_inflight.map(|slots| slots as usize),
        reflect,
        allow: args.allow.clone(),
        deny: args.deny.clone(),
    };
    if policy.is_off() {
        return Ok(None);
    }
    policy.validate()?;
    Ok(Some(policy))
}

/// Turn the protocol flags into the two optional behaviours, or explain why they
/// are unusable.
///
/// `Ok(None)` means "no flag given": the caller then never parses twice, never
/// checks a fingerprint and never answers `300` — the default path stays
/// byte-for-byte the pre-flag one. `--fingerprint-action` alone is refused
/// because a silent no-op guard is worse than a refused start (same rule the
/// abuse-guard flags follow).
fn fingerprint_policy(args: &Args) -> Result<Option<FingerprintAction>, String> {
    if args.check_fingerprint {
        return Ok(Some(args.fingerprint_action));
    }
    if args.fingerprint_action != FingerprintAction::Answer {
        return Err("--fingerprint-action needs --check-fingerprint".to_string());
    }
    Ok(None)
}

/// `--alternate-server` is repeatable but only one redirect target makes sense:
/// the first entry wins, the caller warns about the rest (no silent merge).
fn alternate_server(args: &Args) -> Option<SocketAddr> {
    args.alternate_server.first().copied()
}

/// Is `server` a legal redirect target for a request from `peer`?
///
/// RFC 5389 §15.11 / RFC 8489 §10 require `ALTERNATE-SERVER` to be in the same
/// address family as the request's source address. A different family target is
/// dropped (the request falls back to a normal Binding answer) rather than
/// emitting an attribute the client cannot use.
fn alternate_target(peer: IpAddr, server: SocketAddr) -> Option<SocketAddr> {
    (server.is_ipv4() == peer.is_ipv4()).then_some(server)
}

/// Validate `--rfc3489-compat`: the classic RFC 3489 path is an unauthenticated
/// basic STUN capability on plain UDP only, so it must never be combined with
/// authentication, TURN or a redirect — otherwise a classic request could
/// bypass a configured auth path or a safe listener expectation.
fn validate_rfc3489_compat(args: &Args, auth_configured: bool) -> Result<(), String> {
    if !args.rfc3489_compat {
        return Ok(());
    }
    let auth_flags = args.auth_user.is_some()
        || args.auth_pass.is_some()
        || args.auth_file.is_some()
        || args.realm.is_some()
        || args.auth_secret.is_some()
        || args.nonce_lifetime.is_some()
        || args.auth_require_sha256
        || args.rest_secret.is_some();
    if auth_configured
        || auth_flags
        || args.turn
        || alternate_server(args).is_some()
        || args.alternate_allow_anonymous
    {
        return Err(
            "--rfc3489-compat is only for unauthenticated basic STUN over UDP: it cannot be \
             combined with authentication / --turn / --alternate-server"
                .to_string(),
        );
    }
    Ok(())
}

/// Validate the operational mode switches `--allow-anonymous-stun`,
/// `--no-stun` and `--no-udp`.
///
/// All three are opt-in and change a whole deployment mode, so their
/// dependencies and mutual exclusions are checked before any socket is bound
/// (design §2.2). Every refusal names the offending flags; secrets are never
/// echoed.
fn validate_mode_switches(args: &Args) -> Result<(), String> {
    if args.allow_anonymous_stun && args.no_stun {
        return Err(
            "--allow-anonymous-stun and --no-stun are mutually exclusive: one answers anonymous \
             Binding requests, the other ignores every Binding request"
                .to_string(),
        );
    }
    if args.allow_anonymous_stun {
        if !args.turn {
            return Err(
                "--allow-anonymous-stun needs --turn (without TURN the configured credentials \
                 already protect every Binding; omit credentials for anonymous STUN)"
                    .to_string(),
            );
        }
        if !args.alternate_server.is_empty() || args.alternate_allow_anonymous {
            return Err(
                "--allow-anonymous-stun cannot be combined with --alternate-server or \
                 --alternate-allow-anonymous (use --alternate-server with \
                 --alternate-allow-anonymous for an anonymous 300 Try Alternate)"
                    .to_string(),
            );
        }
    }
    if args.no_stun {
        if !args.turn {
            return Err(
                "--no-stun needs --turn (without TURN there would be no service)".to_string(),
            );
        }
        let mut conflicts: Vec<&str> = Vec::new();
        if args.allow_anonymous_stun {
            conflicts.push("--allow-anonymous-stun");
        }
        if args.rfc3489_compat {
            conflicts.push("--rfc3489-compat");
        }
        if !args.stun_tls_listen.is_empty() {
            conflicts.push("--stun-tls-listen");
        }
        if !args.stun_dtls_listen.is_empty() {
            conflicts.push("--stun-dtls-listen");
        }
        if !args.alternate_server.is_empty() {
            conflicts.push("--alternate-server");
        }
        if args.alternate_allow_anonymous {
            conflicts.push("--alternate-allow-anonymous");
        }
        if args.alt_listen.is_some() {
            conflicts.push("--alt-listen");
        }
        if args.alt_peer.is_some() {
            conflicts.push("--alt-peer");
        }
        if args.alt_port.is_some() {
            conflicts.push("--alt-port");
        }
        if args.mapped_address {
            conflicts.push("--mapped-address");
        }
        if args.no_software_attribute {
            conflicts.push("--no-software-attribute");
        }
        if args.check_fingerprint {
            conflicts.push("--check-fingerprint");
        }
        if args.fingerprint {
            conflicts.push("--fingerprint");
        }
        if args.reflect_min_request.is_some() {
            conflicts.push("--reflect-min-request");
        }
        if args.reflect_ratio.is_some() {
            conflicts.push("--reflect-ratio");
        }
        if !conflicts.is_empty() {
            return Err(format!(
                "--no-stun is TURN-only and cannot be combined with STUN-only options: {}",
                conflicts.join(", ")
            ));
        }
    }
    if args.no_udp {
        if args.rfc3489_compat {
            return Err(
                "--no-udp cannot be combined with --rfc3489-compat: RFC 3489 classic \
                 compatibility is plain UDP only"
                    .to_string(),
            );
        }
        let mut conflicts: Vec<&str> = Vec::new();
        if args.alt_listen.is_some() {
            conflicts.push("--alt-listen");
        }
        if args.alt_peer.is_some() {
            conflicts.push("--alt-peer");
        }
        if args.alt_port.is_some() {
            conflicts.push("--alt-port");
        }
        if !conflicts.is_empty() {
            return Err(format!(
                "--no-udp cannot be combined with RFC 5780 / federation options that need UDP \
                 sockets: {}",
                conflicts.join(", ")
            ));
        }
        let has_other_listener = args.tcp
            || !args.turn_tls_listen.is_empty()
            || !args.turn_dtls_listen.is_empty()
            || !args.stun_tls_listen.is_empty()
            || !args.stun_dtls_listen.is_empty();
        if !has_other_listener {
            return Err(
                "--no-udp leaves no client listener: add --tcp, --turn-tls-listen, \
                 --turn-dtls-listen, --stun-tls-listen or --stun-dtls-listen"
                    .to_string(),
            );
        }
    }
    Ok(())
}

/// Validate the `--alternate-server` / `--alternate-allow-anonymous` pair.
///
/// Strict mode (the default) sends 300 only to an authenticated request, so it
/// requires configured credentials (RFC 5389 §15.6 / RFC 8489 §14.8). The
/// anonymous mode is an explicit opt-in deviation; it only makes sense together
/// with `--alternate-server`. Half-configured combinations refuse to start, the
/// same rule every other flag pair in this binary follows.
fn validate_alternate(args: &Args, auth_configured: bool) -> Result<(), String> {
    let target = alternate_server(args);
    if args.alternate_allow_anonymous && target.is_none() {
        return Err("--alternate-allow-anonymous needs --alternate-server".to_string());
    }
    if target.is_some() && !args.alternate_allow_anonymous && !auth_configured {
        return Err(
            "--alternate-server needs authentication: RFC 5389 §15.6 / RFC 8489 §14.8 only allow \
             300 Try Alternate for a request with valid credentials and MESSAGE-INTEGRITY (add \
             --realm/--auth-secret plus a user, or short-term --auth-user/--auth-pass, or opt into \
             the legacy behaviour with --alternate-allow-anonymous)"
                .to_string(),
        );
    }
    Ok(())
}

/// Turn the credential flags into an [`auth::Auth`], or explain why they are
/// unusable.
///
/// `Ok(None)` means "no credential configured": the caller then never builds an
/// `Auth`, never parses an integrity attribute and never answers 401/438 — the
/// default path stays byte-for-byte the pre-auth one. Every half-configured
/// combination is a startup error: a server that *silently* ignores the
/// credentials an operator wrote down is worse than one that refuses to start.
fn build_auth(args: &Args) -> Result<Option<auth::Auth>, String> {
    let mut users = match &args.auth_file {
        Some(path) => auth::read_users(path)?,
        None => Vec::new(),
    };
    match (&args.auth_user, &args.auth_pass) {
        (Some(username), Some(password)) => {
            if username.len() >= auth::USERNAME_MAX_BYTES {
                return Err(format!(
                    "--auth-user user name must be fewer than {} UTF-8 bytes (RFC 8489 §14.3)",
                    auth::USERNAME_MAX_BYTES
                ));
            }
            users.push(auth::User {
                username: username.clone(),
                password: password.clone(),
            });
        }
        (Some(_), None) => return Err("--auth-user needs --auth-pass".to_string()),
        (None, Some(_)) => return Err("--auth-pass needs --auth-user".to_string()),
        (None, None) => {}
    }
    let nonce_lifetime = match args.nonce_lifetime {
        Some(0) => return Err("--nonce-lifetime must be at least 1 second".to_string()),
        Some(seconds) => Duration::from_secs(seconds),
        None => Duration::from_secs(auth::DEFAULT_NONCE_LIFETIME),
    };

    // `--rest-secret` is a long-term credential source of its own: it still
    // needs a realm (it is part of the key derivation) and a nonce signing
    // secret, but no stored user.
    match (&args.realm, &args.auth_secret) {
        (Some(realm), Some(secret)) => {
            if realm.is_empty() {
                return Err("--realm must not be empty".to_string());
            }
            if realm.chars().count() >= auth::TEXT_MAX_CHARS {
                return Err(format!(
                    "--realm must be fewer than {} characters (RFC 8489 §14.9)",
                    auth::TEXT_MAX_CHARS
                ));
            }
            if secret.is_empty() {
                return Err("--auth-secret must not be empty".to_string());
            }
            if users.is_empty() && args.rest_secret.is_none() {
                return Err(
                    "--realm needs at least one user (--auth-user/--auth-pass or --auth-file) \
                     or --rest-secret"
                        .to_string(),
                );
            }
            let mut auth = auth::Auth::long_term(
                realm.clone(),
                secret.as_bytes().to_vec(),
                users,
                nonce_lifetime,
                args.auth_require_sha256,
            );
            if let Some(rest) = &args.rest_secret {
                if rest.is_empty() {
                    return Err("--rest-secret must not be empty".to_string());
                }
                auth = auth.with_rest_secret(rest.as_bytes().to_vec());
            }
            Ok(Some(auth))
        }
        (Some(_), None) => Err(
            "--realm needs --auth-secret (it signs the NONCE, including the 401 that a REST \
             client receives)"
                .to_string(),
        ),
        (None, Some(_)) => Err("--auth-secret only makes sense together with --realm".to_string()),
        (None, None) => {
            if args.rest_secret.is_some() {
                return Err("--rest-secret needs --realm and --auth-secret".to_string());
            }
            if args.auth_require_sha256 {
                return Err(
                    "--auth-require-sha256 needs --realm (it is a long-term concept)".to_string(),
                );
            }
            if args.nonce_lifetime.is_some() {
                return Err("--nonce-lifetime needs --realm".to_string());
            }
            if users.is_empty() {
                return Ok(None);
            }
            Ok(Some(auth::Auth::short_term(users)))
        }
    }
}

/// Turn the TURN flags into a validated configuration, or explain why they are
/// unusable.
///
/// TURN is **not** a STUN feature that can run anonymously: `--turn` without
/// long-term credentials (`--realm` + `--auth-secret` + a user) is a startup
/// error, not a warning. That is the whole anti-open-relay baseline (prd R2).
fn build_turn(args: &Args, auth: Option<&auth::Auth>) -> Result<Option<turn::Config>, String> {
    let any_turn_flag = args.relay_ports.is_some()
        || args.max_allocations_per_user.is_some()
        || args.max_allocations_per_ip.is_some()
        || args.permission_limit.is_some()
        || args.allocation_lifetime.is_some()
        || args.turn_bandwidth.is_some()
        || args.turn_tcp_relay
        || args.tcp_relay_ports.is_some()
        || !args.turn_tls_listen.is_empty()
        || !args.turn_dtls_listen.is_empty();
    if !args.turn {
        if any_turn_flag {
            return Err(
                "--relay-ports / --max-allocations-* / --permission-limit / \
                 --allocation-lifetime / --turn-bandwidth / --turn-tcp-relay / \
                 --turn-tls-listen / --turn-dtls-listen / --tcp-relay-ports \
                 need --turn"
                    .to_string(),
            );
        }
        if args.rest_secret.is_some() {
            return Err("--rest-secret needs --turn (TURN REST API credentials)".to_string());
        }
        return Ok(None);
    }
    let Some(auth) = auth else {
        return Err(
            "--turn needs long-term credentials: --realm, --auth-secret and at least one user \
             (--auth-user/--auth-pass or --auth-file)"
                .to_string(),
        );
    };
    if auth.mode() != auth::Mode::LongTerm {
        return Err(
            "--turn needs long-term credentials (--realm + --auth-secret); short-term \
             --auth-user/--auth-pass is not enough"
                .to_string(),
        );
    }
    let mut config = turn::Config::default();
    if let Some(text) = &args.relay_ports {
        config.relay_ports = turn::parse_port_range(text)?;
    }
    // B1: `--tcp-relay-ports` defaults to the UDP range, not to the built-in
    // 49152-65535. Without this a deployment that moves `--relay-ports` into a
    // firewall window silently kept opening TCP relay ports outside it.
    config.tcp_relay_ports = config.relay_ports;
    if let Some(count) = args.max_allocations_per_user {
        config.max_allocations_per_user = count;
    }
    if let Some(count) = args.max_allocations_per_ip {
        config.max_allocations_per_ip = count;
    }
    if let Some(count) = args.permission_limit {
        config.permission_limit = count;
    }
    if let Some(seconds) = args.allocation_lifetime {
        config.lifetime = Duration::from_secs(seconds);
    }
    if let Some(bandwidth) = args.turn_bandwidth {
        config.bandwidth = bandwidth;
    }
    config.tcp_relay = args.turn_tcp_relay;
    if let Some(text) = &args.tcp_relay_ports {
        config.tcp_relay_ports = turn::parse_port_range(text)?;
    }
    config.validate()?;
    Ok(Some(config))
}

/// Which secure listener roles this start actually configured.
///
/// The TURN and standalone-STUN listeners share one certificate material and
/// one reload slot (design §3.1) but expose separate metric families
/// (`rstun_turn_tls_*` / `rstun_stun_tls_*`, design §3.2).
#[derive(Debug, Clone, Copy, Default)]
#[cfg_attr(not(feature = "tls"), allow(dead_code))]
struct SecureScopes {
    turn: bool,
    stun: bool,
}

#[cfg_attr(not(feature = "tls"), allow(dead_code))]
impl SecureScopes {
    fn any(self) -> bool {
        self.turn || self.stun
    }
}

/// Validate the shared certificate-material flags against the four secure
/// listener kinds (`--turn-tls-listen`, `--turn-dtls-listen`,
/// `--stun-tls-listen`, `--stun-dtls-listen`).
///
/// Kept apart from [`build_turn`] so standalone STUN listeners need neither
/// `--turn` nor credentials: TURN-only flags are still gated inside
/// `build_turn`, while feature gates, the cert/key pair and
/// `--tls-cert-poll` apply to every secure listener (design §2.2).
fn validate_secure_listeners(args: &Args) -> Result<SecureScopes, String> {
    let turn = !args.turn_tls_listen.is_empty() || !args.turn_dtls_listen.is_empty();
    let stun = !args.stun_tls_listen.is_empty() || !args.stun_dtls_listen.is_empty();
    let any = turn || stun;

    // Feature gate first: with `default = []` the flags still exist (help text
    // never changes with the build), but a lean build cannot serve them. Saying
    // so is more useful than "missing certificate" — the operator needs to know
    // they are running the wrong artifact.
    #[cfg(not(feature = "tls"))]
    let tls_flags = !args.stun_tls_listen.is_empty()
        || !args.turn_tls_listen.is_empty()
        || args.tls_cert.is_some()
        || args.tls_key.is_some()
        || args.tls_cert_poll.is_some();
    #[cfg(not(feature = "dtls"))]
    let dtls_flags = !args.stun_dtls_listen.is_empty() || !args.turn_dtls_listen.is_empty();

    // A lean build compiles both gates in. When DTLS flags also carry cert/key
    // (or both listener families are requested), name both features and every
    // offending flag instead of blaming only the TLS gate.
    #[cfg(all(not(feature = "tls"), not(feature = "dtls")))]
    if tls_flags && dtls_flags {
        return Err(
            "--stun-tls-listen / --turn-tls-listen / --tls-cert / --tls-key / \
             --tls-cert-poll / --stun-dtls-listen / --turn-dtls-listen need a build with the \
             `tls` feature and the `dtls` feature (cargo build --features tls,dtls)"
                .to_string(),
        );
    }
    #[cfg(not(feature = "dtls"))]
    if dtls_flags {
        return Err(
            "--stun-dtls-listen / --turn-dtls-listen need a build with the `dtls` feature \
             (cargo build --features tls,dtls)"
                .to_string(),
        );
    }
    #[cfg(not(feature = "tls"))]
    if tls_flags {
        return Err(
            "--stun-tls-listen / --turn-tls-listen / --tls-cert / --tls-key / --tls-cert-poll \
             need a build with the `tls` feature (cargo build --features tls,dtls)"
                .to_string(),
        );
    }

    // Every secure listener needs the complete pair: a listener without
    // material would silently serve plaintext, which is exactly what design
    // §5 forbids.
    if any {
        match (&args.tls_cert, &args.tls_key) {
            (Some(_), Some(_)) => {}
            (None, None) => {
                return Err(
                    "--stun-tls-listen / --stun-dtls-listen / --turn-tls-listen / \
                     --turn-dtls-listen need --tls-cert and --tls-key"
                        .to_string(),
                );
            }
            (Some(_), None) => return Err("--tls-cert needs --tls-key".to_string()),
            (None, Some(_)) => return Err("--tls-key needs --tls-cert".to_string()),
        }
    }
    if (args.tls_cert.is_some() || args.tls_key.is_some()) && !any {
        return Err(
            "--tls-cert / --tls-key need --stun-tls-listen / --stun-dtls-listen / \
             --turn-tls-listen or --turn-dtls-listen"
                .to_string(),
        );
    }
    // `--tls-cert-poll` belongs to the same secure-material group: a value with
    // no secure listener would never take effect, and `0` without SIGHUP would
    // leave a certificate that can never rotate. `run` calls this same helper
    // for the interval it hands to the reloader, so the two cannot disagree.
    cert_poll_interval(args.tls_cert_poll, any, cfg!(unix))?;
    Ok(SecureScopes { turn, stun })
}

/// Turn the multi-instance flags into a validated cluster configuration.
///
/// Absent `--cluster-listen` means "single instance": every path stays exactly
/// as it was. A configured cluster is refused unless the shape this stage can
/// actually serve is in place — TURN on, UDP clients only, no RFC 6062 — because
/// a half-routed cluster (a method that silently answers `437`) is worse than a
/// refused start (design D10 / PRD C5).
fn build_cluster(args: &Args) -> Result<Option<cluster::Config>, String> {
    let any = args.cluster_listen.is_some()
        || !args.cluster_peer.is_empty()
        || args.cluster_secret.is_some()
        || args.cluster_instance_id.is_some()
        || args.alt_peer.is_some();
    if !any {
        return Ok(None);
    }
    let Some(listen) = args.cluster_listen else {
        return Err(
            "--cluster-peer / --cluster-secret / --cluster-instance-id / --alt-peer need \
             --cluster-listen"
                .to_string(),
        );
    };
    if !args.turn {
        return Err("--cluster-listen needs --turn (it routes TURN allocations)".to_string());
    }
    if args.alt_peer.is_some() && args.alt_listen.is_some() {
        return Err(
            "--alt-peer cannot be combined with --alt-listen: --alt-peer uses another cluster \
             member's IP (cluster federation), --alt-listen binds a second local IP"
                .to_string(),
        );
    }
    if args.alt_listen.is_some() {
        return Err(
            "--alt-listen cannot be used with --cluster-listen: a member only owns one IP in a \
             cluster; use --alt-peer <ID> --alt-port <PORT> for federated RFC 5780, or run a \
             standalone single-instance RFC 5780 endpoint without --cluster-listen"
                .to_string(),
        );
    }
    if args.alt_peer.is_none() && args.alt_port.is_some() {
        return Err(
            "--alt-port in a cluster needs --alt-peer <ID>: a standalone --alt-port has no \
             second IP; use --alt-peer <ID> --alt-port <PORT> for federated RFC 5780, or run a \
             standalone single-instance RFC 5780 endpoint with --alt-listen"
                .to_string(),
        );
    }
    if args.cluster_peer.is_empty() {
        return Err(
            "--cluster-listen needs at least one --cluster-peer <id>@<addr> (the full member \
             list, this instance included)"
                .to_string(),
        );
    }
    let instance_id = match &args.cluster_instance_id {
        Some(id) if id.is_empty() => {
            return Err("--cluster-instance-id must not be empty".to_string());
        }
        Some(id) => id.clone(),
        // The listen address is unique per instance, so it is a safe default
        // and needs no extra flag on homogeneous deployments.
        None => listen.to_string(),
    };
    let mut peers = Vec::with_capacity(args.cluster_peer.len());
    for spec in &args.cluster_peer {
        let Some((id, addr)) = spec.split_once('@') else {
            return Err(format!("--cluster-peer expects ID@ADDR (got {spec:?})"));
        };
        if id.is_empty() {
            return Err(format!("--cluster-peer {spec:?}: the id must not be empty"));
        }
        let addr: SocketAddr = addr
            .parse()
            .map_err(|_| format!("--cluster-peer {spec:?}: invalid address {addr:?}"))?;
        peers.push(cluster::Member {
            id: id.to_string(),
            addr,
        });
    }
    // Every member must serve the same ports: the ownership key contains the
    // port the request arrived on, so differing ports split one client into two
    // allocations. Instances are distinguished by IP/netns (design C2).
    let plain_ports: Vec<u16> = args
        .listen
        .iter()
        .chain(args.listen_v6.iter())
        .map(SocketAddr::port)
        .collect();
    let listen_port = one_cluster_port(&plain_ports, "--listen / --listen-v6")?.unwrap_or(3478);
    let tls_port = one_cluster_port(
        &args
            .turn_tls_listen
            .iter()
            .map(SocketAddr::port)
            .collect::<Vec<_>>(),
        "--turn-tls-listen",
    )?;
    let dtls_port = one_cluster_port(
        &args
            .turn_dtls_listen
            .iter()
            .map(SocketAddr::port)
            .collect::<Vec<_>>(),
        "--turn-dtls-listen",
    )?;
    // RFC 6062 needs one explicit, disjoint TCP range per instance.
    let tcp_relay_ports = match (&args.tcp_relay_ports, args.turn_tcp_relay) {
        (Some(text), true) => Some(turn::parse_port_range(text)?),
        (Some(_), false) => {
            return Err("--tcp-relay-ports needs --turn-tcp-relay".to_string());
        }
        (None, true) => {
            return Err(
                "--turn-tcp-relay in a cluster needs an explicit --tcp-relay-ports: every \
                 instance owns its own disjoint TCP relay range"
                    .to_string(),
            );
        }
        (None, false) => None,
    };
    if let Some((tcp_lo, tcp_hi)) = tcp_relay_ports {
        let (udp_lo, udp_hi) = args
            .relay_ports
            .as_deref()
            .map(turn::parse_port_range)
            .transpose()?
            .unwrap_or(turn::DEFAULT_RELAY_PORTS);
        if tcp_lo <= udp_hi && udp_lo <= tcp_hi {
            return Err(format!(
                "--tcp-relay-ports {tcp_lo}-{tcp_hi} overlaps --relay-ports {udp_lo}-{udp_hi}; \
                 a cluster needs a separate TCP relay range"
            ));
        }
    }
    let (alt_peer, alt_port, listen_ipv4, alt_other_ipv4) = match &args.alt_peer {
        None => (None, None, Ipv4Addr::UNSPECIFIED, Ipv4Addr::UNSPECIFIED),
        Some(peer_id) => {
            if peer_id.is_empty() {
                return Err("--alt-peer must not be empty".to_string());
            }
            if peer_id == &instance_id {
                return Err(format!(
                    "--alt-peer {peer_id:?} points at this instance; the RFC 5780 ring needs a \
                     different member as the other IP"
                ));
            }
            let Some(alt_port) = args.alt_port else {
                return Err(
                    "--alt-peer needs an explicit --alt-port <PORT> (all participating members \
                     must use the same port)"
                        .to_string(),
                );
            };
            if alt_port == 0 {
                return Err("--alt-port 0 is not a usable port".to_string());
            }
            if alt_port == listen_port {
                return Err(format!(
                    "--alt-port {alt_port} must differ from the --listen port {listen_port}: \
                     CHANGE-REQUEST needs a second port"
                ));
            }
            if alt_port == listen.port() {
                return Err(format!(
                    "--alt-port {alt_port} conflicts with --cluster-listen port {}; pick a \
                     separate port",
                    listen.port()
                ));
            }
            if tls_port == Some(alt_port) || dtls_port == Some(alt_port) {
                return Err(format!(
                    "--alt-port {alt_port} conflicts with a TURN TLS/DTLS listen port; pick a \
                     separate port"
                ));
            }
            // Federation needs exactly one concrete IPv4 --listen address: a
            // wildcard (0.0.0.0) does not name the source IP, and multiple
            // concrete IPv4 addresses make the "primary" ambiguous. Ignore
            // wildcards instead of picking them first; `--listen-v6` never
            // participates.
            let mut concrete_ipv4: Vec<Ipv4Addr> = Vec::new();
            for address in &args.listen {
                let std::net::IpAddr::V4(ip) = address.ip() else {
                    continue;
                };
                if ip.is_unspecified() {
                    continue;
                }
                if !concrete_ipv4.contains(&ip) {
                    concrete_ipv4.push(ip);
                }
            }
            let listen_ipv4 = match concrete_ipv4.as_slice() {
                [ip] => *ip,
                [] => {
                    return Err(
                        "--alt-peer needs exactly one concrete IPv4 --listen address (wildcard \
                         0.0.0.0 and --listen-v6 do not name a source IP; RFC 5780 \
                         CHANGE-REQUEST switches between two IPv4 addresses)"
                            .to_string(),
                    );
                }
                _ => {
                    return Err(format!(
                        "--alt-peer needs exactly one concrete IPv4 --listen address, found {} \
                         ({:?}); list exactly one concrete IPv4 for the RFC 5780 primary",
                        concrete_ipv4.len(),
                        concrete_ipv4
                    ));
                }
            };
            let Some(target) = peers.iter().find(|member| &member.id == peer_id) else {
                return Err(format!(
                    "--alt-peer target {peer_id:?} is not in --cluster-peer; list the whole \
                     cluster (self included)"
                ));
            };
            let std::net::IpAddr::V4(alt_other_ipv4) = target.addr.ip() else {
                return Err(format!(
                    "--alt-peer target {peer_id:?} ({}) must be an IPv4 --cluster-listen address: \
                     RFC 5780 federation supports IPv4 only",
                    target.addr
                ));
            };
            if args.cluster_secret.as_deref().is_none_or(str::is_empty) {
                return Err(
                    "--alt-peer (RFC 5780 federation) needs a non-empty --cluster-secret: \
                     cluster frames can trigger UDP emission"
                        .to_string(),
                );
            }
            (
                Some(peer_id.clone()),
                Some(alt_port),
                listen_ipv4,
                alt_other_ipv4,
            )
        }
    };
    let config = cluster::Config {
        instance_id,
        listen,
        peers,
        secret: args.cluster_secret.clone().map(String::into_bytes),
        listen_port,
        tls_port,
        dtls_port,
        tcp_relay_ports,
        tls_listen: args.turn_tls_listen.clone(),
        dtls_listen: args.turn_dtls_listen.clone(),
        alt_peer,
        alt_port,
        listen_ipv4,
        alt_other_ipv4,
    };
    config.validate()?;
    Ok(Some(config))
}

/// All addresses of one listener kind must share one port in a cluster.
fn one_cluster_port(ports: &[u16], what: &str) -> Result<Option<u16>, String> {
    let Some(first) = ports.first().copied() else {
        return Ok(None);
    };
    if ports.iter().any(|port| *port != first) {
        return Err(format!(
            "cluster mode needs one {what} port for every address (found {ports:?}); \
             use distinct IPs, not distinct ports"
        ));
    }
    if first == 0 {
        return Err(format!("{what} must not use port 0 in a cluster"));
    }
    Ok(Some(first))
}

/// Run the STUN Binding server until Ctrl-C (Unix: also SIGTERM).
///
/// `applied_env` is what `main` already merged from `RSTUN_*` (it has to happen
/// there, before logging is initialized — see `main`), and is only used for the
/// startup log.
async fn run(args: Args, applied_env: Vec<String>) -> ExitCode {
    if !applied_env.is_empty() {
        tracing::info!(
            variables = ?applied_env,
            "rstun: configuration defaults read from the environment"
        );
    }
    // 运维端点的两个参数都要在起任何 socket 之前校验完：
    // 「给了 `--health-max-connections` 却没给 `--health-listen`」是半配置，
    // 静默忽略会让运维以为上限生效了（本项目一贯：宁可拒绝启动）。
    if args.health_max_connections.is_some() && args.health_listen.is_none() {
        tracing::error!("rstun: --health-max-connections needs --health-listen");
        return ExitCode::FAILURE;
    }
    let health_max_connections = match args.health_max_connections {
        Some(0) => {
            tracing::error!("rstun: --health-max-connections must be at least 1");
            return ExitCode::FAILURE;
        }
        Some(connections) => connections,
        None => ops::DEFAULT_MAX_CONNECTIONS,
    };
    let drain_timeout = match args.drain_timeout {
        // 0 = 立即停（不等在途），显式允许；上限防手滑写出「一天」。
        Some(seconds) if seconds <= 3600 => Duration::from_secs(seconds),
        Some(seconds) => {
            tracing::error!(
                seconds,
                "rstun: --drain-timeout must be between 0 and 3600 seconds"
            );
            return ExitCode::FAILURE;
        }
        None => Duration::from_secs(DEFAULT_DRAIN_TIMEOUT_SECONDS),
    };

    let (addresses, plan) = match resolve_listen(&args) {
        Ok(resolved) => resolved,
        Err(message) => {
            // 配置错误必须让人看见：不要静默降级成「单 IP、无 RFC 5780」的服务器。
            tracing::error!(%message, "rstun: invalid command line");
            return ExitCode::FAILURE;
        }
    };
    // 多实例：同为启动期校验，必须在绑定之前完成（联邦 alt socket 与端口冲突
    // 需要先把错误说清楚，而不是落到裸 `Address already in use`）。
    let cluster_config = match build_cluster(&args) {
        Ok(config) => config,
        Err(message) => {
            tracing::error!(%message, "rstun: invalid multi-instance configuration");
            return ExitCode::FAILURE;
        }
    };
    let federation_socket = cluster_config
        .as_ref()
        .and_then(cluster::Config::federation_socket);

    // 抗滥用：仅当给了开关才建表/建信号量；`None` 时下面所有路径与 26.410.100 一致。
    let admission = match build_policy(&args).and_then(|policy| match policy {
        None => Ok(None),
        Some(policy) => limit::Admission::new(policy).map(Some),
    }) {
        Ok(admission) => admission,
        Err(message) => {
            tracing::error!(%message, "rstun: invalid abuse-guard configuration");
            return ExitCode::FAILURE;
        }
    };

    // `--alternate-server` / 鉴权是启动期配置：必须在绑定任何 socket 之前校验完，
    // 否则端口被占用会掩盖真正的配置错误（例：未配鉴权就写 `--alternate-server`）。
    // `--alternate-server` 可重复但只取第一个，其余在启动日志里告警。
    let alternate_server = alternate_server(&args);
    if args.alternate_server.len() > 1 {
        tracing::warn!(
            ignored = ?&args.alternate_server[1..],
            used = %args.alternate_server[0],
            "rstun: only the first --alternate-server is used"
        );
    }
    // 鉴权同样「不给凭据就不改任何字节」：`None` 时下面的路径与 26.410.100 一致。
    let auth = match build_auth(&args) {
        Ok(auth) => auth,
        Err(message) => {
            tracing::error!(%message, "rstun: invalid authentication configuration");
            return ExitCode::FAILURE;
        }
    };
    if let Err(message) = validate_alternate(&args, auth.is_some()) {
        tracing::error!(%message, "rstun: invalid alternate-server configuration");
        return ExitCode::FAILURE;
    }
    if let Err(message) = validate_rfc3489_compat(&args, auth.is_some()) {
        tracing::error!(%message, "rstun: invalid RFC 3489 compatibility configuration");
        return ExitCode::FAILURE;
    }
    if let Err(message) = validate_mode_switches(&args) {
        tracing::error!(%message, "rstun: invalid operation mode configuration");
        return ExitCode::FAILURE;
    }
    // Secure-listener configuration is validated before any socket is bound:
    // a lean build, an incomplete cert/key pair or a poll interval without a
    // secure listener is a refused start, never a silent plaintext fallback.
    let secure_scopes = match validate_secure_listeners(&args) {
        Ok(scopes) => scopes,
        Err(message) => {
            tracing::error!(%message, "rstun: invalid TLS configuration");
            return ExitCode::FAILURE;
        }
    };
    #[cfg(not(feature = "tls"))]
    let _ = secure_scopes;

    let software: Arc<str> = Arc::from(format!("rstun/{BUILD_VERSION}"));
    let stats = Arc::new(ServerStats::default());
    // 协议闭环的两个开关同样「不给就不改任何字节」：`None` 时下面的路径与 26.410.100 一致。
    let fingerprint = match fingerprint_policy(&args) {
        Ok(policy) => policy,
        Err(message) => {
            tracing::error!(%message, "rstun: invalid protocol configuration");
            return ExitCode::FAILURE;
        }
    };
    // TURN：`--turn` 显式开启，且**必须**有长期凭据（prd R2）。关闭时零表、零任务、
    // 零指标行，STUN 路径与 26.410.100 一致。
    let turn = match build_turn(&args, auth.as_ref()) {
        Ok(Some(config)) => Some(Arc::new(turn::Turn::new(
            config,
            format!("rstun/{BUILD_VERSION}"),
        ))),
        Ok(None) => None,
        Err(message) => {
            tracing::error!(%message, "rstun: invalid TURN configuration");
            return ExitCode::FAILURE;
        }
    };
    if let Some(turn) = &turn {
        // `OnceLock` only accepts the first value; startup is the only writer.
        stats.set_turn(turn.clone());
    }
    // TLS/DTLS material is read **before** anything is served: a bad path or an
    // unusable pair must never degrade into "plaintext on the turns/stuns port".
    // Absent in a lean build (`default = []`): `validate_secure_listeners`
    // already refused the flags there, so there is nothing to read.
    #[cfg(feature = "tls")]
    let secure = if !secure_scopes.any() {
        None
    } else {
        let (Some(cert), Some(key)) = (&args.tls_cert, &args.tls_key) else {
            // `validate_secure_listeners` already refused this; keep the
            // invariant local.
            tracing::error!(
                "rstun: --stun-tls-listen / --stun-dtls-listen / --turn-tls-listen / \
                 --turn-dtls-listen need --tls-cert and --tls-key"
            );
            return ExitCode::FAILURE;
        };
        let needs_dtls = !args.turn_dtls_listen.is_empty() || !args.stun_dtls_listen.is_empty();
        // The listeners are non-empty here (`secure` is `None` otherwise), and
        // `validate_secure_listeners` already validated the value — same
        // helper, same rule.
        let poll = match cert_poll_interval(args.tls_cert_poll, true, cfg!(unix)) {
            Ok(poll) => poll,
            Err(message) => {
                tracing::error!(%message, "rstun: invalid TLS configuration");
                return ExitCode::FAILURE;
            }
        };
        match load_secure_material(cert, key, needs_dtls) {
            Ok(loaded) => {
                let secure_stats = Arc::new(SecureStats::default());
                secure_stats.set_not_after(loaded.not_after);
                if secure_scopes.turn {
                    secure_stats.set_turn_scope();
                }
                if secure_scopes.stun {
                    secure_stats.set_stun_scope();
                }
                stats.set_secure(secure_stats.clone());
                Some(SecureSetup {
                    slot: Arc::new(std::sync::RwLock::new(loaded.material)),
                    cert: cert.clone(),
                    key: key.clone(),
                    needs_dtls,
                    poll,
                    stats: secure_stats,
                })
            }
            Err(message) => {
                tracing::error!(%message, "rstun: invalid TLS configuration");
                return ExitCode::FAILURE;
            }
        }
    };

    let Bound { udp, tcp } = match bind(&addresses, plan, federation_socket, args.tcp, !args.no_udp)
    {
        Ok(bound) => bound,
        Err(error) => {
            tracing::error!(%error, "rstun: failed to bind");
            return ExitCode::FAILURE;
        }
    };
    // Every listener shares one view of the bound sockets: that is what makes
    // `CHANGE-REQUEST` able to answer from a different one.
    let context = Arc::new(ServerContext {
        plan,
        federation: OnceLock::new(),
        udp: udp.clone(),
        mapped_address: args.mapped_address,
        rfc3489_compat: args.rfc3489_compat,
        hide_software: args.no_software_attribute,
        respond_fingerprint: args.fingerprint,
        admission: admission.clone(),
        fingerprint,
        alternate_server,
        alternate_allow_anonymous: args.alternate_allow_anonymous,
        auth,
        allow_anonymous_stun: args.allow_anonymous_stun,
        no_stun: args.no_stun,
    });
    let mut tasks = Vec::new();
    let mut listeners = Vec::new();

    // 多实例控制面：先绑定（要么全起、要么不起），再把归属句柄交给 `Turn`。
    // 绑定失败是启动失败，不是「少一个实例继续跑」。
    let cluster = match cluster_config {
        None => None,
        Some(config) => {
            let Some(turn) = &turn else {
                // `build_cluster` already refused this; keep the invariant local.
                tracing::error!("rstun: --cluster-listen needs --turn");
                return ExitCode::FAILURE;
            };
            let (node, listener) = match cluster::Cluster::bind(config).await {
                Ok(bound) => bound,
                Err(error) => {
                    tracing::error!(%error, "rstun: failed to bind --cluster-listen");
                    return ExitCode::FAILURE;
                }
            };
            node.start(Arc::downgrade(turn), context.clone(), listener);
            turn.set_cluster(node.clone());
            // Fail fast on a misconfigured member: HELLO carries the ports the
            // ownership key depends on. An unreachable peer only warns.
            if let Err(message) = node.handshake().await {
                tracing::error!(%message, "rstun: invalid multi-instance configuration");
                return ExitCode::FAILURE;
            }
            let federation = match node.federation_plan() {
                Ok(plan) => plan,
                Err(message) => {
                    tracing::error!(%message, "rstun: invalid multi-instance configuration");
                    return ExitCode::FAILURE;
                }
            };
            if let Some(plan) = federation {
                context.set_federation(plan.clone());
                tracing::info!(
                    instance = %plan.instance_id,
                    primary = %plan.primary(),
                    alt = %plan.alt(),
                    successor = %plan.successor.id,
                    successor_ip = %plan.successor.ip,
                    predecessor = %plan.predecessor.id,
                    predecessor_ip = %plan.predecessor.ip,
                    "rstun: RFC 5780 federation enabled (four-address ring via --alt-peer)"
                );
            }
            tracing::info!(
                instance = node.instance_id(),
                listen = %node.listen(),
                members = ?node.members().iter().map(|member| (&member.id, member.addr)).collect::<Vec<_>>(),
                "rstun: TURN multi-instance ownership enabled"
            );
            Some(node)
        }
    };

    // 运维端点：只有给了 `--health-listen` 才绑定（默认零新增）。先绑再起任何任务：
    // 与 STUN socket 同样的「要么全起、要么全不起」，不要起了一半还说自己健康。
    let ops_listener = match args.health_listen {
        None => None,
        Some(address) => match tcp_listener(address) {
            Ok(listener) => Some(listener),
            Err(error) => {
                tracing::error!(%address, %error, "rstun: failed to bind --health-listen");
                return ExitCode::FAILURE;
            }
        },
    };

    // Secure listeners (`turns:`, TURN DTLS, standalone STUN TLS/DTLS) are
    // bound up front with the same "all or nothing" rule as the STUN sockets:
    // a port already taken is a refused start, not a server that silently has
    // one transport less than announced. Everything is bound before any
    // listener task starts serving.
    #[cfg(feature = "tls")]
    let mut tls_listeners = Vec::new();
    #[cfg(feature = "tls")]
    if let Some(material) = &secure {
        for (is_turn, addresses, flag) in [
            (true, &args.turn_tls_listen, "--turn-tls-listen"),
            (false, &args.stun_tls_listen, "--stun-tls-listen"),
        ] {
            for address in addresses {
                match tcp_listener(*address) {
                    Ok(listener) => {
                        tls_listeners.push((is_turn, *address, listener, material.slot.clone()))
                    }
                    Err(error) => {
                        tracing::error!(%address, %error, "rstun: failed to bind {}", flag);
                        return ExitCode::FAILURE;
                    }
                }
            }
        }
    }
    #[cfg(feature = "dtls")]
    let mut dtls_listeners = Vec::new();
    #[cfg(feature = "dtls")]
    if let Some(material) = &secure {
        // `load_secure_material(…, needs_dtls = !turn_dtls_listen.is_empty() ||
        // !stun_dtls_listen.is_empty())` guarantees this; failing loudly beats
        // serving a listener every client would fail to handshake with.
        if (!args.turn_dtls_listen.is_empty() || !args.stun_dtls_listen.is_empty())
            && current_material(&material.slot).dtls.is_none()
        {
            tracing::error!("rstun: DTLS listener without DTLS material (internal bug)");
            return ExitCode::FAILURE;
        }
        for (is_turn, addresses, flag) in [
            (true, &args.turn_dtls_listen, "--turn-dtls-listen"),
            (false, &args.stun_dtls_listen, "--stun-dtls-listen"),
        ] {
            for address in addresses {
                let mut config = webrtc_util::conn::conn_udp_listener::ListenConfig {
                    accept_filter: Some(Box::new(|packet: &[u8]| {
                        // ContentType::Handshake == 22 (RFC 6347 §4.1); a record
                        // header is 13 bytes. Anything else is not a handshake.
                        let looks_like_handshake = packet.len() >= 13 && packet[0] == 22;
                        Box::pin(async move { looks_like_handshake })
                    })),
                    ..Default::default()
                };
                let listener = match config.listen(*address).await {
                    Ok(listener) => listener,
                    Err(error) => {
                        tracing::error!(%address, %error, "rstun: failed to bind {}", flag);
                        return ExitCode::FAILURE;
                    }
                };
                dtls_listeners.push((is_turn, *address, listener, material.slot.clone()));
            }
        }
    }
    #[cfg(feature = "tls")]
    for (is_turn, local, listener, material) in tls_listeners {
        if is_turn {
            let (task, health) = spawn_listener(
                format!("tls {local}"),
                serve_turn_tls(
                    listener,
                    material,
                    context.clone(),
                    software.clone(),
                    stats.clone(),
                ),
            );
            tasks.push(task);
            listeners.push(health);
        } else {
            let (task, health) = spawn_listener(
                format!("stun-tls {local}"),
                serve_stun_tls(
                    listener,
                    material,
                    context.clone(),
                    software.clone(),
                    stats.clone(),
                ),
            );
            tasks.push(task);
            listeners.push(health);
        }
    }
    #[cfg(feature = "dtls")]
    for (is_turn, address, listener, material) in dtls_listeners {
        if is_turn {
            let (task, health) = spawn_listener(
                format!("dtls {address}"),
                serve_turn_dtls(
                    listener,
                    material,
                    context.clone(),
                    software.clone(),
                    stats.clone(),
                ),
            );
            tasks.push(task);
            listeners.push(health);
        } else {
            let (task, health) = spawn_listener(
                format!("stun-dtls {address}"),
                serve_stun_dtls(
                    listener,
                    material,
                    context.clone(),
                    software.clone(),
                    stats.clone(),
                ),
            );
            tasks.push(task);
            listeners.push(health);
        }
    }
    for (local, socket) in udp {
        let (task, health) = spawn_listener(
            format!("udp {local}"),
            serve_udp(socket, context.clone(), software.clone(), stats.clone()),
        );
        tasks.push(task);
        listeners.push(health);
    }
    for (local, listener) in tcp {
        let (task, health) = spawn_listener(
            format!("tcp {local}"),
            serve_tcp(listener, context.clone(), software.clone(), stats.clone()),
        );
        tasks.push(task);
        listeners.push(health);
    }
    // Only a per-key table needs sweeping; a guard that is only a Semaphore or
    // a CIDR list must not start a task it never uses. Kept **out of `tasks`**:
    // the sweeper lives until the process ends, so waiting for it would make
    // every SIGTERM block until `--drain-timeout`.
    let sweeper = admission.as_ref().and_then(limit::start_sweeper);
    // TURN 的 1s 扫描任务同样常驻、不参与 drain（与限速 sweeper 同一条规则）。
    let turn_sweeper = turn.as_ref().map(turn::Turn::start_sweeper);
    // Certificate rotation: SIGHUP (Unix) + the `--tls-cert-poll` timer (30 s
    // by default, off with `0`), both driving the same
    // `reload_secure_material`. Only exists when a secure listener does, and it
    // leaves on drain (it is not tracked as in-flight work).
    #[cfg(feature = "tls")]
    let cert_reloader = secure.as_ref().and_then(|setup| {
        // `--tls-cert-poll 0` keeps the task for SIGHUP on Unix. Where there is
        // no SIGHUP (Windows) that combination is refused at startup, so a task
        // with neither trigger would never run: don't spawn one.
        if setup.poll.is_none() && !cfg!(unix) {
            return None;
        }
        Some(spawn_cert_reloader(setup.clone(), stats.clone()))
    });
    let listener_count = listeners.len();
    let ops_task = ops_listener.map(|listener| {
        let state = Arc::new(ops::OpsState::new(
            listeners.clone(),
            stats.clone(),
            context.clone(),
        ));
        tokio::spawn(ops::serve_http(listener, state, health_max_connections))
    });

    if let Some(admission) = &admission {
        let policy = admission.policy();
        tracing::info!(
            per_ip = ?policy.per_ip,
            per_port = ?policy.per_port,
            global = ?policy.global,
            max_inflight = ?policy.max_inflight,
            reflect = ?policy.reflect,
            allow = policy.allow.len(),
            deny = policy.deny.len(),
            "rstun: abuse guard enabled"
        );
    }

    if let Some(plan) = plan {
        tracing::info!(
            primary = %plan.primary,
            other_ip = %plan.other_ip,
            other_port = plan.other_port,
            "rstun: RFC 5780 enabled (CHANGE-REQUEST / RESPONSE-ORIGIN / OTHER-ADDRESS)"
        );
    }
    if args.mapped_address {
        tracing::info!("rstun: legacy MAPPED-ADDRESS enabled (--mapped-address)");
    }
    if args.rfc3489_compat {
        tracing::info!("rstun: RFC 3489 classic Binding compatibility enabled (--rfc3489-compat)");
    }
    if args.allow_anonymous_stun {
        tracing::info!("rstun: anonymous STUN Binding allowed (--allow-anonymous-stun)");
    }
    if args.no_stun {
        tracing::info!("rstun: TURN-only mode: STUN Binding ignored (--no-stun)");
    }
    if args.no_udp {
        tracing::info!("rstun: plain UDP listeners disabled (--no-udp)");
    }
    if let Some(action) = fingerprint {
        tracing::info!(
            ?action,
            "rstun: FINGERPRINT validation enabled (--check-fingerprint)"
        );
    }
    if args.fingerprint {
        tracing::info!("rstun: response FINGERPRINT enabled (--fingerprint)");
    }
    if args.no_software_attribute {
        tracing::info!(
            "rstun: SOFTWARE omitted from STUN Binding responses (--no-software-attribute)"
        );
    }
    if let Some(server) = alternate_server {
        tracing::info!(
            %server,
            mode = if args.alternate_allow_anonymous { "anonymous" } else { "strict" },
            "rstun: answering with 300 Try Alternate (--alternate-server)"
        );
    }
    if let Some(auth) = &context.auth {
        tracing::info!(
            mode = ?auth.mode(),
            realm = auth.realm(),
            users = auth.user_count(),
            require_sha256 = auth.require_sha256(),
            "rstun: authentication enabled"
        );
        // A 401 is the biggest answer this server emits per request: for a
        // 28-byte probe it is ~3.4-5.0x. Rate limiting is the documented
        // mitigation, so say it out loud when it is missing.
        if admission.is_none() {
            tracing::warn!(
                "rstun: authentication without --rate-limit/--reflect-ratio: a 401 can amplify a \
                 small request by 3-5x; enable the abuse guard in production"
            );
        }
    }
    if let Some(turn) = &turn {
        let config = turn.config();
        tracing::info!(
            relay_ports = ?config.relay_ports,
            max_allocations_per_user = config.max_allocations_per_user,
            max_allocations_per_ip = config.max_allocations_per_ip,
            permission_limit = config.permission_limit,
            lifetime_seconds = config.lifetime.as_secs(),
            bandwidth = config.bandwidth,
            "rstun: TURN relay enabled (long-term credentials required)"
        );
        #[cfg(feature = "tls")]
        if !args.turn_tls_listen.is_empty() {
            tracing::info!(
                listeners = ?args.turn_tls_listen,
                alpn = "stun.turn",
                "rstun: TURN over TLS enabled (turns:)"
            );
        }
        #[cfg(feature = "dtls")]
        if !args.turn_dtls_listen.is_empty() {
            tracing::info!(
                listeners = ?args.turn_dtls_listen,
                "rstun: TURN over DTLS enabled"
            );
        }
        if let Some(auth) = &context.auth
            && auth.has_rest_secret()
        {
            tracing::info!("rstun: TURN REST API credentials enabled (--rest-secret)");
        }
    }
    #[cfg(feature = "tls")]
    if !args.stun_tls_listen.is_empty() {
        tracing::info!(
            listeners = ?args.stun_tls_listen,
            alpn = "stun.nat-discovery",
            "rstun: STUN over TLS enabled"
        );
    }
    #[cfg(feature = "dtls")]
    if !args.stun_dtls_listen.is_empty() {
        tracing::info!(
            listeners = ?args.stun_dtls_listen,
            "rstun: STUN over DTLS enabled"
        );
    }
    tracing::info!(
        software = %software,
        features = BUILD_FEATURES,
        listeners = listener_count,
        "rstun: started, Ctrl-C to stop"
    );

    let exit_code = match wait_for_shutdown().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(%error, "rstun: failed while waiting for a shutdown signal");
            ExitCode::FAILURE
        }
    };

    // 优雅退出（design §5）：先停「收新活」，再等在途，最后才 abort。
    // 第二次信号立刻退出（运维兜底：drain 卡住时不必等超时）。
    stats.begin_drain();
    tokio::spawn(async move {
        if wait_for_shutdown().await.is_ok() {
            tracing::warn!("rstun: second shutdown signal, exiting without draining");
            std::process::exit(0);
        }
    });
    let deadline = tokio::time::Instant::now() + drain_timeout;
    let mut unfinished = 0_u32;
    for task in &mut tasks {
        // `timeout_at` 用同一个截止时间：一个 listener 卡住不会把后面的等待翻倍。
        if tokio::time::timeout_at(deadline, &mut *task).await.is_err() {
            unfinished += 1;
        }
    }
    let in_flight = stats.wait_idle(deadline).await;
    if unfinished > 0 || in_flight > 0 {
        tracing::warn!(
            drain_timeout_ms = drain_timeout.as_millis() as u64,
            unfinished_listeners = unfinished,
            in_flight,
            "rstun: drain timed out, exiting with work still pending"
        );
    } else {
        tracing::info!("rstun: drained, no work in flight");
    }
    for task in tasks {
        task.abort();
    }
    if let Some(task) = sweeper {
        task.abort();
    }
    if let Some(task) = turn_sweeper {
        task.abort();
    }
    if let Some(cluster) = &cluster {
        // Accept loop, per-peer links and the UDP push reader hold `Arc`s of
        // the cluster; stopping them here also drops the control listener.
        cluster.shutdown();
    }
    #[cfg(feature = "tls")]
    if let Some(task) = cert_reloader {
        task.abort();
    }
    if let Some(task) = ops_task {
        // 健康端点留到最后一刻：drain 期间仍可抓取最终指标。
        task.abort();
    }
    // 被拒的请求数与协议统计分开报：前者只有开了抗滥用才非零。
    if let Some(admission) = &admission {
        let counts = admission.counters();
        tracing::info!(
            rate_limited_ip = counts.rate_limited_ip,
            rate_limited_port = counts.rate_limited_port,
            rate_limited_global = counts.rate_limited_global,
            inflight_dropped = counts.inflight_dropped,
            denied = counts.denied,
            reflect_rejected = counts.reflect_rejected,
            allowlisted = counts.allowlisted,
            "rstun: abuse guard counters"
        );
    }
    let (received, answered, dropped) = stats.counters();
    tracing::info!(
        received,
        answered,
        dropped,
        fingerprint_rejected = stats.fingerprint_rejected(),
        "rstun: stopped"
    );
    if let Some(auth) = &context.auth {
        let (authenticated, unauthorized, stale_nonce, bad_request) = auth.counters().snapshot();
        tracing::info!(
            authenticated,
            unauthorized,
            stale_nonce,
            bad_request,
            "rstun: authentication counters"
        );
    }
    if let Some(turn) = &turn {
        let counts = turn.snapshot();
        tracing::info!(
            active_allocations = counts.active,
            created = counts.created,
            expired = counts.expired,
            bytes_in = counts.bytes_in,
            bytes_out = counts.bytes_out,
            rejected_quota = counts.rejected_quota,
            rejected_ports = counts.rejected_ports,
            rejected_family = counts.rejected_family,
            rejected_loopback = counts.rejected_loopback,
            rejected_df = counts.rejected_df,
            bytes_dropped_in = counts.bytes_dropped_in,
            bytes_dropped_out = counts.bytes_dropped_out,
            handshake_failed = counts.handshake_failed,
            "rstun: TURN counters"
        );
    }
    // Same precedent as `handshake_failed`: the reload outcome is an exit-log
    // line as well as the two `/metrics` families.
    #[cfg(feature = "tls")]
    if let Some(secure) = stats.secure() {
        let counts = secure.snapshot();
        tracing::info!(
            reload_ok = counts.reload_ok,
            reload_failed = counts.reload_failed,
            cert_expires_seconds = counts.cert_expires_seconds,
            "rstun: TLS certificate counters"
        );
    }
    exit_code
}

/// Spawn one listener task, logging if it ever stops (a dead listener must not
/// leave the process quietly serving with fewer sockets than it announced).
///
/// The returned [`ops::ListenerHealth`] is what `/healthz` reads: the task holds
/// the lease for its whole life, so *any* way of ending (error return, normal
/// return while draining, abort) marks that listener stale.
fn spawn_listener<F>(
    name: String,
    listener: F,
) -> (tokio::task::JoinHandle<()>, ops::ListenerHealth)
where
    F: std::future::Future<Output = std::io::Result<()>> + Send + 'static,
{
    let health = ops::ListenerHealth::new(name.clone());
    let lease = health.lease();
    let task = tokio::spawn(async move {
        let _lease = lease;
        if let Err(error) = listener.await {
            tracing::error!(listener = %name, %error, "rstun: listener stopped");
        }
    });
    (task, health)
}

/// Requests below this size get an answer without the optional `SOFTWARE`
/// attribute when they carry a redirect attribute (see [`answer_software`]).
const SMALL_REDIRECT_REQUEST: usize = 40;

/// Is this message one the reflection guard has jurisdiction over?
///
/// The guard only applies to **UDP** (a TCP answer can only reach the peer that
/// opened the connection) and only to a redirect this server can actually
/// honour: `RESPONSE-PORT` always can, `CHANGE-REQUEST` only when the socket it
/// arrived on is part of a local `--alt-listen` plan or a validated `--alt-peer`
/// federation ring (i.e. `changed_socket` answers `Some`). A `CHANGE-REQUEST`
/// that cannot be honoured is answered with 420 by `decide` instead.
///
/// [`answer_software`] uses the same predicate on purpose: the SOFTWARE rule
/// must not be wider than the guard, otherwise a TCP probe would lose its
/// `SOFTWARE` for no reason.
fn redirect_is_guarded(
    transport: Transport,
    message: &protocol::Message<'_>,
    local: SocketAddr,
    context: &ServerContext,
) -> bool {
    if transport != Transport::Udp {
        return false;
    }
    protocol::response_port(message.body).is_some()
        || protocol::change_request(message.body)
            .filter(protocol::ChangeRequest::any)
            .is_some_and(|request| context.changed_socket(local, request).is_some())
}

/// The `SOFTWARE` value to put into a Binding success answer.
///
/// `SOFTWARE` is optional (RFC 5389 §15.5.1) and costs 20 bytes on the wire.
/// With the abuse guard on, a *small* probe **inside the guard's domain** (see
/// [`redirect_is_guarded`]) gets an answer without it: the fixed part is then
/// just `XOR-MAPPED-ADDRESS` (12), `MAPPED-ADDRESS` (12, mandatory in an
/// RFC 5780 answer) and, with `--alt-listen`, the RFC 5780 pair (24). A 28-byte
/// probe therefore gets 32 bytes plain or 68 bytes as an RFC 5780 answer, which
/// is the irreducible size the [`limit::REFLECT_ALLOWANCE`] pays for.
///
/// Everything else keeps the full `SOFTWARE`: plain Binding (byte-frozen), any
/// request of [`SMALL_REDIRECT_REQUEST`] bytes or more, a TCP probe, and a
/// `CHANGE-REQUEST` that cannot redirect (it gets the small `420` instead).
/// With the guard off the full value is always used, so the default path stays
/// byte-for-byte the pre-guard one.
fn answer_software<'a>(
    request_len: usize,
    message: &protocol::Message<'_>,
    local: SocketAddr,
    transport: Transport,
    context: &ServerContext,
    software: &'a str,
) -> &'a str {
    if context.hide_software {
        return "";
    }
    let guard_on = context
        .admission
        .as_ref()
        .is_some_and(|admission| admission.policy().reflect.is_some());
    if !guard_on
        || request_len >= SMALL_REDIRECT_REQUEST
        || !redirect_is_guarded(transport, message, local, context)
    {
        return software;
    }
    ""
}

/// Does a success answer carry `MAPPED-ADDRESS`?
///
/// Explicit `--mapped-address`, **or** an RFC 5780 response: §6.1 requires both
/// `MAPPED-ADDRESS` and `XOR-MAPPED-ADDRESS` whenever the server includes the
/// `RESPONSE-ORIGIN` / `OTHER-ADDRESS` pair. The plain (non-5780) path keeps
/// the byte-frozen default of omitting it. Both `decide` and `reflect_guard`
/// call this helper so the estimate is measured on the same shape as the answer.
fn has_mapped_address(
    context: &ServerContext,
    addresses: Option<protocol::ResponseAddresses>,
) -> bool {
    context.mapped_address || addresses.is_some()
}

/// Seal an answer with the authenticated request's single integrity attribute
/// (`identity.integrity`; RFC 8489 §9.1.3/§9.2.4: a response carries at most
/// one of `MESSAGE-INTEGRITY` / `MESSAGE-INTEGRITY-SHA256`).
///
/// `None` is the unauthenticated path — and the byte-frozen default — so the
/// helper is a no-op there. The one answer this cannot cover is `500`: it is
/// built where the failure happens (`respond_to_datagram`), below `decide`, so
/// no identity is available (README documents that).
fn seal_answer(bytes: Vec<u8>, identity: Option<&auth::Identity>) -> Vec<u8> {
    match identity {
        Some(identity) => auth::seal(bytes, identity),
        None => bytes,
    }
}

/// `--fingerprint`: append a `FINGERPRINT` as the last attribute of a STUN
/// Binding response (after `SOFTWARE`/`PADDING`/`MESSAGE-INTEGRITY`).
///
/// Off by default, so this is a no-op on the byte-frozen default path. Only
/// `decide_guarded` outputs pass through here: `500 Server Error` (built below
/// `decide`) and TURN responses keep their fixed shapes.
fn finalize_stun_response(bytes: Vec<u8>, context: &ServerContext) -> Vec<u8> {
    if context.respond_fingerprint {
        protocol::append_fingerprint(bytes)
    } else {
        bytes
    }
}

/// How many bytes `--fingerprint` adds to every response the guard estimates.
fn response_fingerprint_overhead(context: &ServerContext) -> usize {
    if context.respond_fingerprint {
        protocol::FINGERPRINT_ATTRIBUTE_LEN
    } else {
        0
    }
}

/// Apply the response `FINGERPRINT` policy to one `decide`/guard decision.
/// `Ignore` and the TURN `Bind`/`BoundRemote` variants are left untouched.
fn finalize_decision(decision: Decision, context: &ServerContext) -> Decision {
    if !context.respond_fingerprint {
        return decision;
    }
    match decision {
        Decision::Respond(bytes) => Decision::Respond(finalize_stun_response(bytes, context)),
        Decision::RespondFrom { from, to, bytes } => Decision::RespondFrom {
            from,
            to,
            bytes: finalize_stun_response(bytes, context),
        },
        other => other,
    }
}

/// Resolve one message into a response, or explain why it is ignored.
///
/// `local` is the address of the socket / connection the message arrived on.
/// Without RFC 5780 it is only bookkeeping; with `--alt-listen` it also becomes
/// `RESPONSE-ORIGIN` and the basis for `CHANGE-REQUEST`.
fn decide(
    datagram: &[u8],
    peer: SocketAddr,
    local: SocketAddr,
    transport: Transport,
    context: &ServerContext,
    software: &str,
) -> Result<Decision, protocol::ParseError> {
    let message = protocol::parse(datagram)?;
    if protocol::message_class(message.msg_type) != MessageClass::Request {
        return Ok(Decision::Ignore("not a request"));
    }
    if protocol::message_method(message.msg_type) != BINDING_METHOD {
        // RFC 5389 §7.3 / RFC 8489 §6.3 require an unsupported method to fail
        // the basic check silently. This server intentionally answers with
        // `<method> Error Response 400` for observability and TURN /
        // `--fingerprint` consistency (registered deviation; see
        // docs/book/src/protocol.md).
        tracing::debug!(
            %peer,
            transaction_id = %message.transaction_id,
            method = protocol::message_method(message.msg_type),
            "rstun: unsupported method"
        );
        return Ok(Decision::Respond(protocol::error_response(
            &message.transaction_id,
            protocol::message_method(message.msg_type),
            protocol::ERROR_BAD_REQUEST,
            "Bad Request",
        )));
    }

    // `--no-stun` (TURN-only): modern Binding requests get no response at all.
    // Placed after the method check and before alternate/auth so no 200/300/401
    // can be produced; TURN methods were consumed by the TURN dispatcher before
    // reaching this fallback.
    if context.no_stun {
        tracing::debug!(
            %peer,
            transaction_id = %message.transaction_id,
            "rstun: Binding ignored (--no-stun)"
        );
        return Ok(Decision::Ignore("--no-stun: Binding disabled"));
    }

    // `--alternate-allow-anonymous` (explicit opt-in): keep the legacy
    // pre-auth, unsigned redirect. It is a documented deviation from RFC 5389
    // §15.6 / RFC 8489 §14.8, and still must not emit `ALTERNATE-SERVER` for a
    // target of the wrong address family.
    if context.alternate_allow_anonymous
        && let Some(server) = context.alternate_server
    {
        match alternate_target(peer.ip(), server) {
            Some(server) => {
                tracing::debug!(
                    %peer,
                    transaction_id = %message.transaction_id,
                    %server,
                    "rstun: answering anonymous 300 Try Alternate"
                );
                return Ok(Decision::Respond(protocol::alternate_server_response(
                    &message.transaction_id,
                    BINDING_METHOD,
                    server,
                )));
            }
            None => tracing::debug!(
                %peer,
                transaction_id = %message.transaction_id,
                %server,
                "rstun: --alternate-server target is a different address family; \
                 answering as a plain Binding request"
            ),
        }
    }

    // RFC 5389 §10: authentication, when configured, comes after FINGERPRINT
    // (checked in [`decide_guarded`]: message integrity before credential
    // integrity), but before every other attribute check, so an unauthenticated
    // client cannot probe the 420/400 branches.
    //
    // The rate-limit buckets have already run in the caller (`admit` /
    // `check_rates`), which is what keeps a 401 flood inside the guard: the
    // answer may be bigger than the request, but not more frequent.
    let identity = match &context.auth {
        Some(_) if !context.binding_requires_auth() => None,
        Some(auth) => {
            // One clock read per request: the challenge/438 nonce must be issued
            // against the same instant that judged the request's own nonce.
            let now = SystemTime::now();
            // `HEADER_LEN + body.len()` is the declared frame: a UDP datagram
            // may carry trailing junk, and the MAC covers only the frame.
            let frame = &datagram[..protocol::HEADER_LEN + message.body.len()];
            let outcome = auth.verify(frame, &message, peer, now);
            auth.count(&outcome);
            match outcome {
                Ok(identity) => {
                    tracing::debug!(
                        %peer,
                        transaction_id = %message.transaction_id,
                        username = %identity.username,
                        "rstun: authenticated"
                    );
                    Some(identity)
                }
                Err(rejection) => {
                    tracing::debug!(
                        %peer,
                        transaction_id = %message.transaction_id,
                        ?rejection,
                        "rstun: authentication rejected"
                    );
                    return Ok(Decision::Respond(auth.rejection_response(
                        rejection,
                        &message.transaction_id,
                        BINDING_METHOD,
                        peer,
                        now,
                    )));
                }
            }
        }
        None => None,
    };

    // Strict `--alternate-server` (default): RFC 5389 §15.6 / RFC 8489 §14.8
    // only allow `300 Try Alternate` for an authenticated request, and the
    // response must be protected by the selected single integrity attribute
    // (legacy -> MESSAGE-INTEGRITY, explicit negotiation ->
    // MESSAGE-INTEGRITY-SHA256). It still wins over RFC 5780 routing
    // attributes and 420.
    if !context.alternate_allow_anonymous
        && identity.is_some()
        && let Some(server) = context.alternate_server
    {
        match alternate_target(peer.ip(), server) {
            Some(server) => {
                tracing::debug!(
                    %peer,
                    transaction_id = %message.transaction_id,
                    %server,
                    "rstun: answering 300 Try Alternate"
                );
                return Ok(Decision::Respond(seal_answer(
                    protocol::alternate_server_response(
                        &message.transaction_id,
                        BINDING_METHOD,
                        server,
                    ),
                    identity.as_ref(),
                )));
            }
            None => tracing::debug!(
                %peer,
                transaction_id = %message.transaction_id,
                %server,
                "rstun: --alternate-server target is a different address family; \
                 answering as a plain Binding request"
            ),
        }
    }

    // RFC 5389 §7.3.1: a request carrying an attribute we do not implement must
    // be *rejected* with 420, not answered partially — a client that sends an
    // extension we ignore cannot tell "unsupported" from "malformed answer".
    // The list in the response says which attribute to stop sending.
    //
    // RFC 5780 §6: a UDP `CHANGE-REQUEST` this socket cannot honour (no plan /
    // federation, or a plain `--listen`/`--listen-v6` socket) is also answered
    // with `420` and `UNKNOWN-ATTRIBUTES` listing `CHANGE-REQUEST` (0x0003) —
    // the client must learn that the change mechanism is unavailable, not get a
    // 200 that looks like the change succeeded. TCP ignores CHANGE-REQUEST and
    // answers on the same connection (§3.2 filtering is UDP-only).
    let mut unknown = protocol::unknown_attributes(message.body);
    if transport == Transport::Udp
        && let Some(request) = protocol::change_request(message.body)
        && context.changed_socket(local, request).is_none()
        && !unknown.contains(&protocol::ATTR_CHANGE_REQUEST)
    {
        unknown.push(protocol::ATTR_CHANGE_REQUEST);
    }
    if !unknown.is_empty() {
        tracing::debug!(
            %peer,
            transaction_id = %message.transaction_id,
            ?unknown,
            "rstun: unknown comprehension-required attributes"
        );
        return Ok(Decision::Respond(seal_answer(
            protocol::unknown_attributes_response(
                &message.transaction_id,
                BINDING_METHOD,
                &unknown,
            ),
            identity.as_ref(),
        )));
    }

    // RFC 5780 §7.6 PADDING: echo the same amount of filler back, so an MTU /
    // fragmentation probe sees an equally large answer. Length only — the value
    // is meaningless by definition.
    let padding = protocol::padding_len(message.body);
    // RFC 5780 §6 (response processing): "If the Request also contains the
    // RESPONSE-PORT attribute the server MUST return an error response of type
    // 400"; §7.5 restates it as "The server MUST NOT process a request
    // containing a RESPONSE-PORT and a PADDING attribute", and §10 as "Requests
    // containing both RESPONSE-PORT and PADDING are rejected by the server".
    // The two attributes probe different things (datagram size vs. alternate
    // return port), so the combination is *refused* with a visible 400 rather
    // than silently dropped — a dropped datagram only looks like a filtered path.
    let response_port = protocol::response_port(message.body);
    if padding.is_some() && response_port.is_some() {
        tracing::debug!(
            %peer,
            transaction_id = %message.transaction_id,
            "rstun: PADDING together with RESPONSE-PORT (RFC 5780 §6)"
        );
        return Ok(Decision::Respond(seal_answer(
            protocol::error_response(
                &message.transaction_id,
                BINDING_METHOD,
                protocol::ERROR_BAD_REQUEST,
                "Bad Request",
            ),
            identity.as_ref(),
        )));
    }

    // Where the answer goes and which socket sends it. Only UDP can do anything
    // unusual: over TCP the reply can only travel back on the connection it
    // arrived on, so both `RESPONSE-PORT` and `CHANGE-REQUEST` are ignored there
    // (RFC 5780 §5 is defined for UDP).
    let (from, to, addresses) = response_route(&message, peer, local, transport, context);

    tracing::debug!(
        source = %peer,
        mapped = %peer,
        %local,
        transaction_id = %message.transaction_id,
        response_origin = ?addresses.map(|addresses| addresses.origin),
        padding = ?padding,
        %from,
        %to,
        "rstun: binding request"
    );

    let bytes = protocol::binding_success_response_reserved(
        &protocol::SuccessResponse {
            transaction_id: &message.transaction_id,
            peer,
            software: answer_software(
                datagram.len(),
                &message,
                local,
                transport,
                context,
                software,
            ),
            addresses,
            mapped_address: has_mapped_address(context, addresses),
            padding,
        },
        // Leave room for the attributes appended after `PADDING` (RFC 5780
        // §7.6 keeps it last): `auth::seal` inserts the single selected
        // integrity attribute before it and `--fingerprint` appends
        // `FINGERPRINT` after it. Without
        // this reserve a near-maximum `PADDING` would leave no bytes for the
        // fingerprint (and could overflow `seal`'s 16-bit length).
        identity
            .as_ref()
            .map_or(0, |identity| identity.integrity.attribute_size())
            + response_fingerprint_overhead(context),
    );
    // RFC 5389 §10.2.2 / RFC 8489 §9.2.4: *every* answer to an authenticated
    // request (200 / 420 / 400) carries the selected single integrity
    // attribute. Added *after* the frozen default shape, so an unauthenticated
    // deployment emits exactly the pre-auth bytes.
    let bytes = seal_answer(bytes, identity.as_ref());
    if from == local && to == peer {
        Ok(Decision::Respond(bytes))
    } else {
        Ok(Decision::RespondFrom { from, to, bytes })
    }
}

/// Where an answer goes and which socket sends it.
///
/// Split out of [`decide`] because the reflection guard has to *estimate* the
/// very same answer before `decide` builds it: one implementation of the RFC
/// 5780 routing rules, two callers.
///
/// The two attributes are orthogonal and may both apply:
/// * §7.2 `CHANGE-REQUEST` picks the *source* socket;
/// * §7.5 `RESPONSE-PORT` picks the *destination* port, keeping both the
///   source IP and the source port ("the Binding Response MUST be transmitted
///   to the source IP address of the Binding Request and the port contained in
///   RESPONSE-PORT").
fn response_route(
    message: &protocol::Message<'_>,
    peer: SocketAddr,
    local: SocketAddr,
    transport: Transport,
    context: &ServerContext,
) -> (SocketAddr, SocketAddr, Option<protocol::ResponseAddresses>) {
    let (from, to) = match transport {
        Transport::Tcp => (local, peer),
        Transport::Udp => {
            // RFC 5780 §6: a server that cannot honour CHANGE-REQUEST (a
            // plain `--listen`/`--listen-v6` socket, or no plan at all) is
            // answered with 420 in `decide` before reaching here; this fallback
            // keeps the route on the entry socket for anything that slips past
            // (e.g. an invalid CHANGE-REQUEST value, which is ignored).
            let from = protocol::change_request(message.body)
                .filter(protocol::ChangeRequest::any)
                .and_then(|request| context.changed_socket(local, request))
                .unwrap_or(local);
            let to = match protocol::response_port(message.body) {
                // Any 16-bit port is a legal destination; whether anything
                // listens there is the client's problem (`0` included — the
                // kernel refuses the send, we log it and keep serving).
                Some(port) => SocketAddr::new(peer.ip(), port),
                None => peer,
            };
            (from, to)
        }
    };
    // RFC 5780 is UDP-only in federation mode: a federated member's TCP
    // Binding must not emit RESPONSE-ORIGIN / OTHER-ADDRESS (single-instance
    // TCP behaviour is unchanged).
    let addresses = if transport == Transport::Tcp && context.is_federated() {
        None
    } else {
        context.addresses(local, from)
    };
    (from, to, addresses)
}

/// Decide one **RFC 3489 classic** datagram (`--rfc3489-compat`, plain UDP).
///
/// Only reached when the normal parser rejected the frame with `BadCookie`.
/// The response is a classic frame (cookie field copied verbatim, only
/// `MAPPED-ADDRESS` on success) and is deliberately **not** passed through
/// `finalize_decision`: `--fingerprint` / `--mapped-address` /
/// `--no-software-attribute` / RFC 5780 shape the modern path only.
fn decide_classic(datagram: &[u8], peer: SocketAddr) -> Result<Decision, protocol::ParseError> {
    let message = protocol::parse_classic(datagram)?;
    if protocol::message_class(message.msg_type) != MessageClass::Request {
        return Ok(Decision::Ignore("not a request"));
    }
    let method = protocol::message_method(message.msg_type);
    if method != BINDING_METHOD {
        tracing::debug!(
            %peer,
            transaction_id = %message.transaction_id,
            method,
            "rstun: classic unsupported method"
        );
        return Ok(Decision::Respond(protocol::classic_error_response(
            message.cookie,
            &message.transaction_id,
            method,
            protocol::ERROR_BAD_REQUEST,
            "Bad Request",
            &[],
        )));
    }
    // RFC 5389 §12.2: to interoperate with RFC 3489 clients, the server MUST
    // treat RESPONSE-ADDRESS (0x0002) and CHANGE-REQUEST (0x0003) as unknown
    // comprehension-required attributes. RESPONSE-ADDRESS is already missing
    // from the modern known table, but CHANGE-REQUEST is known there for
    // RFC 5780, so merge it back by presence alone (not via `change_request()`,
    // which also requires a well-formed value). First-seen order is kept and a
    // repeated type is listed once.
    let base_unknown = protocol::unknown_attributes(message.body);
    let has_change_request = protocol::attributes(message.body)
        .any(|attribute| attribute.attr_type == protocol::ATTR_CHANGE_REQUEST);
    let unknown = if has_change_request {
        let mut merged = Vec::new();
        for attribute in protocol::attributes(message.body) {
            let attr_type = attribute.attr_type;
            if (attr_type == protocol::ATTR_CHANGE_REQUEST || base_unknown.contains(&attr_type))
                && !merged.contains(&attr_type)
            {
                merged.push(attr_type);
            }
        }
        merged
    } else {
        base_unknown
    };
    if !unknown.is_empty() {
        tracing::debug!(
            %peer,
            transaction_id = %message.transaction_id,
            ?unknown,
            "rstun: classic unknown comprehension-required attributes"
        );
        return Ok(Decision::Respond(protocol::classic_error_response(
            message.cookie,
            &message.transaction_id,
            BINDING_METHOD,
            protocol::ERROR_UNKNOWN_ATTRIBUTE,
            "Unknown Attribute",
            &unknown,
        )));
    }
    tracing::debug!(
        source = %peer,
        mapped = %peer,
        transaction_id = %message.transaction_id,
        "rstun: classic RFC 3489 binding request"
    );
    Ok(Decision::Respond(
        protocol::classic_binding_success_response(message.cookie, &message.transaction_id, peer),
    ))
}

/// [`decide`], with the abuse guard's reflection check and the optional
/// `FINGERPRINT` validation in front of it.
///
/// Both are off by default, so without flags this is `decide` plus one `Option`
/// test; only when one of them is enabled is the message parsed a second time
/// (the pre-existing shape for the reflection guard, kept because `decide` must
/// stay byte-for-byte the function it was).
fn decide_guarded(
    datagram: &[u8],
    peer: SocketAddr,
    local: SocketAddr,
    transport: Transport,
    context: &ServerContext,
    software: &str,
    stats: &ServerStats,
) -> Result<Decision, protocol::ParseError> {
    let reflect = context
        .admission
        .as_ref()
        .and_then(|admission| admission.policy().reflect);
    let decision = if context.fingerprint.is_none() && reflect.is_none() && context.auth.is_none() {
        decide(datagram, peer, local, transport, context, software)?
    } else {
        let message = protocol::parse(datagram)?;
        if let Some(action) = context.fingerprint
            && let Some(decision) = fingerprint_guard(datagram, &message, action, transport, stats)
        {
            decision
        } else if let Some(admission) = &context.admission
            && let Some(policy) = reflect
        {
            let inbound = Inbound {
                datagram,
                peer,
                local,
                transport,
                context,
                software,
            };
            if let Some(decision) = reflect_guard(&inbound, &message, admission, policy, stats) {
                decision
            } else {
                decide(datagram, peer, local, transport, context, software)?
            }
        } else {
            decide(datagram, peer, local, transport, context, software)?
        }
    };
    Ok(finalize_decision(decision, context))
}

/// Validate `FINGERPRINT` when `--check-fingerprint` is on (RFC 5389 §15.5).
///
/// Only **requests** are validated: a server must not answer an indication or a
/// response at all, so a bad fingerprint there stays silence (`decide` ignores
/// the message for its own reasons). A structural error (another attribute after
/// `FINGERPRINT`) is always answered with `400`; only a CRC mismatch honours
/// `--fingerprint-action=drop`, because a misplaced attribute means the client
/// cannot interpret the message boundary either way.
fn fingerprint_guard(
    datagram: &[u8],
    message: &protocol::Message<'_>,
    action: FingerprintAction,
    transport: Transport,
    stats: &ServerStats,
) -> Option<Decision> {
    if protocol::message_class(message.msg_type) != MessageClass::Request {
        return None;
    }
    let frame = &datagram[..protocol::HEADER_LEN + message.body.len()];
    let verdict = protocol::check_fingerprint(frame);
    if matches!(
        verdict,
        protocol::FingerprintVerdict::Absent | protocol::FingerprintVerdict::Valid
    ) {
        return None;
    }
    stats.count_fingerprint_rejected();
    tracing::debug!(
        transaction_id = %message.transaction_id,
        ?verdict,
        ?action,
        "rstun: FINGERPRINT rejected"
    );
    match (verdict, action) {
        (protocol::FingerprintVerdict::NotLast, _) | (_, FingerprintAction::Answer) => {
            Some(Decision::Respond(protocol::error_response(
                &message.transaction_id,
                protocol::message_method(message.msg_type),
                protocol::ERROR_BAD_REQUEST,
                "Bad Request",
            )))
        }
        (_, FingerprintAction::Drop) => {
            // Counted twice on purpose: `dropped` keeps `received = answered +
            // dropped` readable for this path, `fingerprint_rejected` says *why*.
            stats.count_dropped(transport);
            Some(Decision::Ignore("fingerprint mismatch"))
        }
    }
}

/// The request path's fixed context, bundled so the guard stays readable.
struct Inbound<'a> {
    datagram: &'a [u8],
    peer: SocketAddr,
    local: SocketAddr,
    transport: Transport,
    context: &'a ServerContext,
    software: &'a str,
}

/// Anti-reflection: refuse the attributes that let one small datagram make us
/// send a large answer somewhere else (design §2/§4).
///
/// Only `RESPONSE-PORT` (moves the answer to an arbitrary **destination** port —
/// the classic spoofed-source reflector) and `CHANGE-REQUEST` (moves the
/// **source**) are gated; plain Binding is untouched, otherwise every probe
/// would need to be as large as its answer.
///
/// The comparison uses the real encoder, not a guess: the same
/// [`protocol::SuccessResponse`] `decide` will build is serialised and measured.
fn reflect_guard(
    inbound: &Inbound<'_>,
    message: &protocol::Message<'_>,
    admission: &limit::Admission,
    policy: limit::Reflect,
    stats: &ServerStats,
) -> Option<Decision> {
    // A TCP answer can only travel back on the connection the request came in
    // on, so it cannot reflect onto a third party: the guard is UDP-only.
    if inbound.transport != Transport::Udp {
        return None;
    }
    // `--allow` is the operator saying "these sources are mine": an allowlisted
    // source is exempt from the amplification rules (NAT'd probe networks, the
    // monitoring host, …). Rate limits still apply unless `--allow` skipped
    // them too, and the global/in-flight caps are never bypassed.
    if admission.is_allowlisted(inbound.peer.ip()) {
        return None;
    }
    // Everything else is either answered with a small 400/420 or ignored by
    // `decide`; there is no large answer to prevent.
    //
    // `--alternate-server` changes that: every Binding request (even one with an
    // unknown comprehension-required attribute, which `decide` never reaches)
    // gets the 300/401 path. The guard therefore estimates *that* answer below.
    let alternate = inbound.context.alternate_server.is_some();
    if protocol::message_class(message.msg_type) != MessageClass::Request
        || protocol::message_method(message.msg_type) != BINDING_METHOD
        || (!alternate && !protocol::unknown_attributes(message.body).is_empty())
    {
        return None;
    }
    let padding = protocol::padding_len(message.body);
    let response_port = protocol::response_port(message.body);
    // RESPONSE-PORT + PADDING is a 400 (RFC 5780 §6) — a *refusal*, so it goes
    // through the same "a refusal must not amplify" rule as everything else on
    // this path (and is counted in `reflect_rejected`). Without the guard,
    // `decide` still answers the 400 itself. With `--alternate-server` the
    // answer is a 300 (redirect wins), so this early refusal does not apply.
    if !alternate && padding.is_some() && response_port.is_some() {
        return Some(reflection_refusal(
            inbound, message, policy, admission, stats,
        ));
    }
    // The guard's domain: UDP, and a redirect we can actually honour
    // (`RESPONSE-PORT` always, `CHANGE-REQUEST` only with a plan). A
    // `CHANGE-REQUEST` without a plan moves nothing, so it is not a reflection
    // vector and must not be gated — 28-byte RFC 5780 probes would otherwise be
    // refused for no reason. `answer_software` shares this predicate.
    if !redirect_is_guarded(inbound.transport, message, inbound.local, inbound.context) {
        return None;
    }

    if inbound.datagram.len() < policy.min_request {
        return Some(reflection_refusal(
            inbound, message, policy, admission, stats,
        ));
    }

    let context = inbound.context;
    // Estimate with the very bytes `decide` will emit, otherwise the ratio would
    // be measured on a different message than the one we send: a 300 is fixed
    // size, a success answer depends on SOFTWARE / RFC 5780 / PADDING.
    //
    // Normally the fallback is the success answer (plus the integrity overhead
    // when auth is configured), but an unauthenticated request then gets the
    // 401 challenge instead of a 400-byte 300/200. Take the upper bound of the
    // two: an underestimate would let every ratio boundary be walked past.
    let (_from, _to, addresses) = response_route(
        message,
        inbound.peer,
        inbound.local,
        inbound.transport,
        context,
    );
    let integrity_reserve = if context.binding_requires_auth() {
        context
            .auth
            .as_ref()
            .map_or(0, |auth| auth.response_integrity_overhead(message))
    } else {
        0
    };
    let success = protocol::binding_success_response_reserved(
        &protocol::SuccessResponse {
            transaction_id: &message.transaction_id,
            peer: inbound.peer,
            software: answer_software(
                inbound.datagram.len(),
                message,
                inbound.local,
                inbound.transport,
                context,
                inbound.software,
            ),
            addresses,
            mapped_address: has_mapped_address(context, addresses),
            padding,
        },
        integrity_reserve + response_fingerprint_overhead(context),
    )
    .len()
        + integrity_reserve
        + response_fingerprint_overhead(context);
    let success_estimate = if context.binding_requires_auth() {
        match &context.auth {
            Some(auth) => {
                success.max(auth.challenge_len() + response_fingerprint_overhead(context))
            }
            None => success,
        }
    } else {
        success
    };
    let estimated = match context.alternate_server {
        Some(server) if alternate_target(inbound.peer.ip(), server).is_some() => {
            if context.alternate_allow_anonymous {
                // Legacy anonymous opt-in mode: 300 goes out before auth and is
                // never signed, so this is the exact answer size.
                protocol::alternate_server_response(&message.transaction_id, BINDING_METHOD, server)
                    .len()
                    + response_fingerprint_overhead(context)
            } else {
                // Strict mode: authenticated requests get the signed 300, an
                // unauthenticated one gets the 401 challenge. Take the upper
                // bound, like the success/challenge pair above.
                let signed = protocol::alternate_server_response(
                    &message.transaction_id,
                    BINDING_METHOD,
                    server,
                )
                .len()
                    + integrity_reserve
                    + response_fingerprint_overhead(context);
                let challenge = if context.binding_requires_auth() {
                    context.auth.as_ref().map_or(0, |auth| {
                        auth.challenge_len() + response_fingerprint_overhead(context)
                    })
                } else {
                    0
                };
                signed.max(challenge)
            }
        }
        // No configured target, or a target of the other address family (which
        // is never emitted): `decide` answers the ordinary success / challenge.
        _ => success_estimate,
    };
    if !policy.allows_response(inbound.datagram.len(), estimated) {
        return Some(reflection_refusal(
            inbound, message, policy, admission, stats,
        ));
    }
    None
}

/// Answer a refused reflection probe — without becoming a reflector ourselves.
///
/// A `400 Bad Request` is **40 bytes** (20-byte header + 20-byte `ERROR-CODE`
/// with the "Bad Request" reason). The refusal is only sent while it fits the
/// *strict* ratio — deliberately without the [`limit::REFLECT_ALLOWANCE`] the
/// success path gets, because that allowance pays for attributes (XOR / SOFTWARE
/// / RFC 5780 pair) a 400 does not carry. If the 400 would be bigger than the
/// request allows, the datagram is dropped silently. Either way it is counted:
/// `reflect_rejected` plus the ordinary `dropped`, like every other refusal.
fn reflection_refusal(
    inbound: &Inbound<'_>,
    message: &protocol::Message<'_>,
    policy: limit::Reflect,
    admission: &limit::Admission,
    stats: &ServerStats,
) -> Decision {
    admission.count_reflect_rejected();
    stats.count_dropped(inbound.transport);
    let bad_request = protocol::error_response(
        &message.transaction_id,
        BINDING_METHOD,
        protocol::ERROR_BAD_REQUEST,
        "Bad Request",
    );
    // `--fingerprint` appends 8 bytes to the sent 400 too, so the refusal must
    // be measured on the finalized size — otherwise enabling it would turn a
    // borderline refusal into an amplifier.
    let answer_len = bad_request.len() + response_fingerprint_overhead(inbound.context);
    if answer_len as f64 <= inbound.datagram.len() as f64 * policy.ratio {
        Decision::Respond(bad_request)
    } else {
        Decision::Ignore("reflection guard: too small to answer without amplifying")
    }
}

/// Serve one UDP socket until draining starts (or the task is aborted).
///
/// Two shapes, chosen once at startup:
///
/// * **serial** (no `--max-inflight`): one datagram at a time in this task —
///   the default path, unchanged, no extra tasks;
/// * **concurrent** (`--max-inflight` set): each datagram gets its own task so
///   the in-flight cap can actually be reached. In the serial loop one listener
///   holds at most one permit, so a cap above 1 could never trigger and
///   `--max-inflight 1` would silently do nothing.
///
/// Draining only stops the *read*: the datagram in this task's hands finishes
/// (including its send) before the loop exits, and the spawned shape is counted
/// by [`ServerStats::enter`] so the shutdown path can wait for it.
async fn serve_udp(
    socket: Arc<UdpSocket>,
    context: Arc<ServerContext>,
    software: Arc<str>,
    stats: Arc<ServerStats>,
) -> std::io::Result<()> {
    let local = socket.local_addr()?;
    tracing::info!(%local, "rstun: UDP listener ready");
    let concurrent = context
        .admission
        .as_ref()
        .is_some_and(|admission| admission.policy().max_inflight.is_some());
    let mut drain = stats.subscribe_drain();
    if stats.is_draining() {
        return Ok(());
    }
    let mut buffer = vec![0_u8; UDP_RECV_BUFFER];
    loop {
        let received = tokio::select! {
            biased;
            // SIGTERM: stop taking new datagrams; the socket stays bound.
            _ = drain.changed() => break,
            received = socket.recv_from(&mut buffer) => received,
        };
        let (len, peer) = match received {
            Ok(received) => received,
            Err(error) => {
                // 单个 datagram 的读错误（瞬时 ICMP 等）不该打死监听。
                stats.count_socket_error(Transport::Udp);
                tracing::warn!(%local, %error, "rstun: UDP recv_from failed");
                tokio::time::sleep(RECV_ERROR_BACKOFF).await;
                continue;
            }
        };
        stats.count_received(Transport::Udp);
        // 抗滥用准入：在解析/判定之前只做「能不能处理」的判定，不改协议语义。
        // permit 必须活到响应发出之后 —— 在途上限统计的就是「正在处理的请求」。
        let permit = match context.admit(peer) {
            None => None,
            Some(Ok(permit)) => Some(permit),
            Some(Err(refusal)) => {
                stats.count_dropped(Transport::Udp);
                tracing::debug!(
                    %local,
                    %peer,
                    reason = refusal.reason(),
                    counter = refusal.counter(),
                    "rstun: UDP datagram refused by abuse guard"
                );
                continue;
            }
        };
        if concurrent {
            let socket = socket.clone();
            let context = context.clone();
            let software = software.clone();
            let stats = stats.clone();
            let datagram = buffer[..len].to_vec();
            // Counted *before* the spawn: otherwise a SIGTERM landing in the gap
            // could see an empty in-flight set and abort this datagram.
            let in_flight = stats.enter();
            tokio::spawn(async move {
                respond_to_datagram(&socket, &context, &software, &stats, local, peer, &datagram)
                    .await;
                drop(in_flight);
                // Releasing the permit last is what the cap counts.
                drop(permit);
            });
        } else {
            let in_flight = stats.enter();
            respond_to_datagram(
                &socket,
                &context,
                &software,
                &stats,
                local,
                peer,
                &buffer[..len],
            )
            .await;
            drop(in_flight);
            drop(permit);
        }
    }
    tracing::info!(%local, "rstun: UDP listener stopped (draining)");
    Ok(())
}

/// Map a failed `send_to` to a STUN error code, or `None` when the failure is the
/// **client's** address problem rather than an internal one (design §2).
///
/// `ConnectionRefused` / `NetworkUnreachable` / `AddrNotAvailable` describe where
/// the datagram was going, not what this server did: answering them with `500`
/// would claim an internal fault and add traffic to a path that is already
/// broken. Everything else means the send failed for a reason we cannot express
/// in the original answer, so the client gets an explicit `500 Server Error`.
fn server_error_for(error: &std::io::Error) -> Option<u16> {
    match error.kind() {
        std::io::ErrorKind::ConnectionRefused
        | std::io::ErrorKind::NetworkUnreachable
        | std::io::ErrorKind::AddrNotAvailable => None,
        _ => Some(protocol::ERROR_SERVER_ERROR),
    }
}

/// Wire invariants every response must satisfy before it is sent (design §2's
/// "encoding failure" path): a STUN header, and a `Message Length` that matches
/// the bytes about to be written.
///
/// The encoders cannot produce anything else — bodies are padded and the echoed
/// `PADDING` is clamped — so a violation means an internal bug. Answering `500`
/// (instead of writing a malformed frame) is what keeps the failure visible to
/// the client without leaking the bug.
fn response_is_encodable(response: &[u8]) -> bool {
    response.len() >= protocol::HEADER_LEN
        && usize::from(u16::from_be_bytes([response[2], response[3]])) + protocol::HEADER_LEN
            == response.len()
}

/// The `ERROR-CODE` value of a STUN error response, if it has one.
///
/// Used by the RFC 6062 data-connection path to tell "retry with credentials"
/// (`401` / `438`, which must not close the connection) from a final refusal.
fn response_error_code(response: &[u8]) -> Option<u16> {
    let message = protocol::parse(response).ok()?;
    let value = protocol::attributes(message.body)
        .find(|attribute| attribute.attr_type == protocol::ATTR_ERROR_CODE)?
        .value;
    if value.len() < 4 {
        return None;
    }
    Some(u16::from(value[2]) * 100 + u16::from(value[3]))
}

/// The fixed `500 Server Error` for `frame`, or `None` when the frame cannot be
/// parsed (no transaction id to answer to).
///
/// `code` is what `server_error_for` decided; only the fixed reason text is ever
/// used, so no `io::Error` detail ends up on the wire.
fn server_error_bytes(frame: &[u8], code: u16) -> Option<Vec<u8>> {
    let message = protocol::parse(frame).ok()?;
    Some(protocol::error_response(
        &message.transaction_id,
        protocol::message_method(message.msg_type),
        code,
        "Server Error",
    ))
}

/// Best-effort `500 Server Error` for an internal failure (design §2).
///
/// UDP-only by construction (it writes through the receiving socket); the TCP
/// path writes its 500 in-band in `serve_tcp_connection`.
///
/// The reason text is fixed and the `io::Error` only goes to the log, so the
/// response can neither leak internal detail nor grow: it is always 40 bytes
/// (20 header + 20 `ERROR-CODE`), which also means it cannot become an
/// amplifier. A failure to deliver it is logged at `debug` and otherwise
/// ignored — there is nothing left to answer on.
async fn send_server_error(
    socket: &UdpSocket,
    local: SocketAddr,
    peer: SocketAddr,
    datagram: &[u8],
    stats: &ServerStats,
    code: u16,
) {
    let Some(response) = server_error_bytes(datagram, code) else {
        return;
    };
    match socket.send_to(&response, peer).await {
        Ok(_) => stats.count_answered(Transport::Udp),
        Err(error) => {
            tracing::debug!(%local, %peer, %error, "rstun: 500 Server Error could not be sent")
        }
    }
}

/// Resolve one datagram into a response and send it.
///
/// Split from [`serve_udp`] so the serial and the `--max-inflight` (spawned)
/// shapes share one implementation — and so the permit the caller holds really
/// outlives the send.
async fn respond_to_datagram(
    socket: &UdpSocket,
    context: &ServerContext,
    software: &str,
    stats: &ServerStats,
    local: SocketAddr,
    peer: SocketAddr,
    datagram: &[u8],
) {
    // TURN 先于 STUN：`--turn` 关闭时 `handle` 不会被调用（`None`），字节与
    // 26.410.100 一致。开启后 ChannelData / TURN method 在此分流，Binding 仍走原路。
    // 联邦 alt 端口只服务 STUN Binding（不进入集群 TURN 归属/中继）。
    let turn_decision = match stats.turn() {
        Some(turn) if !context.is_federation_alt_socket(local) => {
            turn.handle(
                datagram,
                peer,
                local,
                turn::ClientTransport::Udp,
                context,
                None,
            )
            .await
        }
        _ => None,
    };
    let decision = match turn_decision {
        Some(decision) => decision,
        None => {
            if context.rfc3489_compat {
                // RFC 3489 classic compatibility is opt-in and plain-UDP only:
                // only a frame the modern parser rejects specifically with
                // `BadCookie` takes the classic branch. Everything else keeps
                // the exact default path (including its ParseError for
                // malformed frames).
                match protocol::parse(datagram) {
                    Ok(_) => decide_guarded(
                        datagram,
                        peer,
                        local,
                        Transport::Udp,
                        context,
                        software,
                        stats,
                    ),
                    Err(protocol::ParseError::BadCookie) => decide_classic(datagram, peer),
                    Err(error) => Err(error),
                }
            } else {
                decide_guarded(
                    datagram,
                    peer,
                    local,
                    Transport::Udp,
                    context,
                    software,
                    stats,
                )
            }
        }
    };
    match decision {
        Ok(Decision::Respond(response)) => {
            if !response_is_encodable(&response) {
                stats.count_dropped(Transport::Udp);
                tracing::error!(%local, %peer, "rstun: response violates STUN wire invariants");
                send_server_error(
                    socket,
                    local,
                    peer,
                    datagram,
                    stats,
                    protocol::ERROR_SERVER_ERROR,
                )
                .await;
                return;
            }
            match socket.send_to(&response, peer).await {
                Ok(_) => stats.count_answered(Transport::Udp),
                Err(error) => {
                    tracing::warn!(%local, %peer, %error, "rstun: UDP send_to failed");
                    if let Some(code) = server_error_for(&error) {
                        send_server_error(socket, local, peer, datagram, stats, code).await;
                    }
                }
            }
        }
        Ok(Decision::RespondFrom { from, to, bytes }) => {
            if !response_is_encodable(&bytes) {
                stats.count_dropped(Transport::Udp);
                tracing::error!(%local, %peer, %from, "rstun: response violates STUN wire invariants");
                send_server_error(
                    socket,
                    local,
                    peer,
                    datagram,
                    stats,
                    protocol::ERROR_SERVER_ERROR,
                )
                .await;
                return;
            }
            // `from` is the *source* address (CHANGE-REQUEST picks another
            // socket we hold); `to` is the *destination* (RESPONSE-PORT moves
            // only the port — the IP stays the one the request came from).
            if let Some(target) = context.socket_for(from) {
                match target.send_to(&bytes, to).await {
                    Ok(_) => stats.count_answered(Transport::Udp),
                    Err(error) => {
                        tracing::warn!(
                            %local,
                            %from,
                            %to,
                            %error,
                            "rstun: UDP send_to failed (RFC 5780)"
                        );
                        if let Some(code) = server_error_for(&error) {
                            send_server_error(socket, local, peer, datagram, stats, code).await;
                        }
                    }
                }
                return;
            }
            // Federated RFC 5780: `from` lives on another cluster member
            // (the successor/predecessor). Ask that member to emit the exact
            // already-built response from its socket; success counts as
            // answered here (once), failure is an explicit 500 from the entry.
            if let Some(remote_peer) = context
                .federation()
                .and_then(|plan| plan.remote_owner(from))
                .map(str::to_string)
            {
                let cluster = stats.turn().and_then(|turn| turn.cluster()).cloned();
                let member = cluster
                    .as_ref()
                    .and_then(|cluster| cluster.member_by_id(&remote_peer));
                let emitted = match (cluster.as_ref(), member) {
                    (Some(cluster), Some(member)) => {
                        cluster.emit_binding(&member, from, to, &bytes).await
                    }
                    _ => Err("cluster peer is not configured".to_string()),
                };
                match emitted {
                    Ok(()) => stats.count_answered(Transport::Udp),
                    Err(reason) => {
                        tracing::warn!(
                            cluster = "emit",
                            peer_instance = %remote_peer,
                            client = %to,
                            target = %from,
                            %local,
                            %peer,
                            error = %reason,
                            "rstun: RFC 5780 federation emission failed, answering 500 Server Error"
                        );
                        send_server_error(
                            socket,
                            local,
                            peer,
                            datagram,
                            stats,
                            protocol::ERROR_SERVER_ERROR,
                        )
                        .await;
                    }
                }
                return;
            }
            // Internal invariant violation: the plan only ever names sockets
            // this process bound, so this is a bug, not a client error.
            // Answer 500 (best effort) rather than leave the client waiting.
            stats.count_dropped(Transport::Udp);
            tracing::error!(
                %local,
                %peer,
                %from,
                "rstun: no socket bound for the requested response address"
            );
            send_server_error(
                socket,
                local,
                peer,
                datagram,
                stats,
                protocol::ERROR_SERVER_ERROR,
            )
            .await;
        }
        Ok(Decision::Ignore(reason)) => {
            stats.count_ignored(Transport::Udp);
            tracing::debug!(%local, %peer, reason, "rstun: ignored message")
        }
        // A data connection only exists on a TCP/TLS TURN connection; a
        // datagram never reaches `ConnectionBind`.
        Ok(Decision::Bind { .. }) | Ok(Decision::BoundRemote { .. }) => {
            stats.count_error(Transport::Udp);
            tracing::error!(%local, %peer, "rstun: ConnectionBind on a datagram transport");
        }
        Err(error) => {
            stats.count_error(Transport::Udp);
            tracing::debug!(%local, %peer, %error, "rstun: dropped malformed datagram")
        }
    }
}

/// Accept STUN-over-TCP connections until draining starts (or the task is
/// aborted by the shutdown timeout).
async fn serve_tcp(
    listener: TcpListener,
    context: Arc<ServerContext>,
    software: Arc<str>,
    stats: Arc<ServerStats>,
) -> std::io::Result<()> {
    let local = listener.local_addr()?;
    tracing::info!(%local, "rstun: TCP listener ready");
    let mut drain = stats.subscribe_drain();
    if stats.is_draining() {
        return Ok(());
    }
    loop {
        let accepted = tokio::select! {
            biased;
            // SIGTERM: stop accepting; established connections keep draining.
            _ = drain.changed() => break,
            accepted = listener.accept() => accepted,
        };
        let (stream, peer) = match accepted {
            Ok(accepted) => accepted,
            Err(error) => {
                stats.count_socket_error(Transport::Tcp);
                tracing::warn!(%local, %error, "rstun: TCP accept failed");
                tokio::time::sleep(RECV_ERROR_BACKOFF).await;
                continue;
            }
        };
        // 抗滥用（连接级）：在途上限按**连接**计数 —— 空闲连接也占 fd 与一个任务，
        // 只按请求计数挡不住「握手后不说话」的洪水。请求级限速见下方。
        let permit = match context.acquire_inflight() {
            None => None,
            Some(Ok(permit)) => Some(permit),
            Some(Err(refusal)) => {
                stats.count_dropped(Transport::Tcp);
                tracing::debug!(
                    %local,
                    %peer,
                    reason = refusal.reason(),
                    counter = refusal.counter(),
                    "rstun: TCP connection refused by abuse guard"
                );
                drop(stream);
                continue;
            }
        };
        let software = software.clone();
        let stats = stats.clone();
        let context = context.clone();
        // A connection counts as in-flight work: it holds an fd and may be
        // mid-answer when SIGTERM arrives. Counted before the spawn so the
        // shutdown path cannot miss it.
        let in_flight = stats.enter();
        tokio::spawn(async move {
            if let Err(error) =
                serve_tcp_connection(stream, peer, context, &software, &stats, permit).await
            {
                tracing::debug!(%local, %peer, %error, "rstun: TCP connection closed")
            }
            drop(in_flight);
        });
    }
    tracing::info!(%local, "rstun: TCP listener stopped (draining)");
    Ok(())
}

/// One TCP connection; RFC 5389 §7.2.2 frames messages by the header length.
async fn serve_tcp_connection(
    stream: TcpStream,
    peer: SocketAddr,
    context: Arc<ServerContext>,
    software: &str,
    stats: &ServerStats,
    // Held for the whole connection: releasing it is what frees the slot.
    _inflight: Option<limit::Permit>,
) -> std::io::Result<()> {
    // TURN over TCP is a distinct framing (ChannelData first byte), so it gets
    // its own loop. Without `--turn` this is the unchanged pre-TURN path.
    if let Some(turn) = stats.turn().cloned() {
        return serve_tcp_turn(stream, peer, context, turn, software, stats, _inflight).await;
    }
    let local = stream.local_addr()?;
    serve_stun_stream(stream, peer, local, context, software, stats, _inflight).await
}

/// STUN-only stream loop (plain TCP without `--turn`, and standalone STUN over
/// TLS): RFC 5389 §7.2.2 / RFC 8489 §7.2.2 framing by the header length.
///
/// Shared by both listeners so the plain-TCP byte path and the TLS path cannot
/// drift. TURN methods are never dispatched here: without a TURN dispatcher a
/// TURN request is just an unsupported method on the Binding decision path.
async fn serve_stun_stream<S>(
    mut stream: S,
    peer: SocketAddr,
    local: SocketAddr,
    context: Arc<ServerContext>,
    software: &str,
    stats: &ServerStats,
    // Held for the whole connection: releasing it is what frees the slot.
    _inflight: Option<limit::Permit>,
) -> std::io::Result<()>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let mut drain = stats.subscribe_drain();
    if stats.is_draining() {
        return Ok(());
    }
    loop {
        let mut header = [0_u8; protocol::HEADER_LEN];
        // Draining stops *reading new frames*; the frame in hand is finished
        // below. `read_exact_with_timeout` is cancel-safe enough here: we are
        // closing the connection, so a half-read frame is discarded.
        let header_read = tokio::select! {
            biased;
            _ = drain.changed() => return Ok(()),
            read = read_exact_with_timeout(&mut stream, &mut header) => read,
        };
        if !header_read? {
            // 对端正常关闭。
            return Ok(());
        }
        let frame_len = match protocol::peek_frame_len(&header) {
            Ok(frame_len) => frame_len,
            Err(error) => {
                // Header gives us no frame boundary any more: the stream is unusable.
                stats.count_error(Transport::Tcp);
                tracing::debug!(%peer, %error, "rstun: malformed TCP STUN header");
                return Ok(());
            }
        };
        stats.count_received(Transport::Tcp);

        let mut frame = vec![0_u8; frame_len];
        frame[..protocol::HEADER_LEN].copy_from_slice(&header);
        if !read_exact_with_timeout(&mut stream, &mut frame[protocol::HEADER_LEN..]).await? {
            stats.count_error(Transport::Tcp);
            tracing::debug!(%peer, "rstun: truncated TCP STUN message");
            return Ok(());
        }

        // 抗滥用准入（请求级）：TCP 没有「丢一个 datagram」这回事，超限就直接关连接
        // —— 与「不放大 / 不回 486」的设计一致（design §3）。在途槽位由连接持有，
        // 这里只查名单与速率桶。
        if let Some(Err(refusal)) = context.check_rates(peer) {
            stats.count_dropped(Transport::Tcp);
            tracing::debug!(
                %peer,
                reason = refusal.reason(),
                counter = refusal.counter(),
                "rstun: TCP request refused by abuse guard, closing connection"
            );
            return Ok(());
        }

        // One frame in hand is the unit of work the drain waits for.
        let in_flight = stats.enter();
        match decide_guarded(
            &frame,
            peer,
            local,
            Transport::Tcp,
            &context,
            software,
            stats,
        ) {
            Ok(Decision::Respond(response)) => {
                if !response_is_encodable(&response) {
                    // Same internal-invariant path as UDP: answer 500 in-band
                    // instead of writing a malformed frame.
                    stats.count_error(Transport::Tcp);
                    tracing::error!(%peer, "rstun: response violates STUN wire invariants");
                    if let Some(error) = server_error_bytes(&frame, protocol::ERROR_SERVER_ERROR) {
                        stream.write_all(&error).await?;
                        stats.count_answered(Transport::Tcp);
                    }
                    drop(in_flight);
                    continue;
                }
                stream.write_all(&response).await?;
                stats.count_answered(Transport::Tcp);
            }
            Ok(Decision::RespondFrom { from, to, bytes }) => {
                // Cannot happen: `decide` never asks for another socket or
                // destination over TCP (CHANGE-REQUEST and RESPONSE-PORT are
                // UDP-only). Answer in-band rather than drop, so a future
                // regression shows up as a normal response, not dead air.
                tracing::warn!(
                    %peer,
                    %from,
                    %to,
                    "rstun: CHANGE-REQUEST / RESPONSE-PORT are UDP-only, answering on the same connection"
                );
                if !response_is_encodable(&bytes) {
                    stats.count_error(Transport::Tcp);
                    tracing::error!(%peer, "rstun: response violates STUN wire invariants");
                    if let Some(error) = server_error_bytes(&frame, protocol::ERROR_SERVER_ERROR) {
                        stream.write_all(&error).await?;
                        stats.count_answered(Transport::Tcp);
                    }
                    drop(in_flight);
                    continue;
                }
                stream.write_all(&bytes).await?;
                stats.count_answered(Transport::Tcp);
            }
            Ok(Decision::Ignore(reason)) => {
                stats.count_ignored(Transport::Tcp);
                tracing::debug!(%peer, reason, "rstun: ignored message")
            }
            // Not reachable without `--turn` (this is the STUN-only loop).
            Ok(Decision::Bind { .. }) | Ok(Decision::BoundRemote { .. }) => {
                stats.count_error(Transport::Tcp);
                tracing::error!(%peer, "rstun: ConnectionBind without TURN");
            }
            Err(error) => {
                stats.count_error(Transport::Tcp);
                tracing::debug!(%peer, %error, "rstun: malformed TCP STUN message");
                return Ok(());
            }
        }
        drop(in_flight);
    }
}

/// Read exactly `buffer.len()` bytes; `false` means the peer closed cleanly.
async fn read_exact_with_timeout<R>(stream: &mut R, buffer: &mut [u8]) -> std::io::Result<bool>
where
    R: tokio::io::AsyncRead + Unpin + ?Sized,
{
    match tokio::time::timeout(TCP_READ_TIMEOUT, stream.read_exact(buffer)).await {
        Ok(Ok(_)) => Ok(true),
        Ok(Err(error)) if error.kind() == std::io::ErrorKind::UnexpectedEof => Ok(false),
        Ok(Err(error)) => Err(error),
        Err(elapsed) => Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!("STUN frame read timed out after {elapsed}"),
        )),
    }
}

/// One TURN-capable TCP connection: STUN frames and `ChannelData` share the
/// stream, distinguished by the first byte (RFC 8656 §12.5).
///
/// Only reached with `--turn`; the connection's writer lives in one task so a
/// relay reader can push `Data`/`ChannelData` without borrowing the request
/// loop. Closing the connection releases its allocations immediately instead of
/// leaving relay sockets bound until the TTL.
async fn serve_tcp_turn(
    stream: TcpStream,
    peer: SocketAddr,
    context: Arc<ServerContext>,
    turn: Arc<turn::Turn>,
    software: &str,
    stats: &ServerStats,
    _inflight: Option<limit::Permit>,
) -> std::io::Result<()> {
    let local = stream.local_addr()?;
    serve_turn_stream(
        stream,
        peer,
        local,
        turn::ClientTransport::Tcp,
        context,
        turn,
        software,
        stats,
        _inflight,
    )
    .await
}

/// Register one stream/DTLS connection on the cluster, returning its session
/// (0 when the cluster is off).
fn register_session(turn: &turn::Turn, writer: &tokio::sync::mpsc::Sender<Vec<u8>>) -> u32 {
    turn.cluster()
        .map(|cluster| cluster.register_session(writer.clone()))
        .unwrap_or(0)
}

fn unregister_session(turn: &turn::Turn, session: u32) {
    if session != 0
        && let Some(cluster) = turn.cluster()
    {
        cluster.unregister_session(session);
    }
}

/// After a clustered `ConnectionBind`: relay raw bytes between the client
/// connection and the owner. The owner wraps the other end into the pending
/// peer data connection's `DataConnection` (multi-instance M3).
#[allow(clippy::too_many_arguments)]
async fn raw_relay_loop<R>(
    mut reader: R,
    sender: tokio::sync::mpsc::Sender<Vec<u8>>,
    writer_task: tokio::task::JoinHandle<()>,
    mut close: tokio::sync::watch::Receiver<u8>,
    cluster: Arc<cluster::Cluster>,
    owner: cluster::Member,
    session: u32,
    mut drain: tokio::sync::watch::Receiver<bool>,
) where
    R: tokio::io::AsyncRead + Unpin,
{
    let mut chunk = vec![0_u8; 16384];
    let mut client_open = true;
    let mut server_open = true;
    let mut sender = Some(sender);
    // The close may have been recorded before this loop subscribed (the owner
    // can send RAW_CLOSED right after BOUND); `watch` only signals *changes*.
    match *close.borrow() {
        cluster::RAW_CLOSE_PEER_TO_CLIENT => {
            server_open = false;
            drop(sender.take());
        }
        cluster::RAW_CLOSE_ABORT => {
            cluster.raw_closed(&owner, session, cluster::RAW_CLOSE_ABORT);
            client_open = false;
            server_open = false;
        }
        _ => {}
    }
    loop {
        if !client_open && !server_open {
            break;
        }
        tokio::select! {
            biased;
            _ = drain.changed() => {
                cluster.raw_closed(&owner, session, cluster::RAW_CLOSE_ABORT);
                break;
            }
            changed = close.changed(), if server_open => {
                if changed.is_err() {
                    server_open = false;
                } else {
                    match *close.borrow() {
                        cluster::RAW_CLOSE_PEER_TO_CLIENT => {
                            // The peer finished writing: shut the client's
                            // write half, keep reading its bytes.
                            server_open = false;
                            cluster.unregister_session(session);
                            drop(sender.take());
                        }
                        cluster::RAW_CLOSE_ABORT => {
                            cluster.raw_closed(&owner, session, cluster::RAW_CLOSE_ABORT);
                            break;
                        }
                        _ => {}
                    }
                }
            }
            read = reader.read(&mut chunk), if client_open => {
                match read {
                    Ok(0) => {
                        client_open = false;
                        cluster.raw_closed(&owner, session, cluster::RAW_CLOSE_CLIENT_TO_PEER);
                    }
                    Ok(length) => {
                        if !cluster.send_raw(&owner, session, &chunk[..length]).await {
                            break;
                        }
                    }
                    Err(_) => {
                        cluster.raw_closed(&owner, session, cluster::RAW_CLOSE_ABORT);
                        break;
                    }
                }
            }
        }
    }
    drop(sender);
    let _ = tokio::time::timeout(std::time::Duration::from_secs(1), writer_task).await;
    cluster.unregister_session(session);
}

/// How a TURN-over-stream loop ended.
enum StreamOutcome {
    /// Control connection finished (EOF, drain, malformed frame, error): the
    /// caller releases the allocation and aborts the writer.
    ControlClosed,
    /// `ConnectionBind` succeeded: answer first, then hand the stream over as
    /// the client data connection `id` (RFC 6062 §5.4).
    Bound { response: Vec<u8>, id: u32 },
    /// `ConnectionBind` succeeded on the owner instance: answer, then relay raw
    /// bytes to `owner` over the cluster (multi-instance M3).
    BoundRemote { response: Vec<u8>, owner: String },
    /// A `ConnectionBind` was refused: flush the error response, then close
    /// (coturn closes so hard the client only sees a RST; answering the `400`
    /// is strictly better and is an explicit, documented difference).
    RejectAfterResponse,
}

/// One TURN-capable connection over **any byte stream**: plain TCP or TLS
/// (`turns:`, design §3.2/§4). The framing is identical, so the only thing the
/// caller chooses is the 5-tuple's client transport.
#[allow(clippy::too_many_arguments)]
async fn serve_turn_stream<S>(
    stream: S,
    peer: SocketAddr,
    local: SocketAddr,
    transport: turn::ClientTransport,
    context: Arc<ServerContext>,
    turn: Arc<turn::Turn>,
    software: &str,
    stats: &ServerStats,
    inflight: Option<limit::Permit>,
) -> std::io::Result<()>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + 'static,
{
    let mut drain = stats.subscribe_drain();
    if stats.is_draining() {
        return Ok(());
    }
    let (mut reader, mut writer) = tokio::io::split(stream);
    // Bounded on purpose (see `turn::TCP_SINK_CAPACITY`): an authenticated
    // client that stops reading must not grow an unbounded server-side queue.
    let (sender, mut receiver) = tokio::sync::mpsc::channel::<Vec<u8>>(turn::TCP_SINK_CAPACITY);
    let writer_task = tokio::spawn(async move {
        while let Some(bytes) = receiver.recv().await {
            if writer.write_all(&bytes).await.is_err() {
                break;
            }
        }
        let _ = writer.shutdown().await;
    });
    // Register before the first request so an owner's PUSH_CLIENT can find
    // this connection's queue (multi-instance M2).
    let session = register_session(&turn, &sender);
    let outcome = match stream_turn_loop(
        &mut reader,
        peer,
        local,
        transport,
        &context,
        &turn,
        software,
        stats,
        &sender,
        &mut drain,
        session,
    )
    .await
    {
        Ok(outcome) => outcome,
        Err(error) => {
            // Same cleanup as a closed control connection: without the writer
            // task the allocation could only leak its relay socket until TTL.
            turn.release_connection(peer, local, transport, session);
            unregister_session(&turn, session);
            drop(sender);
            writer_task.abort();
            return Err(error);
        }
    };
    match outcome {
        StreamOutcome::ControlClosed => {
            turn.release_connection(peer, local, transport, session);
            unregister_session(&turn, session);
            drop(sender);
            writer_task.abort();
            Ok(())
        }
        StreamOutcome::RejectAfterResponse => {
            // Flush the queued 400 before closing: dropping the last sender
            // ends the writer task after it has written everything.
            turn.release_connection(peer, local, transport, session);
            unregister_session(&turn, session);
            drop(sender);
            let _ = tokio::time::timeout(std::time::Duration::from_secs(1), writer_task).await;
            Ok(())
        }
        StreamOutcome::BoundRemote { response, owner } => {
            // The cluster dispatcher already queued the bind response on this
            // connection (before any RAW_RELAY), so `response` is empty here.
            if !response.is_empty() && sender.try_send(response).is_err() {
                unregister_session(&turn, session);
                return Ok(());
            }
            stats.count_answered(Transport::Tcp);
            let Some(cluster) = turn.cluster().cloned() else {
                unregister_session(&turn, session);
                return Ok(());
            };
            let Some(owner) = cluster.member_by_id(&owner) else {
                unregister_session(&turn, session);
                return Ok(());
            };
            let Some(close) = cluster.session_close(session) else {
                unregister_session(&turn, session);
                return Ok(());
            };
            raw_relay_loop(
                reader,
                sender,
                writer_task,
                close,
                cluster,
                owner,
                session,
                drain,
            )
            .await;
            Ok(())
        }
        StreamOutcome::Bound { response, id } => {
            // This connection becomes the raw data connection: it has no
            // allocation of its own, so its entry-side session ends here.
            unregister_session(&turn, session);
            // The bind response is queued first, so it precedes any buffered
            // peer bytes in the same FIFO writer queue.
            if sender.try_send(response).is_err() {
                // The queue is unusable (it cannot be full on a fresh data
                // connection). Drop the pending hand-over so the peer task
                // tears both halves down instead of staying "bound" with a
                // client half nobody will ever write to.
                drop(turn.take_bind(id));
                return Ok(());
            }
            stats.count_answered(Transport::Tcp);
            let data = turn::DataConnection {
                reader: Box::new(reader),
                sender,
                writer_task,
                // A data connection is an accepted TCP connection: it keeps
                // holding its `--max-inflight` slot for its whole life.
                _permit: inflight,
                abort: None,
            };
            match turn.take_bind(id) {
                Some(bind) => {
                    // If the peer task is already gone the send fails and both
                    // halves are dropped, which closes the connection.
                    let _ = bind.send(data);
                }
                None => {
                    tracing::debug!(id, "rstun: TURN data connection vanished before bind");
                }
            }
            Ok(())
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn stream_turn_loop<R>(
    reader: &mut R,
    peer: SocketAddr,
    local: SocketAddr,
    transport: turn::ClientTransport,
    context: &ServerContext,
    turn: &turn::Turn,
    software: &str,
    stats: &ServerStats,
    sender: &tokio::sync::mpsc::Sender<Vec<u8>>,
    drain: &mut tokio::sync::watch::Receiver<bool>,
    session: u32,
) -> std::io::Result<StreamOutcome>
where
    R: tokio::io::AsyncRead + Unpin + ?Sized,
{
    loop {
        let mut prefix = [0_u8; 4];
        let read = tokio::select! {
            biased;
            _ = drain.changed() => return Ok(StreamOutcome::ControlClosed),
            read = read_exact_with_timeout(reader, &mut prefix) => read,
        };
        if !read? {
            return Ok(StreamOutcome::ControlClosed);
        }
        stats.count_received(Transport::Tcp);

        // ChannelData: 4-byte header + payload + 4-byte padding (§12.5).
        if turn::is_channel_data_prefix(prefix[0]) {
            let channel = u16::from_be_bytes([prefix[0], prefix[1]]);
            let length = usize::from(u16::from_be_bytes([prefix[2], prefix[3]]));
            let mut data = vec![0_u8; length];
            if !read_exact_with_timeout(reader, &mut data).await? {
                stats.count_error(Transport::Tcp);
                return Ok(StreamOutcome::ControlClosed);
            }
            let padding = (4 - length % 4) % 4;
            if padding > 0 {
                let mut skip = [0_u8; 3];
                if !read_exact_with_timeout(reader, &mut skip[..padding]).await? {
                    stats.count_error(Transport::Tcp);
                    return Ok(StreamOutcome::ControlClosed);
                }
            }
            turn.handle_channel_data(channel, &data, peer, local, transport, context, session)
                .await;
            stats.count_ignored(Transport::Tcp);
            continue;
        }

        let mut header = [0_u8; protocol::HEADER_LEN];
        header[..4].copy_from_slice(&prefix);
        if !read_exact_with_timeout(reader, &mut header[4..]).await? {
            stats.count_error(Transport::Tcp);
            return Ok(StreamOutcome::ControlClosed);
        }
        let frame_len = match protocol::peek_frame_len(&header) {
            Ok(frame_len) => frame_len,
            Err(error) => {
                stats.count_error(Transport::Tcp);
                tracing::debug!(%peer, %error, "rstun: malformed TCP STUN header");
                return Ok(StreamOutcome::ControlClosed);
            }
        };
        let mut frame = vec![0_u8; frame_len];
        frame[..protocol::HEADER_LEN].copy_from_slice(&header);
        if !read_exact_with_timeout(reader, &mut frame[protocol::HEADER_LEN..]).await? {
            stats.count_error(Transport::Tcp);
            tracing::debug!(%peer, "rstun: truncated TCP STUN message");
            return Ok(StreamOutcome::ControlClosed);
        }
        if let Some(Err(refusal)) = context.check_rates(peer) {
            stats.count_dropped(Transport::Tcp);
            tracing::debug!(
                %peer,
                reason = refusal.reason(),
                counter = refusal.counter(),
                "rstun: TCP request refused by abuse guard, closing connection"
            );
            return Ok(StreamOutcome::ControlClosed);
        }
        // Only with `--turn-tcp-relay` is a refused `ConnectionBind` a reason to
        // close; with the switch off the frame keeps the old "400, stay open"
        // behaviour of a server that does not implement the method.
        let connection_bind = turn.config().tcp_relay
            && protocol::parse(&frame).is_ok_and(|message| {
                protocol::message_method(message.msg_type) == turn::CONNECTION_BIND_METHOD
            });

        let in_flight = stats.enter();
        let decision = match turn
            .handle_stream(
                &frame,
                peer,
                local,
                transport,
                context,
                Some(sender),
                session,
            )
            .await
        {
            Some(decision) => decision,
            None => decide_guarded(
                &frame,
                peer,
                local,
                Transport::Tcp,
                context,
                software,
                stats,
            ),
        };
        match decision {
            Ok(Decision::Bind { response, id }) => {
                if !response_is_encodable(&response) {
                    stats.count_error(Transport::Tcp);
                    tracing::error!(%peer, "rstun: response violates STUN wire invariants");
                    return Ok(StreamOutcome::ControlClosed);
                }
                return Ok(StreamOutcome::Bound { response, id });
            }
            Ok(Decision::BoundRemote { response, owner }) => {
                // Empty means the dispatcher already queued the bind response
                // on this connection (before any RAW_RELAY).
                if !response.is_empty() && !response_is_encodable(&response) {
                    stats.count_error(Transport::Tcp);
                    tracing::error!(%peer, "rstun: response violates STUN wire invariants");
                    return Ok(StreamOutcome::ControlClosed);
                }
                return Ok(StreamOutcome::BoundRemote { response, owner });
            }
            Ok(Decision::Respond(response)) => {
                // Keep the ordinary long-term challenge dance alive: an
                // unsigned first attempt gets 401/438 and is retried with
                // credentials. Any other refusal ends the connection (coturn
                // closes it too, just without letting the client read the 400).
                let retryable =
                    connection_bind && matches!(response_error_code(&response), Some(401 | 438));
                if !response_is_encodable(&response) {
                    stats.count_error(Transport::Tcp);
                    tracing::error!(%peer, "rstun: response violates STUN wire invariants");
                    if let Some(error) = server_error_bytes(&frame, protocol::ERROR_SERVER_ERROR) {
                        let _ = sender.try_send(error);
                        stats.count_answered(Transport::Tcp);
                    }
                } else if sender.try_send(response).is_err() {
                    // Queue full or writer gone: the connection is backed up
                    // beyond recovery, close it instead of buffering forever.
                    return Ok(StreamOutcome::ControlClosed);
                } else {
                    stats.count_answered(Transport::Tcp);
                }
                if connection_bind && !retryable {
                    return Ok(StreamOutcome::RejectAfterResponse);
                }
            }
            Ok(Decision::RespondFrom { bytes, .. }) => {
                // Not produced for TURN; the STUN path cannot reach here over
                // TCP either (CHANGE-REQUEST/RESPONSE-PORT are UDP-only).
                if sender.try_send(bytes).is_err() {
                    return Ok(StreamOutcome::ControlClosed);
                }
                stats.count_answered(Transport::Tcp);
            }
            Ok(Decision::Ignore(reason)) => {
                stats.count_ignored(Transport::Tcp);
                tracing::debug!(%peer, reason, "rstun: ignored message");
            }
            Err(error) => {
                stats.count_error(Transport::Tcp);
                tracing::debug!(%peer, %error, "rstun: malformed TCP STUN message");
                return Ok(StreamOutcome::ControlClosed);
            }
        }
        drop(in_flight);
    }
}

// ---------------------------------------------------------------------------
// TURN over TLS / DTLS (T2; behind the `tls` / `dtls` features)
// ---------------------------------------------------------------------------
//
// `default = []`: the lean build has none of the code below, none of the four
// crates and none of their transitive dependencies. `--features full` (or
// `tls` / `dtls`) compiles it in; the flags themselves are defined either way
// so `--help` never changes with the build.

/// One TLS/DTLS handshake budget. Without a bound a silent peer could hold a
/// connection slot (and, for DTLS, a session in the listener's table) forever.
/// TLS: rustls has no handshake deadline of its own; DTLS: `DTLSConn::new` is
/// wrapped in this timeout inside a per-client task, so a stuck handshake can
/// never block `accept()`.
#[cfg(feature = "tls")]
const SECURE_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

/// RFC 7443 ALPN protocol identifiers. TURN usage over (D)TLS and STUN NAT
/// discovery usage over (D)TLS, respectively. `webrtc-dtls 0.12` has no ALPN
/// API, so DTLS listeners stay dedicated ports and do not negotiate ALPN.
#[cfg(feature = "tls")]
const ALPN_TURN: &[u8] = b"stun.turn";
#[cfg(feature = "tls")]
const ALPN_STUN: &[u8] = b"stun.nat-discovery";

/// One complete set of server-side TLS + DTLS material.
///
/// Replaced **whole** on a reload (design §2 / D2): a single `Arc` swap means a
/// new TLS/DTLS connection can never observe a mix of two certificate
/// generations. Established sessions keep the copy they handshook with —
/// neither TLS 1.3/1.2 nor `webrtc-dtls` renegotiates certificates.
///
/// The same certificate/key builds two rustls configurations, one per ALPN
/// role (`stun.turn` for TURN TLS, `stun.nat-discovery` for standalone STUN
/// TLS): a client that offers ALPN only ever negotiates the role of the
/// listener it connected to, while a client that offers no ALPN still
/// handshakes (rustls leaves the protocol unset).
///
/// `dtls` is `Some` only when the `dtls` feature is on **and** a TURN or STUN
/// DTLS listen address was given. The DTLS side has stricter rules (PKCS#8,
/// ECDSA P-256/Ed25519) than TLS, so validating it unconditionally would
/// refuse a perfectly good TLS-only deployment that happens to use an RSA
/// certificate — which is the normal Let's Encrypt shape.
#[cfg(feature = "tls")]
struct SharedMaterial {
    tls_turn: Arc<tokio_rustls::rustls::ServerConfig>,
    tls_stun: Arc<tokio_rustls::rustls::ServerConfig>,
    #[cfg(feature = "dtls")]
    dtls: Option<webrtc_dtls::config::Config>,
}

/// The live material every secure listener reads from.
///
/// Read-locked once per accepted connection for a cheap `Arc` clone; written
/// once per successful reload. The write never holds the lock across file I/O:
/// the new material is parsed and validated first, then swapped in.
#[cfg(feature = "tls")]
type MaterialSlot = Arc<std::sync::RwLock<Arc<SharedMaterial>>>;

/// What a successful [`load_secure_material`] produced.
#[cfg(feature = "tls")]
struct LoadedMaterial {
    material: Arc<SharedMaterial>,
    /// The leaf certificate's `notAfter` (present unless X.509 parsing, which
    /// the same DER already survived through rustls, somehow fails).
    not_after: Option<i64>,
}

/// Everything a running secure deployment needs to reload its own material:
/// the live slot, the (unchangeable) source paths, whether DTLS material is
/// required, how often to poll for a rewrite (`None` = `--tls-cert-poll 0`,
/// SIGHUP only), and where to count.
#[cfg(feature = "tls")]
#[derive(Clone)]
struct SecureSetup {
    slot: MaterialSlot,
    cert: PathBuf,
    key: PathBuf,
    needs_dtls: bool,
    poll: Option<Duration>,
    stats: Arc<SecureStats>,
}

/// One cheap, poison-tolerant read of the live material.
#[cfg(feature = "tls")]
fn current_material(slot: &MaterialSlot) -> Arc<SharedMaterial> {
    let guard = slot.read().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.clone()
}

/// Load `--tls-cert` / `--tls-key` into the stacks this start actually serves.
///
/// `needs_dtls` must be `true` only when a TURN or STUN DTLS listen address was
/// given: the DTLS side has two extra constraints that `webrtc-dtls` enforces
/// (the private key must be unencrypted **PKCS#8**, and its algorithm must be
/// ECDSA P-256 or Ed25519), and applying them to a TLS-only start would reject
/// every RSA certificate for nothing.
#[cfg(feature = "tls")]
fn load_secure_material(
    cert_path: &std::path::Path,
    key_path: &std::path::Path,
    needs_dtls: bool,
) -> Result<LoadedMaterial, String> {
    // A `tls`-only build has no DTLS path at all; `validate_secure_listeners`
    // already refused the DTLS flags there, so they are not consulted.
    #[cfg(not(feature = "dtls"))]
    let _ = needs_dtls;

    let cert_pem = std::fs::read(cert_path)
        .map_err(|error| format!("cannot read --tls-cert {}: {error}", cert_path.display()))?;
    let certs: Vec<tokio_rustls::rustls::pki_types::CertificateDer<'static>> =
        rustls_pemfile::certs(&mut &cert_pem[..])
            .collect::<Result<_, _>>()
            .map_err(|error| {
                format!(
                    "--tls-cert {} is not valid PEM: {error}",
                    cert_path.display()
                )
            })?;
    if certs.is_empty() {
        return Err(format!(
            "--tls-cert {} contains no CERTIFICATE block",
            cert_path.display()
        ));
    }

    let key_pem = std::fs::read(key_path)
        .map_err(|error| format!("cannot read --tls-key {}: {error}", key_path.display()))?;
    let key = rustls_pemfile::private_key(&mut &key_pem[..])
        .map_err(|error| format!("--tls-key {} is not valid PEM: {error}", key_path.display()))?
        .ok_or_else(|| {
            format!(
                "--tls-key {} contains no private key block",
                key_path.display()
            )
        })?;

    let build_tls_config = |alpn: &[u8]| -> Result<tokio_rustls::rustls::ServerConfig, String> {
        let mut config = tokio_rustls::rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(certs.clone(), key.clone_key())
            .map_err(|error| {
                format!(
                    "--tls-cert {} / --tls-key {} do not form a usable pair: {error}",
                    cert_path.display(),
                    key_path.display()
                )
            })?;
        config.alpn_protocols = vec![alpn.to_vec()];
        Ok(config)
    };
    let tls_turn_config = build_tls_config(ALPN_TURN)?;
    let tls_stun_config = build_tls_config(ALPN_STUN)?;

    // DTLS needs the private key as PKCS#8 DER and only signs with ECDSA P-256
    // or Ed25519. Both are `webrtc-dtls` limits, so they are checked here —
    // at startup, where the operator can fix them (design §9). Skipped entirely
    // when no DTLS listener was requested: TLS itself accepts RSA.
    #[cfg(feature = "dtls")]
    let dtls = if !needs_dtls {
        None
    } else {
        use tokio_rustls::rustls::pki_types::PrivateKeyDer;

        let pkcs8 = match &key {
            PrivateKeyDer::Pkcs8(pkcs8) => pkcs8.secret_pkcs8_der().to_vec(),
            _ => {
                return Err(format!(
                    "--tls-key {} must be an unencrypted PKCS#8 private key \
                     (openssl genpkey -algorithm EC ...): the DTLS stack cannot read \
                     PKCS#1/SEC1 keys",
                    key_path.display()
                ));
            }
        };
        let certificate = webrtc_dtls::crypto::Certificate::from_pem(&dtls_pem(&pkcs8, &certs))
            .map_err(|error| {
                format!(
                    "--tls-cert {} / --tls-key {} are not usable for DTLS: {error} \
                     (DTLS needs an ECDSA P-256 or Ed25519 key)",
                    cert_path.display(),
                    key_path.display()
                )
            })?;
        // `webrtc-dtls` validates the key algorithm when a *client* arrives, not
        // when the listener is built: an RSA key would look like "DTLS never
        // connects". Refuse the start instead (design §9: no silent degradation).
        match certificate.private_key.kind {
            webrtc_dtls::crypto::CryptoPrivateKeyKind::Ecdsa256(_)
            | webrtc_dtls::crypto::CryptoPrivateKeyKind::Ed25519(_) => {}
            _ => {
                return Err(format!(
                    "--tls-key {} cannot be used for DTLS: webrtc-dtls signs with ECDSA P-256 \
                     or Ed25519 only (TLS itself accepts this key, DTLS does not)",
                    key_path.display()
                ));
            }
        }
        Some(webrtc_dtls::config::Config {
            certificates: vec![certificate],
            ..Default::default()
        })
    };

    // The leaf's validity, for `rstun_turn_tls_cert_expires_seconds` /
    // `rstun_stun_tls_cert_expires_seconds`. rustls does not expose it, and
    // re-parsing here is the only way to keep the gauge without a second
    // validation path: this is read-only, the DER has already passed
    // `with_single_cert` above.
    let not_after = certificate_not_after(certs[0].as_ref());

    Ok(LoadedMaterial {
        material: Arc::new(SharedMaterial {
            tls_turn: Arc::new(tls_turn_config),
            tls_stun: Arc::new(tls_stun_config),
            #[cfg(feature = "dtls")]
            dtls,
        }),
        not_after,
    })
}

/// The leaf certificate's `notAfter` as Unix seconds.
///
/// Only the validity is read: no chain building, no signature check — the same
/// DER was just accepted by `with_single_cert`, so this can only fail on a
/// parser/rustls disagreement (reported as `None` → gauge `-1`).
#[cfg(feature = "tls")]
fn certificate_not_after(der: &[u8]) -> Option<i64> {
    use x509_parser::prelude::FromDer as _;
    let (_, certificate) = x509_parser::certificate::X509Certificate::from_der(der).ok()?;
    Some(certificate.validity().not_after.timestamp())
}

/// Default interval of the certificate-file poll (design §5).
///
/// SIGHUP is the immediate path; polling is what makes rotation work on
/// Windows (no `SIGHUP`) and in deployments that would rather not signal.
/// `--tls-cert-poll 0` turns the timer off; a positive value replaces this.
const CERT_POLL_INTERVAL: Duration = Duration::from_secs(30);

/// The interval `--tls-cert-poll` asks for, validated against what this start
/// actually serves.
///
/// `Ok(None)` means "no polling task at all: SIGHUP only" — a deployment that
/// rotates by signalling writes cert and key one file at a time, and a poll
/// landing in that window would log a rotation failure nobody asked for.
///
/// `has_sighup` is a parameter rather than a `cfg!(unix)` read inside, so the
/// Windows rule is testable on every platform: polling is the **only** trigger
/// there, so disabling it would freeze the certificate until the next restart.
fn cert_poll_interval(
    requested: Option<u64>,
    has_secure_listener: bool,
    has_sighup: bool,
) -> Result<Option<Duration>, String> {
    let Some(seconds) = requested else {
        return Ok(Some(CERT_POLL_INTERVAL));
    };
    if !has_secure_listener {
        return Err(
            "--tls-cert-poll needs a secure listener: --turn-tls-listen / --turn-dtls-listen / \
             --stun-tls-listen / --stun-dtls-listen: without a secure listener there is nothing \
             to rotate"
                .to_string(),
        );
    }
    if seconds == 0 {
        if !has_sighup {
            return Err(
                "--tls-cert-poll 0 is not allowed on this platform: there is no SIGHUP, \
                 so the certificate could never rotate (use a positive interval, \
                 e.g. --tls-cert-poll 30)"
                    .to_string(),
            );
        }
        return Ok(None);
    }
    Ok(Some(Duration::from_secs(seconds)))
}

/// One retry after this delay, to step over the "cert already written, key
/// still being written" window (design §5 / D3).
#[cfg(feature = "tls")]
const CERT_RELOAD_RETRY: Duration = Duration::from_secs(1);

/// `(mtime, len)` for one file. `mtime` can be unavailable on exotic
/// filesystems; the length alone still detects most rewrites, and the parse
/// result is the real gate either way.
#[cfg(feature = "tls")]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct FileStamp {
    modified: Option<SystemTime>,
    len: u64,
}

#[cfg(feature = "tls")]
fn file_stamp(path: &std::path::Path) -> Option<FileStamp> {
    let metadata = std::fs::metadata(path).ok()?;
    Some(FileStamp {
        modified: metadata.modified().ok(),
        len: metadata.len(),
    })
}

/// Both paths' stamps, or `None` while a `rename` has one of them missing.
#[cfg(feature = "tls")]
fn material_stamp(setup: &SecureSetup) -> Option<(FileStamp, FileStamp)> {
    Some((file_stamp(&setup.cert)?, file_stamp(&setup.key)?))
}

/// Parse + validate the material at the configured paths and swap it in.
///
/// The validation is literally [`load_secure_material`] — the startup rules
/// (pairing, PKCS#8, DTLS algorithms) are the reload rules, so a rotation
/// cannot be accepted here and refused on the next restart.
///
/// Any failure keeps the previous material in service (D3): a rotation that
/// lands in a half-written window must not take down every established
/// session. Returns whether the live material changed.
#[cfg(feature = "tls")]
async fn reload_secure_material(setup: &SecureSetup) -> bool {
    match load_secure_material(&setup.cert, &setup.key, setup.needs_dtls) {
        Ok(loaded) => {
            swap_material(setup, loaded);
            true
        }
        Err(first_error) => {
            // The usual cause is an in-progress rotation: cert and key are two
            // files, so one of them is momentarily new and the other old.
            tokio::time::sleep(CERT_RELOAD_RETRY).await;
            match load_secure_material(&setup.cert, &setup.key, setup.needs_dtls) {
                Ok(loaded) => {
                    swap_material(setup, loaded);
                    true
                }
                Err(second_error) => {
                    setup.stats.count_reload_failure();
                    // Both messages are our own `format!` strings (paths and
                    // parser text only) — never the private key.
                    tracing::warn!(
                        cert = %setup.cert.display(),
                        key = %setup.key.display(),
                        error = %second_error,
                        first_error = %first_error,
                        "rstun: TLS certificate reload rejected, keeping the previous material"
                    );
                    false
                }
            }
        }
    }
}

/// One complete swap: the slot write is the only mutation, and it happens
/// after all parsing/validation succeeded.
#[cfg(feature = "tls")]
fn swap_material(setup: &SecureSetup, loaded: LoadedMaterial) {
    {
        let mut slot = setup
            .slot
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *slot = loaded.material;
    }
    setup.stats.count_reload_ok();
    setup.stats.set_not_after(loaded.not_after);

    // Once-only warning if the (already rustls-validated) DER somehow does not
    // parse for the validity meter: the gauge then reports `-1`.
    if loaded.not_after.is_none() {
        static WARNED: std::sync::Once = std::sync::Once::new();
        WARNED.call_once(|| {
            tracing::warn!(
                cert = %setup.cert.display(),
                "rstun: cannot read the certificate validity; \
                 rstun_turn_tls_cert_expires_seconds / rstun_stun_tls_cert_expires_seconds will report -1"
            );
        });
    }
    let cert_modified = file_stamp(&setup.cert)
        .and_then(|stamp| stamp.modified)
        .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
        .map(|elapsed| elapsed.as_secs());
    let days_left = loaded
        .not_after
        .map(|not_after| (not_after - unix_seconds_now()) as f64 / SECONDS_PER_DAY as f64);
    tracing::info!(
        cert = %setup.cert.display(),
        key = %setup.key.display(),
        cert_mtime_unix = cert_modified,
        not_after_unix = loaded.not_after,
        days_left,
        "rstun: TLS certificate reloaded"
    );
}

#[cfg(feature = "tls")]
const SECONDS_PER_DAY: u64 = 86_400;

/// Reload on `SIGHUP` (Unix) and, when `--tls-cert-poll` is not `0`, whenever
/// either file's `(mtime, len)` changes on that interval. Both paths share
/// [`reload_secure_material`], so they cannot diverge.
#[cfg(feature = "tls")]
fn spawn_cert_reloader(setup: SecureSetup, stats: Arc<ServerStats>) -> tokio::task::JoinHandle<()> {
    // Register SIGHUP **before** spawning: between `spawn` and the task's first
    // poll the signal would still have its default disposition (terminate the
    // process), leaving a window where `kill -HUP` kills the server.
    #[cfg(unix)]
    let hangup = match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup()) {
        Ok(signal) => Some(signal),
        Err(error) => {
            if setup.poll.is_some() {
                tracing::warn!(
                    %error,
                    "rstun: cannot listen for SIGHUP; certificate reload falls back to polling"
                );
            } else {
                // Neither trigger left: `--tls-cert-poll 0` already removed the
                // timer, so pointing at "polling" here would be a lie.
                tracing::error!(
                    %error,
                    "rstun: cannot listen for SIGHUP and --tls-cert-poll 0 disabled polling: \
                     the certificate will no longer be rotated (restart with a positive \
                     --tls-cert-poll once the signal handler works)"
                );
            }
            None
        }
    };
    // `None` = `--tls-cert-poll 0`: the deployment rotates by signalling, so the
    // timer stays out of the way (a poll landing between the cert write and the
    // key write would log a failure nobody asked for).
    let interval = setup.poll;
    tokio::spawn(async move {
        // One line that makes the effective trigger set observable from outside
        // (and assertable by the lab): `poll=None` really means "SIGHUP only",
        // anything else is the interval that will re-stat the two files.
        tracing::info!(poll = ?interval, "rstun: certificate reloader started");
        let mut drain = stats.subscribe_drain();
        #[cfg(unix)]
        let mut hangup = hangup;
        let mut poll = interval.map(|interval| {
            let mut poll = tokio::time::interval(interval);
            poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            poll
        });
        // `interval` fires once immediately; that would be a redundant parse of
        // material that was loaded seconds ago at startup.
        if let Some(poll) = poll.as_mut() {
            poll.tick().await;
        }
        let mut last_attempt = material_stamp(&setup);
        loop {
            // `true` = an operator asked explicitly (SIGHUP), `false` = poll.
            #[cfg(unix)]
            let signalled = tokio::select! {
                biased;
                _ = drain.changed() => break,
                _ = cert_hangup(&mut hangup) => true,
                _ = cert_poll_tick(&mut poll) => false,
            };
            #[cfg(not(unix))]
            let signalled = tokio::select! {
                biased;
                _ = drain.changed() => break,
                _ = cert_poll_tick(&mut poll) => false,
            };

            let stamp = material_stamp(&setup);
            if !signalled {
                // Poll: nothing changed means nothing to parse (and no log).
                // `None` means a file is momentarily missing (a `rename` in
                // progress) — try again on the next tick.
                match (stamp, last_attempt) {
                    (Some(current), Some(previous)) if current == previous => continue,
                    (None, _) => continue,
                    _ => {}
                }
            }
            last_attempt = stamp;
            let _ = reload_secure_material(&setup).await;
        }
        tracing::debug!("rstun: TLS certificate reloader stopped (draining)");
    })
}

/// The poll arm of the reloader's `select!`.
///
/// With `--tls-cert-poll 0` the interval is `None` and this never resolves:
/// that is how the SIGHUP path keeps working with no timer at all.
#[cfg(feature = "tls")]
async fn cert_poll_tick(poll: &mut Option<tokio::time::Interval>) {
    match poll {
        Some(poll) => {
            poll.tick().await;
        }
        None => std::future::pending::<()>().await,
    }
}

/// The `SIGHUP` arm of the reloader's `select!` (Unix only).
#[cfg(all(feature = "tls", unix))]
async fn cert_hangup(hangup: &mut Option<tokio::signal::unix::Signal>) {
    match hangup {
        Some(signal) => {
            // `None` means the signal stream ended (never in practice). Park
            // instead of spinning the select.
            if signal.recv().await.is_none() {
                std::future::pending::<()>().await;
            }
        }
        None => std::future::pending::<()>().await,
    }
}

/// `webrtc-dtls` reads a PEM bundle whose **first** block is tagged
/// `PRIVATE_KEY`, followed by `CERTIFICATE` blocks. Standard PEM tools write
/// `PRIVATE KEY`, so the DER we already parsed is re-wrapped here instead of
/// asking operators for a second, non-standard file.
#[cfg(feature = "dtls")]
fn dtls_pem(
    private_key: &[u8],
    certs: &[tokio_rustls::rustls::pki_types::CertificateDer<'_>],
) -> String {
    fn block(out: &mut String, tag: &str, der: &[u8]) {
        out.push_str("-----BEGIN ");
        out.push_str(tag);
        out.push_str("-----\n");
        let encoded = auth::base64_encode(der);
        for line in encoded.as_bytes().chunks(64) {
            out.push_str(std::str::from_utf8(line).expect("base64 is ASCII"));
            out.push('\n');
        }
        out.push_str("-----END ");
        out.push_str(tag);
        out.push_str("-----\n");
    }

    let mut pem = String::new();
    block(&mut pem, "PRIVATE_KEY", private_key);
    for cert in certs {
        block(&mut pem, "CERTIFICATE", cert.as_ref());
    }
    pem
}

/// Accept `turns:` connections: TLS handshake (5 s budget), then the same
/// TURN-over-stream framing as plaintext TCP.
#[cfg(feature = "tls")]
async fn serve_turn_tls(
    listener: TcpListener,
    material: MaterialSlot,
    context: Arc<ServerContext>,
    software: Arc<str>,
    stats: Arc<ServerStats>,
) -> std::io::Result<()> {
    let local = listener.local_addr()?;
    let Some(turn) = stats.turn().cloned() else {
        return Ok(());
    };
    tracing::info!(%local, "rstun: TURN TLS listener ready");
    let mut drain = stats.subscribe_drain();
    if stats.is_draining() {
        return Ok(());
    }
    loop {
        let accepted = tokio::select! {
            biased;
            _ = drain.changed() => break,
            accepted = listener.accept() => accepted,
        };
        let (stream, peer) = match accepted {
            Ok(accepted) => accepted,
            Err(error) => {
                stats.count_socket_error(Transport::Tcp);
                tracing::warn!(%local, %error, "rstun: TURN TLS accept failed");
                tokio::time::sleep(RECV_ERROR_BACKOFF).await;
                continue;
            }
        };
        let permit = match context.acquire_inflight() {
            None => None,
            Some(Ok(permit)) => Some(permit),
            Some(Err(refusal)) => {
                stats.count_dropped(Transport::Tcp);
                tracing::debug!(
                    %local,
                    %peer,
                    reason = refusal.reason(),
                    counter = refusal.counter(),
                    "rstun: TURN TLS connection refused by abuse guard"
                );
                drop(stream);
                continue;
            }
        };
        // Read the live material **after** accepting: this is where a reload
        // takes effect. Established connections keep the `Arc<ServerConfig>`
        // their handshake cloned, so they are unaffected.
        let acceptor =
            tokio_rustls::TlsAcceptor::from(current_material(&material).tls_turn.clone());
        let context = context.clone();
        let software = software.clone();
        let stats = stats.clone();
        let turn = turn.clone();
        let in_flight = stats.enter();
        tokio::spawn(async move {
            match tokio::time::timeout(SECURE_HANDSHAKE_TIMEOUT, acceptor.accept(stream)).await {
                Ok(Ok(tls)) => {
                    if let Err(error) = serve_turn_stream(
                        tls,
                        peer,
                        local,
                        turn::ClientTransport::Tcp,
                        context,
                        turn,
                        &software,
                        &stats,
                        permit,
                    )
                    .await
                    {
                        tracing::debug!(%peer, %error, "rstun: TURN TLS connection closed");
                    }
                }
                Ok(Err(error)) => {
                    // Never log key material — the error is rustls' own text.
                    if let Some(turn) = stats.turn() {
                        turn.count_handshake_failure();
                    }
                    tracing::debug!(%peer, %error, "rstun: TURN TLS handshake failed");
                }
                Err(_elapsed) => {
                    if let Some(turn) = stats.turn() {
                        turn.count_handshake_failure();
                    }
                    tracing::debug!(%peer, "rstun: TURN TLS handshake timed out");
                }
            }
            drop(in_flight);
        });
    }
    tracing::info!(%local, "rstun: TURN TLS listener stopped (draining)");
    Ok(())
}

/// Accept standalone STUN-over-TLS connections (`--stun-tls-listen`): no TURN
/// table, no credentials required; TLS handshake (5 s budget, ALPN
/// `stun.nat-discovery` from `SharedMaterial::tls_stun`), then the shared
/// STUN-only stream loop.
#[cfg(feature = "tls")]
async fn serve_stun_tls(
    listener: TcpListener,
    material: MaterialSlot,
    context: Arc<ServerContext>,
    software: Arc<str>,
    stats: Arc<ServerStats>,
) -> std::io::Result<()> {
    let local = listener.local_addr()?;
    tracing::info!(%local, "rstun: STUN TLS listener ready");
    let mut drain = stats.subscribe_drain();
    if stats.is_draining() {
        return Ok(());
    }
    loop {
        let accepted = tokio::select! {
            biased;
            _ = drain.changed() => break,
            accepted = listener.accept() => accepted,
        };
        let (stream, peer) = match accepted {
            Ok(accepted) => accepted,
            Err(error) => {
                stats.count_socket_error(Transport::Tcp);
                tracing::warn!(%local, %error, "rstun: STUN TLS accept failed");
                tokio::time::sleep(RECV_ERROR_BACKOFF).await;
                continue;
            }
        };
        let permit = match context.acquire_inflight() {
            None => None,
            Some(Ok(permit)) => Some(permit),
            Some(Err(refusal)) => {
                stats.count_dropped(Transport::Tcp);
                tracing::debug!(
                    %local,
                    %peer,
                    reason = refusal.reason(),
                    counter = refusal.counter(),
                    "rstun: STUN TLS connection refused by abuse guard"
                );
                drop(stream);
                continue;
            }
        };
        // Read the live material **after** accepting: a reload applies to the
        // next connection, established connections keep their handshake copy.
        let acceptor =
            tokio_rustls::TlsAcceptor::from(current_material(&material).tls_stun.clone());
        let context = context.clone();
        let software = software.clone();
        let stats = stats.clone();
        let in_flight = stats.enter();
        tokio::spawn(async move {
            match tokio::time::timeout(SECURE_HANDSHAKE_TIMEOUT, acceptor.accept(stream)).await {
                Ok(Ok(tls)) => {
                    if let Err(error) =
                        serve_stun_stream(tls, peer, local, context, &software, &stats, permit)
                            .await
                    {
                        tracing::debug!(%peer, %error, "rstun: STUN TLS connection closed");
                    }
                }
                Ok(Err(error)) => {
                    tracing::debug!(%peer, %error, "rstun: STUN TLS handshake failed");
                }
                Err(_elapsed) => {
                    tracing::debug!(%peer, "rstun: STUN TLS handshake timed out");
                }
            }
            drop(in_flight);
        });
    }
    tracing::info!(%local, "rstun: STUN TLS listener stopped (draining)");
    Ok(())
}

/// Accept DTLS clients on one UDP socket.
///
/// The handshake happens **here**, in a per-client task with its own 5 s
/// budget: `webrtc-dtls`'s own `listen()` performs it inside `accept()`, which
/// would let one silent peer block every other client (design §9). The parent
/// listener only creates a session per remote that sends a DTLS handshake
/// record, so a stray datagram does not allocate anything.
#[cfg(feature = "dtls")]
async fn serve_turn_dtls<L>(
    listener: L,
    material: MaterialSlot,
    context: Arc<ServerContext>,
    software: Arc<str>,
    stats: Arc<ServerStats>,
) -> std::io::Result<()>
where
    L: webrtc_util::conn::Listener + Send + Sync + 'static,
{
    let local = listener
        .addr()
        .await
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    let Some(turn) = stats.turn().cloned() else {
        return Ok(());
    };
    tracing::info!(%local, "rstun: TURN DTLS listener ready");
    let mut drain = stats.subscribe_drain();
    if stats.is_draining() {
        return Ok(());
    }
    loop {
        let accepted = tokio::select! {
            biased;
            _ = drain.changed() => break,
            accepted = listener.accept() => accepted,
        };
        let (conn, peer) = match accepted {
            Ok(accepted) => accepted,
            Err(error) => {
                tracing::warn!(%local, %error, "rstun: TURN DTLS accept failed");
                tokio::time::sleep(RECV_ERROR_BACKOFF).await;
                continue;
            }
        };
        let permit = match context.acquire_inflight() {
            None => None,
            Some(Ok(permit)) => Some(permit),
            Some(Err(refusal)) => {
                stats.count_dropped(Transport::Udp);
                tracing::debug!(
                    %local,
                    %peer,
                    reason = refusal.reason(),
                    counter = refusal.counter(),
                    "rstun: TURN DTLS connection refused by abuse guard"
                );
                let _ = conn.close().await;
                continue;
            }
        };
        // A reload swaps the whole config; cloning it here is what makes the
        // new certificate apply to this client while older sessions keep the
        // copy `DTLSConn` took at their own handshake.
        let Some(config) = current_material(&material).dtls.clone() else {
            tracing::error!(%local, %peer, "rstun: TURN DTLS listener without material");
            let _ = conn.close().await;
            continue;
        };
        let context = context.clone();
        let software = software.clone();
        let stats = stats.clone();
        let turn = turn.clone();
        let in_flight = stats.enter();
        tokio::spawn(async move {
            match tokio::time::timeout(
                SECURE_HANDSHAKE_TIMEOUT,
                webrtc_dtls::conn::DTLSConn::new(conn, config, false, None),
            )
            .await
            {
                Ok(Ok(dtls)) => {
                    serve_turn_dtls_connection(
                        Arc::new(dtls),
                        peer,
                        local,
                        context,
                        turn,
                        software,
                        stats,
                        permit,
                    )
                    .await;
                }
                Ok(Err(error)) => {
                    turn.count_handshake_failure();
                    tracing::debug!(%peer, %error, "rstun: TURN DTLS handshake failed");
                }
                Err(_elapsed) => {
                    turn.count_handshake_failure();
                    tracing::debug!(%peer, "rstun: TURN DTLS handshake timed out");
                }
            }
            drop(in_flight);
        });
    }
    tracing::info!(%local, "rstun: TURN DTLS listener stopped (draining)");
    Ok(())
}

/// One DTLS "connection": a per-5-tuple transport whose datagrams each carry
/// exactly one STUN/TURN message or one `ChannelData` (design §3.1).
///
/// The read side and the write side share the `webrtc-util` `Conn`; the writer
/// runs in its own task because the relay reader must not borrow the request
/// loop.
#[cfg(feature = "dtls")]
#[allow(clippy::too_many_arguments)]
async fn serve_turn_dtls_connection(
    conn: Arc<dyn webrtc_util::conn::Conn + Send + Sync>,
    peer: SocketAddr,
    local: SocketAddr,
    context: Arc<ServerContext>,
    turn: Arc<turn::Turn>,
    software: Arc<str>,
    stats: Arc<ServerStats>,
    _inflight: Option<limit::Permit>,
) {
    let (sender, mut receiver) = tokio::sync::mpsc::channel::<Vec<u8>>(turn::TCP_SINK_CAPACITY);
    let writer_conn = conn.clone();
    let writer_task = tokio::spawn(async move {
        while let Some(bytes) = receiver.recv().await {
            // One `send` = one DTLS application-data record (a datagram on the
            // wire); relayed payload keeps its message boundary.
            if writer_conn.send(&bytes).await.is_err() {
                break;
            }
        }
    });

    let session = register_session(&turn, &sender);
    let mut drain = stats.subscribe_drain();
    let mut buffer = vec![0_u8; UDP_RECV_BUFFER];
    loop {
        let received = tokio::select! {
            biased;
            _ = drain.changed() => break,
            received = conn.recv(&mut buffer) => received,
        };
        let length = match received {
            Ok(0) => break,
            Ok(length) => length,
            Err(error) => {
                tracing::debug!(%peer, %error, "rstun: TURN DTLS recv failed");
                break;
            }
        };
        if let Some(Err(refusal)) = context.check_rates(peer) {
            stats.count_dropped(Transport::Udp);
            tracing::debug!(
                %peer,
                reason = refusal.reason(),
                counter = refusal.counter(),
                "rstun: TURN DTLS datagram refused by abuse guard"
            );
            continue;
        }
        stats.count_received(Transport::Udp);
        let datagram = &buffer[..length];
        // RFC 8489 §11: over an established DTLS session, a request without the
        // magic cookie is answered with `500 Server Error` (modern header, with
        // magic cookie and the request's post-cookie transaction id); an
        // indication is silently discarded. `--rfc3489-compat` never applies to
        // DTLS, so this branch is independent of it.
        match protocol::inspect_cookieless(datagram) {
            Some(protocol::CookielessMessage::Request {
                method,
                transaction_id,
            }) => {
                // `--no-stun`: a cookieless Binding request is still a Binding
                // request and stays silent (counted as ignored); a cookieless
                // TURN method keeps the RFC 8489 §11 500.
                if context.no_stun && method == BINDING_METHOD {
                    stats.count_ignored(Transport::Udp);
                    tracing::debug!(
                        %peer,
                        method,
                        transaction_id = %transaction_id,
                        "rstun: ignored cookieless DTLS Binding request (--no-stun)"
                    );
                    continue;
                }
                tracing::debug!(
                    %peer,
                    method,
                    transaction_id = %transaction_id,
                    "rstun: cookieless DTLS STUN request → 500"
                );
                let response = protocol::error_response(
                    &transaction_id,
                    method,
                    protocol::ERROR_SERVER_ERROR,
                    "Server Error",
                );
                if sender.try_send(response).is_err() {
                    stats.count_dropped(Transport::Udp);
                } else {
                    stats.count_answered(Transport::Udp);
                }
                continue;
            }
            Some(protocol::CookielessMessage::Indication) => {
                stats.count_ignored(Transport::Udp);
                tracing::debug!(%peer, "rstun: ignored cookieless DTLS STUN indication");
                continue;
            }
            None => {}
        }
        let decision = match turn
            .handle_stream(
                datagram,
                peer,
                local,
                turn::ClientTransport::Dtls,
                &context,
                Some(&sender),
                session,
            )
            .await
        {
            Some(decision) => decision,
            None => decide_guarded(
                datagram,
                peer,
                local,
                Transport::Udp,
                &context,
                &software,
                &stats,
            ),
        };
        match decision {
            Ok(Decision::Respond(response)) => {
                if !response_is_encodable(&response) {
                    stats.count_error(Transport::Udp);
                    tracing::error!(%peer, "rstun: response violates STUN wire invariants");
                } else if sender.try_send(response).is_err() {
                    // Writer backlog: drop the answer like a lost datagram.
                    stats.count_dropped(Transport::Udp);
                } else {
                    stats.count_answered(Transport::Udp);
                }
            }
            Ok(Decision::RespondFrom { bytes, .. }) => {
                // UDP-only routing (RFC 5780): never reachable on DTLS.
                if sender.try_send(bytes).is_err() {
                    stats.count_dropped(Transport::Udp);
                } else {
                    stats.count_answered(Transport::Udp);
                }
            }
            Ok(Decision::Ignore(reason)) => {
                stats.count_ignored(Transport::Udp);
                tracing::debug!(%peer, reason, "rstun: ignored message")
            }
            Ok(Decision::Bind { .. }) | Ok(Decision::BoundRemote { .. }) => {
                // A DTLS session is not a stream: `ConnectionBind` is refused
                // with 400 before it could ever get here.
                stats.count_error(Transport::Udp);
                tracing::error!(%peer, "rstun: ConnectionBind on DTLS");
            }
            Err(error) => {
                stats.count_error(Transport::Udp);
                tracing::debug!(%peer, %error, "rstun: malformed DTLS STUN message");
            }
        }
    }

    turn.release_connection(peer, local, turn::ClientTransport::Dtls, session);
    unregister_session(&turn, session);
    drop(sender);
    writer_task.abort();
    let _ = conn.close().await;
}

/// Accept standalone STUN-over-DTLS clients (`--stun-dtls-listen`): no TURN
/// table, no credentials required. The handshake happens in a per-client task
/// with the same 5 s budget as the TURN DTLS listener; the parent accept filter
/// ignores non-handshake datagrams. `webrtc-dtls 0.12` has no ALPN API, so this
/// listener stays a dedicated port and does not negotiate ALPN.
#[cfg(feature = "dtls")]
async fn serve_stun_dtls<L>(
    listener: L,
    material: MaterialSlot,
    context: Arc<ServerContext>,
    software: Arc<str>,
    stats: Arc<ServerStats>,
) -> std::io::Result<()>
where
    L: webrtc_util::conn::Listener + Send + Sync + 'static,
{
    let local = listener
        .addr()
        .await
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    tracing::info!(%local, "rstun: STUN DTLS listener ready");
    let mut drain = stats.subscribe_drain();
    if stats.is_draining() {
        return Ok(());
    }
    loop {
        let accepted = tokio::select! {
            biased;
            _ = drain.changed() => break,
            accepted = listener.accept() => accepted,
        };
        let (conn, peer) = match accepted {
            Ok(accepted) => accepted,
            Err(error) => {
                tracing::warn!(%local, %error, "rstun: STUN DTLS accept failed");
                tokio::time::sleep(RECV_ERROR_BACKOFF).await;
                continue;
            }
        };
        let permit = match context.acquire_inflight() {
            None => None,
            Some(Ok(permit)) => Some(permit),
            Some(Err(refusal)) => {
                stats.count_dropped(Transport::Udp);
                tracing::debug!(
                    %local,
                    %peer,
                    reason = refusal.reason(),
                    counter = refusal.counter(),
                    "rstun: STUN DTLS connection refused by abuse guard"
                );
                let _ = conn.close().await;
                continue;
            }
        };
        let Some(config) = current_material(&material).dtls.clone() else {
            tracing::error!(%local, %peer, "rstun: STUN DTLS listener without material");
            let _ = conn.close().await;
            continue;
        };
        let context = context.clone();
        let software = software.clone();
        let stats = stats.clone();
        let in_flight = stats.enter();
        tokio::spawn(async move {
            match tokio::time::timeout(
                SECURE_HANDSHAKE_TIMEOUT,
                webrtc_dtls::conn::DTLSConn::new(conn, config, false, None),
            )
            .await
            {
                Ok(Ok(dtls)) => {
                    serve_stun_dtls_connection(
                        Arc::new(dtls),
                        peer,
                        local,
                        context,
                        software,
                        stats,
                        permit,
                    )
                    .await;
                }
                Ok(Err(error)) => {
                    tracing::debug!(%peer, %error, "rstun: STUN DTLS handshake failed");
                }
                Err(_elapsed) => {
                    tracing::debug!(%peer, "rstun: STUN DTLS handshake timed out");
                }
            }
            drop(in_flight);
        });
    }
    tracing::info!(%local, "rstun: STUN DTLS listener stopped (draining)");
    Ok(())
}

/// One standalone STUN-over-DTLS "connection": one datagram carries exactly one
/// STUN Binding message (no TURN dispatcher, no `ChannelData`). RFC 5780
/// UDP-only routing is not extended here; the decision path is the same
/// `decide_guarded` Binding fallback as TURN DTLS.
#[cfg(feature = "dtls")]
#[allow(clippy::too_many_arguments)]
async fn serve_stun_dtls_connection(
    conn: Arc<dyn webrtc_util::conn::Conn + Send + Sync>,
    peer: SocketAddr,
    local: SocketAddr,
    context: Arc<ServerContext>,
    software: Arc<str>,
    stats: Arc<ServerStats>,
    _inflight: Option<limit::Permit>,
) {
    let mut drain = stats.subscribe_drain();
    if stats.is_draining() {
        let _ = conn.close().await;
        return;
    }
    let mut buffer = vec![0_u8; UDP_RECV_BUFFER];
    loop {
        let received = tokio::select! {
            biased;
            _ = drain.changed() => break,
            received = conn.recv(&mut buffer) => received,
        };
        let length = match received {
            Ok(0) => break,
            Ok(length) => length,
            Err(error) => {
                tracing::debug!(%peer, %error, "rstun: STUN DTLS recv failed");
                break;
            }
        };
        if let Some(Err(refusal)) = context.check_rates(peer) {
            stats.count_dropped(Transport::Udp);
            tracing::debug!(
                %peer,
                reason = refusal.reason(),
                counter = refusal.counter(),
                "rstun: STUN DTLS datagram refused by abuse guard"
            );
            continue;
        }
        stats.count_received(Transport::Udp);
        let datagram = &buffer[..length];
        // RFC 8489 §11 (standalone STUN DTLS): cookieless request → 500,
        // cookieless indication → silent discard. `--rfc3489-compat` never
        // applies here; a frame with the correct cookie stays on the normal
        // decision path.
        match protocol::inspect_cookieless(datagram) {
            Some(protocol::CookielessMessage::Request {
                method,
                transaction_id,
            }) => {
                tracing::debug!(
                    %peer,
                    method,
                    transaction_id = %transaction_id,
                    "rstun: cookieless DTLS STUN request → 500"
                );
                let response = protocol::error_response(
                    &transaction_id,
                    method,
                    protocol::ERROR_SERVER_ERROR,
                    "Server Error",
                );
                if let Err(error) = conn.send(&response).await {
                    stats.count_dropped(Transport::Udp);
                    tracing::debug!(%peer, %error, "rstun: STUN DTLS 500 send failed");
                } else {
                    stats.count_answered(Transport::Udp);
                }
                continue;
            }
            Some(protocol::CookielessMessage::Indication) => {
                stats.count_ignored(Transport::Udp);
                tracing::debug!(%peer, "rstun: ignored cookieless DTLS STUN indication");
                continue;
            }
            None => {}
        }
        let decision = decide_guarded(
            datagram,
            peer,
            local,
            Transport::Udp,
            &context,
            &software,
            &stats,
        );
        match decision {
            Ok(Decision::Respond(response)) => {
                if !response_is_encodable(&response) {
                    stats.count_error(Transport::Udp);
                    tracing::error!(%peer, "rstun: response violates STUN wire invariants");
                } else if let Err(error) = conn.send(&response).await {
                    stats.count_dropped(Transport::Udp);
                    tracing::debug!(%peer, %error, "rstun: STUN DTLS send failed");
                } else {
                    stats.count_answered(Transport::Udp);
                }
            }
            Ok(Decision::RespondFrom { bytes, .. }) => {
                // UDP-only routing (RFC 5780): never reachable on DTLS; answer
                // on the same session like the TURN DTLS Binding fallback.
                if let Err(error) = conn.send(&bytes).await {
                    stats.count_dropped(Transport::Udp);
                    tracing::debug!(%peer, %error, "rstun: STUN DTLS send failed");
                } else {
                    stats.count_answered(Transport::Udp);
                }
            }
            Ok(Decision::Ignore(reason)) => {
                stats.count_ignored(Transport::Udp);
                tracing::debug!(%peer, reason, "rstun: ignored message")
            }
            Ok(Decision::Bind { .. }) | Ok(Decision::BoundRemote { .. }) => {
                // A DTLS session is not a stream: `ConnectionBind` is refused
                // with 400 before it could ever get here.
                stats.count_error(Transport::Udp);
                tracing::error!(%peer, "rstun: ConnectionBind on STUN DTLS");
            }
            Err(error) => {
                stats.count_error(Transport::Udp);
                tracing::debug!(%peer, %error, "rstun: malformed DTLS STUN message");
            }
        }
    }
    let _ = conn.close().await;
}

/// Wait for Ctrl-C, and on Unix for SIGTERM as well (systemd stops us that way).
async fn wait_for_shutdown() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut terminate) => {
                tokio::select! {
                    result = tokio::signal::ctrl_c() => result,
                    _ = terminate.recv() => Ok(()),
                }
            }
            Err(error) => {
                tracing::warn!(
                    %error,
                    "rstun: SIGTERM handler unavailable, only Ctrl-C will stop the server"
                );
                tokio::signal::ctrl_c().await
            }
        }
    }
    #[cfg(not(unix))]
    {
        tokio::signal::ctrl_c().await
    }
}

/// UDP socket bound to `address`, v6-only when it is an IPv6 address.
///
/// The v6-only flag matters: a dual-stack `[::]:3478` would take the port from
/// `--listen 0.0.0.0:3478`, so the two could not coexist.
fn udp_socket(address: SocketAddr) -> std::io::Result<UdpSocket> {
    let socket = Socket::new(domain_of(address), Type::DGRAM, Some(Protocol::UDP))?;
    if address.is_ipv6() {
        socket.set_only_v6(true)?;
    }
    socket.set_nonblocking(true)?;
    socket.bind(&SockAddr::from(address))?;
    UdpSocket::from_std(socket.into())
}

/// TCP listener bound to `address`, v6-only when it is an IPv6 address.
fn tcp_listener(address: SocketAddr) -> std::io::Result<TcpListener> {
    tcp_listener_with(address, false)
}

/// TCP listener for an RFC 6062 relay port.
///
/// `SO_REUSEPORT` is what lets `Connect` bind a **second** socket to the same
/// address and dial the peer from it (RFC 6062 §5.2: the peer data connection
/// must come from the relayed transport address). On Windows that option does
/// not exist; the dial then uses an ephemeral source port (documented).
pub(crate) fn tcp_relay_listener(address: SocketAddr) -> std::io::Result<TcpListener> {
    tcp_listener_with(address, true)
}

fn tcp_listener_with(address: SocketAddr, reuse_port: bool) -> std::io::Result<TcpListener> {
    let socket = Socket::new(domain_of(address), Type::STREAM, Some(Protocol::TCP))?;
    if address.is_ipv6() {
        socket.set_only_v6(true)?;
    }
    // Windows maps SO_REUSEADDR to "steal the port"; a server does not want that.
    #[cfg(unix)]
    {
        socket.set_reuse_address(true)?;
        if reuse_port {
            // Unix only: Windows has no SO_REUSEPORT at all.
            socket.set_reuse_port(true)?;
        }
    }
    #[cfg(not(unix))]
    let _ = reuse_port;
    socket.set_nonblocking(true)?;
    socket.bind(&SockAddr::from(address))?;
    socket.listen(TCP_LISTEN_BACKLOG)?;
    TcpListener::from_std(socket.into())
}

fn domain_of(address: SocketAddr) -> Domain {
    if address.is_ipv6() {
        Domain::IPV6
    } else {
        Domain::IPV4
    }
}

#[cfg(test)]
mod tests {
    use std::net::IpAddr;

    use super::*;
    use protocol::{ATTR_XOR_MAPPED_ADDRESS, BINDING_SUCCESS_RESPONSE, HEADER_LEN, MAGIC_COOKIE};

    const TEST_SOFTWARE: &str = "rstun/test";
    /// Transaction id every helper in this module uses; tests only check that
    /// the response echoes it.
    const TEST_TRANSACTION: [u8; 12] = [0x9a; 12];

    /// The minimal 20-byte `Binding Request` an operator would send by hand.
    fn binding_request(transaction_id: [u8; 12]) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(HEADER_LEN);
        bytes.extend_from_slice(&0x0001_u16.to_be_bytes());
        bytes.extend_from_slice(&0_u16.to_be_bytes());
        bytes.extend_from_slice(&MAGIC_COOKIE.to_be_bytes());
        bytes.extend_from_slice(&transaction_id);
        bytes
    }

    /// An RFC 3489 classic request: bytes 4..8 are the arbitrary cookie field
    /// and bytes 8..20 the rest of the 128-bit transaction id; the magic cookie
    /// is deliberately **not** written.
    fn classic_binding_request(cookie: [u8; 4], transaction_tail: [u8; 12]) -> Vec<u8> {
        classic_frame(0x0001, cookie, transaction_tail, &[])
    }

    fn classic_frame(
        msg_type: u16,
        cookie: [u8; 4],
        transaction_tail: [u8; 12],
        attributes: &[u8],
    ) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(HEADER_LEN + attributes.len());
        bytes.extend_from_slice(&msg_type.to_be_bytes());
        bytes.extend_from_slice(&(attributes.len() as u16).to_be_bytes());
        bytes.extend_from_slice(&cookie);
        bytes.extend_from_slice(&transaction_tail);
        bytes.extend_from_slice(attributes);
        bytes
    }

    /// `binding_request` plus a 4-byte `CHANGE-REQUEST` (RFC 5780 §7.2).
    fn change_request(transaction_id: [u8; 12], flags: u32) -> Vec<u8> {
        let mut bytes = binding_request(transaction_id);
        bytes[2..4].copy_from_slice(&8_u16.to_be_bytes());
        bytes.extend_from_slice(&protocol::ATTR_CHANGE_REQUEST.to_be_bytes());
        bytes.extend_from_slice(&4_u16.to_be_bytes());
        bytes.extend_from_slice(&flags.to_be_bytes());
        bytes
    }

    /// `(RESPONSE-ORIGIN, OTHER-ADDRESS)` of a response, `None` when absent.
    fn response_addresses(
        message: &protocol::Message<'_>,
    ) -> (Option<SocketAddr>, Option<SocketAddr>) {
        let mut origin = None;
        let mut other = None;
        for attribute in protocol::attributes(message.body) {
            match attribute.attr_type {
                protocol::ATTR_RESPONSE_ORIGIN => {
                    origin = protocol::decode_address_value(attribute.value)
                }
                protocol::ATTR_OTHER_ADDRESS => {
                    other = protocol::decode_address_value(attribute.value)
                }
                _ => {}
            }
        }
        (origin, other)
    }

    fn assert_binding_success(response: &[u8], transaction_id: [u8; 12], expected: SocketAddr) {
        assert!(
            response.len() >= HEADER_LEN,
            "response shorter than a STUN header"
        );
        assert_eq!(
            u16::from_be_bytes([response[0], response[1]]),
            BINDING_SUCCESS_RESPONSE
        );
        let length = usize::from(u16::from_be_bytes([response[2], response[3]]));
        assert_eq!(response.len(), HEADER_LEN + length);
        assert_eq!(&response[8..20], &transaction_id);

        let message = protocol::parse(response).expect("response must parse");
        let mapped = protocol::attributes(message.body)
            .find(|attribute| attribute.attr_type == ATTR_XOR_MAPPED_ADDRESS)
            .expect("XOR-MAPPED-ADDRESS");
        assert_eq!(
            protocol::decode_xor_mapped_address(mapped.value, &message.transaction_id),
            Some(expected)
        );
    }

    async fn udp_server() -> (Arc<UdpSocket>, SocketAddr, Arc<ServerStats>) {
        udp_server_with(ServerContext::default()).await
    }

    /// Real UDP listener wired to the caller's context (the socket table is
    /// filled in so `CHANGE-REQUEST`/fallbacks see the bound address).
    async fn udp_server_with(
        mut context: ServerContext,
    ) -> (Arc<UdpSocket>, SocketAddr, Arc<ServerStats>) {
        let socket = Arc::new(udp_socket("127.0.0.1:0".parse().unwrap()).unwrap());
        let address = socket.local_addr().unwrap();
        let stats = Arc::new(ServerStats::default());
        // Only the socket we serve on: the "single address" deployment shape.
        // `CHANGE-REQUEST` can only pick from this table (nothing else to pick),
        // while `RESPONSE-PORT` needs no table at all — it names a destination.
        context.federation = Default::default();
        context.plan = None;
        context.udp = vec![(address, socket.clone())];
        let context = Arc::new(context);
        tokio::spawn(serve_udp(
            socket.clone(),
            context,
            Arc::from(TEST_SOFTWARE),
            stats.clone(),
        ));
        (socket, address, stats)
    }

    /// An RFC 5780 context for `decide`-level tests.
    ///
    /// The plan is what drives `CHANGE-REQUEST`; `udp` lists two ports of the
    /// same IP so the changed socket is one we actually hold.
    fn rfc5780_context() -> ServerContext {
        ServerContext {
            federation: Default::default(),
            admission: None,
            fingerprint: None,
            alternate_server: None,
            alternate_allow_anonymous: false,
            plan: Some(rfc5780::Plan::new(
                "127.0.0.1:3478".parse().unwrap(),
                "127.0.0.2".parse().unwrap(),
                3479,
            )),
            udp: [
                "127.0.0.1:3478",
                "127.0.0.1:3479",
                "127.0.0.2:3478",
                "127.0.0.2:3479",
            ]
            .iter()
            .map(|address| {
                (
                    address.parse().unwrap(),
                    Arc::new(udp_socket("127.0.0.1:0".parse().unwrap()).unwrap()),
                )
            })
            .collect(),
            mapped_address: false,
            rfc3489_compat: false,
            hide_software: false,
            respond_fingerprint: false,
            auth: None,

            allow_anonymous_stun: false,
            no_stun: false,
        }
    }

    /// Four real UDP sockets on the two loopback addresses RFC 5780 needs.
    ///
    /// `127.0.0.0/8` is all local on Linux and macOS, but a hardened sandbox can
    /// still refuse a bind — then the test is skipped instead of failing on an
    /// environment the server cannot control.
    struct Rig {
        plan: rfc5780::Plan,
        client: UdpSocket,
    }

    impl Rig {
        async fn start() -> Option<Self> {
            let first = udp_socket("127.0.0.1:0".parse().unwrap()).ok()?;
            let second = udp_socket("127.0.0.1:0".parse().unwrap()).ok()?;
            let primary = first.local_addr().ok()?;
            let other_port = second.local_addr().ok()?.port();
            let other_ip: IpAddr = "127.0.0.2".parse().unwrap();
            let plan = rfc5780::Plan::new(primary, other_ip, other_port);

            // The two 127.0.0.1 sockets are already bound (with kernel-chosen
            // ports); only the 127.0.0.2 ones still need binding.
            let mut sockets = vec![
                (primary, Arc::new(first)),
                (SocketAddr::new(primary.ip(), other_port), Arc::new(second)),
            ];
            for address in plan.sockets() {
                if sockets.iter().any(|(local, _)| *local == address) {
                    continue;
                }
                let socket = match udp_socket(address) {
                    Ok(socket) => socket,
                    Err(error) => {
                        eprintln!("skipping RFC 5780 test: cannot bind {address}: {error}");
                        return None;
                    }
                };
                sockets.push((address, Arc::new(socket)));
            }

            // Keep the context alive: the listener tasks hold their own `Arc`s.
            let context = Arc::new(ServerContext {
                federation: Default::default(),
                plan: Some(plan),
                udp: sockets.clone(),
                mapped_address: false,
                rfc3489_compat: false,
                hide_software: false,
                respond_fingerprint: false,
                admission: None,
                fingerprint: None,
                alternate_server: None,
                alternate_allow_anonymous: false,
                auth: None,

                allow_anonymous_stun: false,
                no_stun: false,
            });
            let stats = Arc::new(ServerStats::default());
            for (local, socket) in sockets {
                tokio::spawn(serve_udp(
                    socket,
                    context.clone(),
                    Arc::from(TEST_SOFTWARE),
                    stats.clone(),
                ));
                tracing::debug!(%local, "test: RFC 5780 socket ready");
            }

            let client = UdpSocket::bind("127.0.0.1:0").await.ok()?;
            Some(Self { plan, client })
        }

        /// Send one request and return the response bytes plus the **source
        /// address of the reply** — the whole point of RFC 5780.
        async fn exchange(&self, target: SocketAddr, flags: Option<u32>) -> (Vec<u8>, SocketAddr) {
            let request = match flags {
                Some(flags) => change_request(TEST_TRANSACTION, flags),
                None => binding_request(TEST_TRANSACTION),
            };
            self.exchange_with(request, target).await
        }

        /// Same as [`Rig::exchange`], with the request bytes supplied by the
        /// caller (for `RESPONSE-PORT` / `PADDING` probes).
        async fn exchange_with(
            &self,
            request: Vec<u8>,
            target: SocketAddr,
        ) -> (Vec<u8>, SocketAddr) {
            self.client.send_to(&request, target).await.unwrap();

            let mut buffer = [0_u8; 2048];
            let (len, from) =
                tokio::time::timeout(Duration::from_secs(5), self.client.recv_from(&mut buffer))
                    .await
                    .expect("RFC 5780 response timed out")
                    .unwrap();
            assert_eq!(&buffer[8..20], &TEST_TRANSACTION);
            (buffer[..len].to_vec(), from)
        }

        fn client_address(&self) -> SocketAddr {
            self.client.local_addr().unwrap()
        }
    }

    #[tokio::test]
    async fn udp_binding_request_gets_its_own_address_back() {
        let (_server, server_address, stats) = udp_server().await;
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let client_address = client.local_addr().unwrap();
        let transaction_id = [0x11; 12];

        client
            .send_to(&binding_request(transaction_id), server_address)
            .await
            .unwrap();

        let mut buffer = [0_u8; 256];
        let (len, from) =
            tokio::time::timeout(Duration::from_secs(5), client.recv_from(&mut buffer))
                .await
                .expect("binding response timed out")
                .unwrap();
        assert_eq!(from, server_address);
        assert_binding_success(&buffer[..len], transaction_id, client_address);
        // 向后兼容：没有 --alt-listen 时不得出现 RFC 5780 的两个属性。
        let message = protocol::parse(&buffer[..len]).unwrap();
        assert_eq!(response_addresses(&message), (None, None));
        assert_eq!(stats.counters(), (1, 1, 0));
    }

    #[tokio::test]
    async fn udp_malformed_datagram_is_dropped_and_the_listener_survives() {
        let (_server, server_address, stats) = udp_server().await;
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let client_address = client.local_addr().unwrap();

        // 15 bytes: shorter than a STUN header, so it must not panic or answer.
        client
            .send_to(b"not stun at all", server_address)
            .await
            .unwrap();
        // A wrong magic cookie must be dropped too.
        let mut bad_cookie = binding_request([0x22; 12]);
        bad_cookie[4..8].copy_from_slice(&0xdead_beef_u32.to_be_bytes());
        client.send_to(&bad_cookie, server_address).await.unwrap();

        let transaction_id = [0x33; 12];
        client
            .send_to(&binding_request(transaction_id), server_address)
            .await
            .unwrap();

        let mut buffer = [0_u8; 256];
        let (len, _) = tokio::time::timeout(Duration::from_secs(5), client.recv_from(&mut buffer))
            .await
            .expect("listener died after a malformed datagram")
            .unwrap();
        assert_binding_success(&buffer[..len], transaction_id, client_address);
        assert_eq!(stats.counters(), (3, 1, 2));
    }

    #[tokio::test]
    async fn tcp_binding_request_gets_its_own_address_back() {
        let listener = tcp_listener("127.0.0.1:0".parse().unwrap()).unwrap();
        let server_address = listener.local_addr().unwrap();
        let stats = Arc::new(ServerStats::default());
        let context = Arc::new(ServerContext {
            federation: Default::default(),
            plan: None,
            udp: Vec::new(),
            mapped_address: false,
            rfc3489_compat: false,
            hide_software: false,
            respond_fingerprint: false,
            admission: None,
            fingerprint: None,
            alternate_server: None,
            alternate_allow_anonymous: false,
            auth: None,

            allow_anonymous_stun: false,
            no_stun: false,
        });
        tokio::spawn(serve_tcp(
            listener,
            context,
            Arc::from(TEST_SOFTWARE),
            stats.clone(),
        ));

        let mut stream = TcpStream::connect(server_address).await.unwrap();
        let client_address = stream.local_addr().unwrap();
        // Two requests in one write: the server must frame them by header length.
        let transaction_ids = [[0x44; 12], [0x55; 12]];
        let mut pipelined = Vec::new();
        for transaction_id in transaction_ids {
            pipelined.extend_from_slice(&binding_request(transaction_id));
        }
        stream.write_all(&pipelined).await.unwrap();

        for transaction_id in transaction_ids {
            let mut header = [0_u8; HEADER_LEN];
            tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut header))
                .await
                .expect("TCP binding response timed out")
                .unwrap();
            let length = usize::from(u16::from_be_bytes([header[2], header[3]]));
            let mut response = vec![0_u8; HEADER_LEN + length];
            response[..HEADER_LEN].copy_from_slice(&header);
            stream
                .read_exact(&mut response[HEADER_LEN..])
                .await
                .unwrap();
            assert_binding_success(&response, transaction_id, client_address);
        }
        assert_eq!(stats.counters(), (2, 2, 0));
    }

    #[test]
    fn non_binding_request_gets_bad_request() {
        let mut request = binding_request([0x66; 12]);
        // Allocate (TURN method 0x003) is a request too, but not Binding.
        request[0..2].copy_from_slice(&0x0003_u16.to_be_bytes());

        let decision = decide(
            &request,
            "127.0.0.1:1234".parse().unwrap(),
            "127.0.0.1:3478".parse().unwrap(),
            Transport::Udp,
            &ServerContext::default(),
            TEST_SOFTWARE,
        )
        .unwrap();
        match decision {
            Decision::Respond(response) => {
                let msg_type = u16::from_be_bytes([response[0], response[1]]);
                // 0x0113 = Allocate Error Response, not a Binding error.
                assert_eq!(msg_type, 0x0113);
                assert_eq!(
                    protocol::message_method(msg_type),
                    protocol::message_method(0x0003)
                );
            }
            Decision::Ignore(reason) => panic!("expected an error response, got ignore: {reason}"),
            Decision::RespondFrom { .. } => panic!("error responses never change socket"),
            Decision::Bind { .. } | Decision::BoundRemote { .. } => {
                panic!("plain Binding never binds a data connection")
            }
        }
    }

    #[test]
    fn indication_is_ignored() {
        // Binding Indication: class 0b01 on method 0x001 → type 0x0011.
        let mut request = binding_request([0x77; 12]);
        request[0..2].copy_from_slice(&0x0011_u16.to_be_bytes());

        let decision = decide(
            &request,
            "127.0.0.1:1234".parse().unwrap(),
            "127.0.0.1:3478".parse().unwrap(),
            Transport::Udp,
            &ServerContext::default(),
            TEST_SOFTWARE,
        )
        .unwrap();
        assert!(matches!(decision, Decision::Ignore(_)));
    }

    #[tokio::test]
    async fn ipv6_listener_does_not_steal_the_ipv4_port() {
        let Ok(_probe) = udp_socket("[::]:0".parse().unwrap()) else {
            // IPv6 不可用的环境（部分 CI 容器）跳过。
            return;
        };
        let ipv4 = udp_socket("0.0.0.0:0".parse().unwrap()).unwrap();
        let port = ipv4.local_addr().unwrap().port();
        let ipv6 = udp_socket(SocketAddr::from((std::net::Ipv6Addr::UNSPECIFIED, port)));
        assert!(
            ipv6.is_ok(),
            "v6-only bind must coexist with the IPv4 wildcard: {:?}",
            ipv6.err()
        );
    }

    // ---------- RFC 5780 ----------

    #[tokio::test]
    async fn rfc5780_answers_with_origin_and_other_address() {
        let Some(rig) = Rig::start().await else {
            return;
        };
        let (response, from) = rig.exchange(rig.plan.primary, None).await;

        // No CHANGE-REQUEST: the reply leaves from the socket it arrived on...
        assert_eq!(from, rig.plan.primary);
        let message = protocol::parse(&response).unwrap();
        // ...RESPONSE-ORIGIN says so, OTHER-ADDRESS is the other IP + other port,
        // and XOR-MAPPED-ADDRESS is still the client.
        assert_eq!(
            response_addresses(&message),
            (
                Some(rig.plan.primary),
                Some(SocketAddr::new(rig.plan.other_ip, rig.plan.other_port))
            )
        );
        assert_binding_success(&response, TEST_TRANSACTION, rig.client_address());
        // RFC 5780 §6.1: MAPPED-ADDRESS is mandatory next to
        // XOR-MAPPED-ADDRESS in a NAT behaviour discovery response.
        let mapped = protocol::attributes(message.body)
            .find(|attribute| attribute.attr_type == protocol::ATTR_MAPPED_ADDRESS)
            .expect("MAPPED-ADDRESS in an RFC 5780 response");
        assert_eq!(
            protocol::decode_address_value(mapped.value),
            Some(rig.client_address())
        );
    }

    #[tokio::test]
    async fn rfc5780_change_port_answers_from_the_other_port() {
        let Some(rig) = Rig::start().await else {
            return;
        };
        let (response, from) = rig
            .exchange(rig.plan.primary, Some(protocol::CHANGE_PORT))
            .await;

        // RFC 5780 Test II: same IP, other port — asserted on the datagram's
        // *source* address, not on anything inside the message.
        assert_eq!(from.ip(), rig.plan.primary.ip());
        assert_eq!(from.port(), rig.plan.other_port);

        let message = protocol::parse(&response).unwrap();
        assert_eq!(
            response_addresses(&message),
            (
                Some(from),
                Some(SocketAddr::new(rig.plan.other_ip, rig.plan.primary.port()))
            ),
            "RESPONSE-ORIGIN names the socket that answered, OTHER-ADDRESS the diagonal"
        );
        assert_binding_success(&response, TEST_TRANSACTION, rig.client_address());
    }

    #[tokio::test]
    async fn rfc5780_change_ip_answers_from_the_other_ip() {
        let Some(rig) = Rig::start().await else {
            return;
        };
        let (response, from) = rig
            .exchange(rig.plan.primary, Some(protocol::CHANGE_IP))
            .await;

        // RFC 5780 Test III: other IP, same port.
        assert_eq!(
            from,
            SocketAddr::new(rig.plan.other_ip, rig.plan.primary.port())
        );
        let message = protocol::parse(&response).unwrap();
        assert_eq!(
            response_addresses(&message),
            (
                Some(from),
                Some(SocketAddr::new(rig.plan.primary.ip(), rig.plan.other_port))
            )
        );
        assert_binding_success(&response, TEST_TRANSACTION, rig.client_address());
    }

    #[tokio::test]
    async fn rfc5780_change_both_answers_from_the_diagonal_socket() {
        let Some(rig) = Rig::start().await else {
            return;
        };
        let (response, from) = rig
            .exchange(
                rig.plan.primary,
                Some(protocol::CHANGE_IP | protocol::CHANGE_PORT),
            )
            .await;

        // RFC 5780 Test IV: other IP *and* other port.
        assert_eq!(
            from,
            SocketAddr::new(rig.plan.other_ip, rig.plan.other_port)
        );
        let message = protocol::parse(&response).unwrap();
        assert_eq!(
            response_addresses(&message),
            (Some(from), Some(rig.plan.primary))
        );
        assert_binding_success(&response, TEST_TRANSACTION, rig.client_address());
    }

    #[tokio::test]
    async fn rfc5780_entering_on_the_other_address_still_reports_a_useful_pair() {
        let Some(rig) = Rig::start().await else {
            return;
        };
        let entry = SocketAddr::new(rig.plan.other_ip, rig.plan.other_port);
        let (response, from) = rig.exchange(entry, None).await;

        // A client that probed the "other" address must not be told "the other
        // address is the one you just used"; the pair flips back to primary.
        assert_eq!(from, entry);
        let message = protocol::parse(&response).unwrap();
        assert_eq!(
            response_addresses(&message),
            (Some(entry), Some(rig.plan.primary))
        );
    }

    #[tokio::test]
    async fn udp_change_request_moves_the_answer_to_the_addressed_socket() {
        let context = rfc5780_context();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let cases = [
            (0, local),
            (protocol::CHANGE_PORT, "127.0.0.1:3479".parse().unwrap()),
            (protocol::CHANGE_IP, "127.0.0.2:3478".parse().unwrap()),
            (
                protocol::CHANGE_IP | protocol::CHANGE_PORT,
                "127.0.0.2:3479".parse().unwrap(),
            ),
        ];
        for (flags, expected) in cases {
            let request = change_request([0x43; 12], flags);
            let decision = decide(
                &request,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap();
            match decision {
                Decision::Respond(_) if flags == 0 => {}
                Decision::RespondFrom { from, .. } => {
                    assert_eq!(from, expected, "flags {flags:#x}")
                }
                other => panic!("flags {flags:#x}: expected a response, got {other:?}"),
            }
        }
    }

    // ---------- 多地址 + RFC 5780（生产用例：primary / alt / 普通 v4 / 通配 v6） ----------

    /// 生产形态的回环映射（测试里不碰 `10.254.x`）：
    ///
    /// | 生产地址 | 测试地址 | 角色 |
    /// | --- | --- | --- |
    /// | `192.0.2.5` | `127.0.0.1` | 5780 primary：**唯一**处理 `CHANGE-REQUEST` |
    /// | `192.0.2.7` | `127.0.0.2` | alt：只在四 socket 计划内被选中回包，不主动做 discovery |
    /// | `192.0.2.8` | `127.0.0.3` | 普通 v4 `--listen`：只做 RFC 5389 |
    /// | `[::]` | `[::]`（客户端打 `[::1]`） | 普通 v6 `--listen-v6`：只做 RFC 5389 |
    ///
    /// 127.0.0.0/8 在 Linux 上整段可用；沙箱/CI 容器里绑不上 `.2`/`.3`/`[::]` 时按现有
    /// `Rig` 的做法跳过（环境能力问题，不是被测代码的错误）。
    fn loopback_plan(port: u16) -> Option<rfc5780::Plan> {
        Some(rfc5780::Plan::new(
            SocketAddr::from(([127, 0, 0, 1], port)),
            "127.0.0.2".parse().ok()?,
            port.checked_add(1)?,
        ))
    }

    async fn free_udp_port() -> Option<u16> {
        let probe = udp_socket("127.0.0.1:0".parse().ok()?).ok()?;
        let port = probe.local_addr().ok()?.port();
        drop(probe);
        Some(port)
    }

    /// 绑一套「多地址 + RFC 5780」的服务（UDP + TCP）并 spawn 监听任务。
    ///
    /// 返回 `None` = 环境绑不了这些地址（没有 127.0.0.3 别名 / 没有 IPv6 回环），
    /// 调用方直接跳过。任务持有 socket，函数返回后服务仍在跑。
    async fn spawn_multi_address_server(
        addresses: &[SocketAddr],
        plan: rfc5780::Plan,
    ) -> Option<()> {
        let bound = match bind(addresses, Some(plan), None, true, true) {
            Ok(bound) => bound,
            Err(error) => {
                eprintln!("skipping multi-address test: cannot bind: {error}");
                return None;
            }
        };
        let context = Arc::new(ServerContext {
            federation: Default::default(),
            plan: Some(plan),
            udp: bound.udp.clone(),
            mapped_address: false,
            rfc3489_compat: false,
            hide_software: false,
            respond_fingerprint: false,
            admission: None,
            fingerprint: None,
            alternate_server: None,
            alternate_allow_anonymous: false,
            auth: None,

            allow_anonymous_stun: false,
            no_stun: false,
        });
        let stats = Arc::new(ServerStats::default());
        for (_, socket) in bound.udp {
            tokio::spawn(serve_udp(
                socket,
                context.clone(),
                Arc::from(TEST_SOFTWARE),
                stats.clone(),
            ));
        }
        for (_, listener) in bound.tcp {
            tokio::spawn(serve_tcp(
                listener,
                context.clone(),
                Arc::from(TEST_SOFTWARE),
                stats.clone(),
            ));
        }
        Some(())
    }

    /// 未 connect 的 v4 UDP 客户端：能从任意回环源地址收包（CHANGE-REQUEST 会换源）。
    async fn udp_client() -> Option<UdpSocket> {
        UdpSocket::bind("127.0.0.1:0").await.ok()
    }

    async fn udp_exchange(
        client: &UdpSocket,
        target: SocketAddr,
        request: &[u8],
    ) -> (Vec<u8>, SocketAddr) {
        client.send_to(request, target).await.unwrap();
        let mut buffer = [0_u8; 2048];
        let (len, from) =
            tokio::time::timeout(Duration::from_secs(5), client.recv_from(&mut buffer))
                .await
                .expect("multi-address response timed out")
                .unwrap();
        (buffer[..len].to_vec(), from)
    }

    /// 在一条 TCP 连接上发一条 STUN 请求并读回一整帧（RFC 5389 §7.2.2 分帧）。
    async fn tcp_round_trip(stream: &mut TcpStream, request: &[u8]) -> Vec<u8> {
        stream.write_all(request).await.unwrap();
        let mut header = [0_u8; HEADER_LEN];
        tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut header))
            .await
            .expect("TCP response timed out")
            .unwrap();
        let length = usize::from(u16::from_be_bytes([header[2], header[3]]));
        let mut response = vec![0_u8; HEADER_LEN + length];
        response[..HEADER_LEN].copy_from_slice(&header);
        stream
            .read_exact(&mut response[HEADER_LEN..])
            .await
            .unwrap();
        response
    }

    /// 生产用例 1：primary 是唯一处理 CHANGE-REQUEST 的地址，三种组合都换对源，
    /// 且响应带 `RESPONSE-ORIGIN`（= 真实回包源，生产上是私网地址）+ `OTHER-ADDRESS`。
    #[tokio::test]
    async fn primary_socket_serves_all_three_change_request_combinations() {
        let Some(port) = free_udp_port().await else {
            return;
        };
        let Some(plan) = loopback_plan(port) else {
            return;
        };
        let plain = SocketAddr::from(([127, 0, 0, 3], port));
        if spawn_multi_address_server(&[plan.primary, plain], plan)
            .await
            .is_none()
        {
            return;
        }
        let Some(client) = udp_client().await else {
            return;
        };

        // 0x02 = 换端口、0x04 = 换 IP、0x06 = 两者（RFC 5780 §7.2 的 A/B 位）。
        for (flags, from_expected, other_expected) in [
            (
                protocol::CHANGE_PORT,
                SocketAddr::new(plan.primary.ip(), plan.other_port),
                SocketAddr::new(plan.other_ip, plan.primary.port()),
            ),
            (
                protocol::CHANGE_IP,
                SocketAddr::new(plan.other_ip, plan.primary.port()),
                SocketAddr::new(plan.primary.ip(), plan.other_port),
            ),
            (
                protocol::CHANGE_IP | protocol::CHANGE_PORT,
                SocketAddr::new(plan.other_ip, plan.other_port),
                plan.primary,
            ),
        ] {
            let (response, from) = udp_exchange(
                &client,
                plan.primary,
                &change_request(TEST_TRANSACTION, flags),
            )
            .await;
            assert_eq!(from, from_expected, "flags {flags:#04x}: 回包源");
            let message = protocol::parse(&response).unwrap();
            assert_eq!(
                response_addresses(&message),
                (Some(from), Some(other_expected)),
                "flags {flags:#04x}: RESPONSE-ORIGIN / OTHER-ADDRESS"
            );
            // RESPONSE-ORIGIN 语义：**发响应那个 socket 的地址**（生产上是私网地址，
            // 客户端侧做 1:1 NAT 映射），不是 EIP/公网地址。
            assert_eq!(
                response_addresses(&message).0,
                Some(from),
                "flags {flags:#04x}: RESPONSE-ORIGIN 必须等于真实回包源"
            );
        }
    }

    /// 生产用例 2：alt 地址本身也是四 socket 之一 —— 直接打它会得到 5780 应答
    /// （`RESPONSE-ORIGIN` = alt，`OTHER-ADDRESS` = 对角地址），但它不会「主动」改变源：
    /// 不带 CHANGE-REQUEST 时仍从 alt 回。
    #[tokio::test]
    async fn alt_socket_answers_inside_the_plan_without_being_a_discovery_entry() {
        let Some(port) = free_udp_port().await else {
            return;
        };
        let Some(plan) = loopback_plan(port) else {
            return;
        };
        let plain = SocketAddr::from(([127, 0, 0, 3], port));
        if spawn_multi_address_server(&[plan.primary, plain], plan)
            .await
            .is_none()
        {
            return;
        }
        let Some(client) = udp_client().await else {
            return;
        };

        let alt = SocketAddr::new(plan.other_ip, plan.primary.port());
        let (response, from) = udp_exchange(&client, alt, &binding_request(TEST_TRANSACTION)).await;
        assert_eq!(from, alt, "没有 CHANGE-REQUEST 时不能换源");
        let message = protocol::parse(&response).unwrap();
        assert_eq!(
            response_addresses(&message),
            (
                Some(alt),
                Some(SocketAddr::new(plan.primary.ip(), plan.other_port))
            ),
            "从 alt 进来时 OTHER-ADDRESS 应是 primary 的换端口地址"
        );

        // alt 也只在计划内换：0x06 → 对角 socket（primary.ip + other_port）。
        let (response, from) = udp_exchange(
            &client,
            alt,
            &change_request(
                TEST_TRANSACTION,
                protocol::CHANGE_IP | protocol::CHANGE_PORT,
            ),
        )
        .await;
        assert_eq!(
            from,
            SocketAddr::new(plan.primary.ip(), plan.other_port),
            "alt 上的 CHANGE-REQUEST 也必须留在四 socket 计划内"
        );
        let message = protocol::parse(&response).unwrap();
        assert_eq!(response_addresses(&message), (Some(from), Some(alt)));
    }

    /// 生产用例 3：普通 v4 `--listen`（`.8` / 测试 `.3`）只做 5389 ——
    /// `CHANGE-REQUEST` 被忽略（回包源不变），且**绝不**带 `RESPONSE-ORIGIN`/`OTHER-ADDRESS`。
    #[tokio::test]
    async fn plain_v4_listen_answers_plain_binding_only() {
        let Some(port) = free_udp_port().await else {
            return;
        };
        let Some(plan) = loopback_plan(port) else {
            return;
        };
        let plain = SocketAddr::from(([127, 0, 0, 3], port));
        if spawn_multi_address_server(&[plan.primary, plain], plan)
            .await
            .is_none()
        {
            return;
        }
        let Some(client) = udp_client().await else {
            return;
        };

        for flags in [
            None,
            Some(protocol::CHANGE_PORT),
            Some(protocol::CHANGE_IP),
            Some(protocol::CHANGE_IP | protocol::CHANGE_PORT),
        ] {
            let request = match flags {
                Some(flags) => change_request(TEST_TRANSACTION, flags),
                None => binding_request(TEST_TRANSACTION),
            };
            let (response, from) = udp_exchange(&client, plain, &request).await;
            assert_eq!(
                from, plain,
                "普通 socket 必须从原 socket 回包（flags {flags:?}）"
            );
            match flags {
                None => {
                    let message = protocol::parse(&response).unwrap();
                    assert_eq!(
                        response_addresses(&message),
                        (None, None),
                        "普通 socket 不得带 RESPONSE-ORIGIN/OTHER-ADDRESS"
                    );
                    assert_binding_success(
                        &response,
                        TEST_TRANSACTION,
                        client.local_addr().unwrap(),
                    );
                }
                Some(_) => {
                    // RFC 5780 §6: CHANGE-REQUEST on a socket without a second
                    // address/port is answered with 420 + UNKNOWN-ATTRIBUTES
                    // listing CHANGE-REQUEST (0x0003), not silently ignored.
                    let (code, unknown) = error_details(&response);
                    assert_eq!(code, 420, "flags {flags:?}");
                    assert_eq!(unknown, vec![0x00, 0x03], "flags {flags:?}");
                }
            }
        }
    }

    /// 生产用例 4 + 5（v6 部分）：`--listen-v6 [::]` 是普通 v6 监听 ——
    /// UDP/TCP 都只回普通 Binding，且**绝不能**出现 v4 的 `RESPONSE-ORIGIN`/`OTHER-ADDRESS`
    /// （把 v4 计划算到 v6 local 上就是协议错误）。TCP 上的 `CHANGE-REQUEST` 一并忽略。
    #[tokio::test]
    async fn wildcard_v6_listen_stays_plain_when_rfc5780_is_on() {
        let Some(port) = free_udp_port().await else {
            return;
        };
        let Some(plan) = loopback_plan(port) else {
            return;
        };
        let v6_wildcard = SocketAddr::from((std::net::Ipv6Addr::UNSPECIFIED, port));
        let v6_target = SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, port));
        if spawn_multi_address_server(&[plan.primary, v6_wildcard], plan)
            .await
            .is_none()
        {
            return;
        }

        // --- UDP：socket 绑的是 `[::]`，客户端打 `[::1]:P`，回包源就是 `[::1]:P`。
        let client = match UdpSocket::bind("[::1]:0").await {
            Ok(client) => client,
            Err(error) => {
                eprintln!("skipping wildcard-v6 UDP half: no IPv6 client socket: {error}");
                return;
            }
        };
        let transaction_id = [0x6b; 12];
        let (response, from) =
            udp_exchange(&client, v6_target, &binding_request(transaction_id)).await;
        assert_eq!(from, v6_target);
        let message = protocol::parse(&response).unwrap();
        assert_eq!(
            response_addresses(&message),
            (None, None),
            "v6 socket 不得带 5780 属性（尤其不能出现 v4 的 RESPONSE-ORIGIN/OTHER-ADDRESS）"
        );
        assert_binding_success(&response, transaction_id, client.local_addr().unwrap());
        let xor = protocol::attributes(message.body)
            .find(|attribute| attribute.attr_type == ATTR_XOR_MAPPED_ADDRESS)
            .expect("XOR-MAPPED-ADDRESS");
        assert_eq!(
            xor.value[1], 0x02,
            "地址族必须是 IPv6：证明请求真的落在 [::] 这个 v6 socket 上"
        );

        // --- TCP：同一条连接上普通 Binding 与 CHANGE-REQUEST 都只得到普通响应。
        let mut stream = match TcpStream::connect(v6_target).await {
            Ok(stream) => stream,
            Err(error) => {
                eprintln!("skipping wildcard-v6 TCP half: {error}");
                return;
            }
        };
        let response = tcp_round_trip(&mut stream, &binding_request([0x6c; 12])).await;
        assert_binding_success(&response, [0x6c; 12], stream.local_addr().unwrap());
        assert_eq!(
            response_addresses(&protocol::parse(&response).unwrap()),
            (None, None),
            "v6 TCP 的普通 Binding 不得带 5780 属性"
        );
        let response = tcp_round_trip(
            &mut stream,
            &change_request([0x6d; 12], protocol::CHANGE_IP | protocol::CHANGE_PORT),
        )
        .await;
        assert_binding_success(&response, [0x6d; 12], stream.local_addr().unwrap());
        assert_eq!(
            response_addresses(&protocol::parse(&response).unwrap()),
            (None, None),
            "TCP 上的 CHANGE-REQUEST 必须忽略（状态不变，别退化）"
        );
    }

    /// 生产用例 5（v4 部分）：`--tcp` 在**全部**监听上生效（含普通 `.8`）。
    /// TCP 上 `CHANGE-REQUEST` 一律忽略，仍在原连接上应答；plan socket 的 TCP
    /// 响应仍带 5780 属性（`RESPONSE-ORIGIN` = 该 listener 的地址）。
    #[tokio::test]
    async fn tcp_plain_sockets_answer_bindings_and_ignore_change_request() {
        let Some(port) = free_udp_port().await else {
            return;
        };
        let Some(plan) = loopback_plan(port) else {
            return;
        };
        let plain = SocketAddr::from(([127, 0, 0, 3], port));
        if spawn_multi_address_server(&[plan.primary, plain], plan)
            .await
            .is_none()
        {
            return;
        }

        // 普通地址上的 TCP：binding 与 CHANGE-REQUEST 都只得到普通响应。
        let mut stream = TcpStream::connect(plain)
            .await
            .expect("--tcp 必须在普通 --listen 地址上也监听");
        let response = tcp_round_trip(&mut stream, &binding_request([0x71; 12])).await;
        assert_binding_success(&response, [0x71; 12], stream.local_addr().unwrap());
        assert_eq!(
            response_addresses(&protocol::parse(&response).unwrap()),
            (None, None)
        );
        let response = tcp_round_trip(
            &mut stream,
            &change_request([0x72; 12], protocol::CHANGE_IP | protocol::CHANGE_PORT),
        )
        .await;
        assert_binding_success(&response, [0x72; 12], stream.local_addr().unwrap());
        assert_eq!(
            response_addresses(&protocol::parse(&response).unwrap()),
            (None, None),
            "TCP 普通 socket 上的 CHANGE-REQUEST 必须忽略"
        );

        // plan socket 上的 TCP：仍带 5780 属性，但 ROT 不会换连接（respond in-band）。
        let mut stream = TcpStream::connect(plan.primary)
            .await
            .expect("primary 上也必须有 TCP listener");
        let response = tcp_round_trip(
            &mut stream,
            &change_request([0x73; 12], protocol::CHANGE_IP | protocol::CHANGE_PORT),
        )
        .await;
        assert_binding_success(&response, [0x73; 12], stream.local_addr().unwrap());
        assert_eq!(
            response_addresses(&protocol::parse(&response).unwrap()),
            (
                Some(plan.primary),
                Some(SocketAddr::new(plan.other_ip, plan.other_port))
            ),
            "TCP 上 5780 属性仍是这套 listener 的地址对"
        );
    }

    #[tokio::test]
    async fn tcp_four_rfc5780_listeners_are_reachable_and_other_address_works() {
        let Some(port) = free_udp_port().await else {
            return;
        };
        let Some(plan) = loopback_plan(port) else {
            return;
        };
        if spawn_multi_address_server(&[plan.primary], plan)
            .await
            .is_none()
        {
            return;
        }

        // RFC 5780 §3.1 allows the mapping tests over TCP too; binding all four
        // transport addresses makes the OTHER-ADDRESS emitted on a TCP Binding
        // response actually reachable (a client that follows it must not get
        // ConnectionRefused).
        for (index, address) in plan.tcp_listeners().into_iter().enumerate() {
            let mut stream = TcpStream::connect(address)
                .await
                .unwrap_or_else(|error| panic!("TCP listener {address} unreachable: {error}"));
            let transaction_id = [0x7c_u8.wrapping_add(index as u8); 12];
            let response = tcp_round_trip(&mut stream, &binding_request(transaction_id)).await;
            assert_binding_success(&response, transaction_id, stream.local_addr().unwrap());
            let message = protocol::parse(&response).unwrap();
            assert_eq!(
                response_addresses(&message),
                (Some(address), Some(plan.other_of(address))),
                "TCP {address}: RESPONSE-ORIGIN / OTHER-ADDRESS"
            );
            // The OTHER-ADDRESS this response advertises is itself listening.
            let other = plan.other_of(address);
            let mut other_stream = TcpStream::connect(other)
                .await
                .unwrap_or_else(|error| panic!("TCP OTHER-ADDRESS {other} unreachable: {error}"));
            let response = tcp_round_trip(
                &mut other_stream,
                &binding_request([0x7d_u8.wrapping_add(index as u8); 12]),
            )
            .await;
            assert_binding_success(
                &response,
                [0x7d_u8.wrapping_add(index as u8); 12],
                other_stream.local_addr().unwrap(),
            );
        }
    }

    #[tokio::test]
    async fn bind_dedupes_plan_sockets_listed_again_as_listen_addresses() {
        let probe = match udp_socket("127.0.0.1:0".parse().unwrap()) {
            Ok(probe) => probe,
            Err(_) => return,
        };
        let port = probe.local_addr().unwrap().port();
        drop(probe);

        let primary = SocketAddr::from(([127, 0, 0, 1], port));
        let alt_ip: IpAddr = "127.0.0.2".parse().unwrap();
        let other_port = match port.checked_add(1) {
            Some(other_port) => other_port,
            None => return,
        };
        let plan = rfc5780::Plan::new(primary, alt_ip, other_port);
        // 把 alt socket（`.2:P`，同时是 TCP listener）再写进 --listen：它已在
        // plan 里，bind() 必须跳过，否则第二次 bind 会 `Address in use`。
        let addresses = [primary, SocketAddr::new(alt_ip, port)];
        let bound = match bind(&addresses, Some(plan), None, true, true) {
            Ok(bound) => bound,
            Err(error) => {
                eprintln!("skipping bind-dedupe test: cannot bind: {error}");
                return;
            }
        };
        assert_eq!(bound.udp.len(), 4, "四 socket，多余地址全部去重");
        assert_eq!(
            bound.tcp.len(),
            4,
            "TCP = plan.tcp_listeners()（两 IP × 两端口），去重后仍是 4"
        );
        let mut udp: Vec<SocketAddr> = bound.udp.iter().map(|(local, _)| *local).collect();
        udp.sort_unstable();
        udp.dedup();
        assert_eq!(udp.len(), 4, "没有地址被绑两次");
    }

    #[tokio::test]
    async fn alt_listen_without_tcp_binds_udp_only() {
        let probe = match udp_socket("127.0.0.1:0".parse().unwrap()) {
            Ok(probe) => probe,
            Err(_) => return,
        };
        let port = probe.local_addr().unwrap().port();
        drop(probe);

        let primary = SocketAddr::from(([127, 0, 0, 1], port));
        let alt_ip: IpAddr = "127.0.0.2".parse().unwrap();
        let Some(other_port) = port.checked_add(1) else {
            return;
        };
        let plan = rfc5780::Plan::new(primary, alt_ip, other_port);
        let bound = match bind(&[primary], Some(plan), None, false, true) {
            Ok(bound) => bound,
            Err(error) => {
                eprintln!("skipping alt-listen-udp-only test: cannot bind: {error}");
                return;
            }
        };
        assert_eq!(
            bound.udp.len(),
            4,
            "RFC 5780 still binds all four UDP sockets"
        );
        assert!(
            bound.tcp.is_empty(),
            "--alt-listen without --tcp must not bind TCP listeners"
        );
    }

    #[tokio::test]
    async fn tcp_ignores_change_request_and_answers_on_the_same_connection() {
        let context = rfc5780_context();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        let request = change_request([0x42; 12], protocol::CHANGE_IP | protocol::CHANGE_PORT);

        let decision = decide(
            &request,
            "127.0.0.1:5000".parse().unwrap(),
            local,
            Transport::Tcp,
            &context,
            TEST_SOFTWARE,
        )
        .unwrap();
        match decision {
            Decision::Respond(response) => {
                let message = protocol::parse(&response).unwrap();
                assert_eq!(
                    response_addresses(&message),
                    (Some(local), Some("127.0.0.2:3479".parse().unwrap()))
                );
            }
            other => panic!("TCP must answer in-band, got {other:?}"),
        }
    }

    #[test]
    fn federated_tcp_binding_omits_rfc5780_attributes_while_udp_keeps_them() {
        let context = ServerContext {
            federation: OnceLock::new(),
            plan: None,
            ..ServerContext::default()
        };
        context.set_federation(rfc5780::FederationPlan {
            instance_id: "a".to_string(),
            self_ip: Ipv4Addr::new(127, 0, 0, 1),
            listen_port: 3478,
            alt_port: 3479,
            successor: rfc5780::FederationMember {
                id: "b".to_string(),
                ip: Ipv4Addr::new(127, 0, 0, 2),
            },
            predecessor: rfc5780::FederationMember {
                id: "b".to_string(),
                ip: Ipv4Addr::new(127, 0, 0, 2),
            },
        });
        let peer: SocketAddr = "127.0.0.1:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();

        let tcp = decide(
            &binding_request([0x46; 12]),
            peer,
            local,
            Transport::Tcp,
            &context,
            TEST_SOFTWARE,
        )
        .unwrap();
        match tcp {
            Decision::Respond(response) => {
                let message = protocol::parse(&response).unwrap();
                assert_eq!(
                    response_addresses(&message),
                    (None, None),
                    "federated TCP Binding is UDP-only and must omit RFC 5780 attributes"
                );
            }
            other => panic!("TCP must answer in-band, got {other:?}"),
        }

        let udp = decide(
            &binding_request([0x47; 12]),
            peer,
            local,
            Transport::Udp,
            &context,
            TEST_SOFTWARE,
        )
        .unwrap();
        match udp {
            Decision::Respond(response) => {
                let message = protocol::parse(&response).unwrap();
                assert_eq!(
                    response_addresses(&message),
                    (Some(local), Some("127.0.0.2:3479".parse().unwrap()))
                );
            }
            other => panic!("UDP must answer in-band, got {other:?}"),
        }
    }

    #[test]
    fn udp_without_rfc5780_adds_no_attributes() {
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let decision = decide(
            &binding_request([0x45; 12]),
            peer,
            "127.0.0.1:3478".parse().unwrap(),
            Transport::Udp,
            &ServerContext::default(),
            TEST_SOFTWARE,
        )
        .unwrap();
        match decision {
            Decision::Respond(response) => {
                let message = protocol::parse(&response).unwrap();
                assert_eq!(response_addresses(&message), (None, None));
            }
            other => panic!("expected a response, got {other:?}"),
        }
    }

    // ---------- 合规包（420 / MAPPED-ADDRESS / PADDING / RESPONSE-PORT） ----------

    /// `binding_request` plus the given `(type, value)` attributes.
    fn request_with_attributes(transaction_id: [u8; 12], attributes: &[(u16, &[u8])]) -> Vec<u8> {
        let mut bytes = binding_request(transaction_id);
        let mut body = Vec::new();
        for (attr_type, value) in attributes {
            body.extend_from_slice(&attr_type.to_be_bytes());
            body.extend_from_slice(&(value.len() as u16).to_be_bytes());
            body.extend_from_slice(value);
            body.resize(body.len().div_ceil(4) * 4, 0);
        }
        bytes[2..4].copy_from_slice(&(body.len() as u16).to_be_bytes());
        bytes.extend_from_slice(&body);
        bytes
    }

    /// `binding_request` plus one attribute carrying `value`.
    fn request_with_attribute(transaction_id: [u8; 12], attr_type: u16, value: &[u8]) -> Vec<u8> {
        request_with_attributes(transaction_id, &[(attr_type, value)])
    }

    /// Attribute types of a response, in wire order.
    fn attribute_types(response: &[u8]) -> Vec<u16> {
        let message = protocol::parse(response).expect("response must parse");
        protocol::attributes(message.body)
            .map(|attribute| attribute.attr_type)
            .collect()
    }

    /// `(error code, UNKNOWN-ATTRIBUTES value)` of an error response.
    fn error_details(response: &[u8]) -> (u16, Vec<u8>) {
        let message = protocol::parse(response).expect("error response must parse");
        assert_eq!(
            protocol::message_class(message.msg_type),
            MessageClass::ErrorResponse
        );
        let error = protocol::attributes(message.body)
            .find(|attribute| attribute.attr_type == protocol::ATTR_ERROR_CODE)
            .expect("ERROR-CODE");
        let code = u16::from(error.value[2]) * 100 + u16::from(error.value[3]);
        let unknown = protocol::attributes(message.body)
            .find(|attribute| attribute.attr_type == protocol::ATTR_UNKNOWN_ATTRIBUTES)
            .map(|attribute| attribute.value.to_vec())
            .unwrap_or_default();
        (code, unknown)
    }

    #[test]
    fn unknown_comprehension_required_attribute_gets_a_420() {
        // RFC 5389 §7.3.1: an attribute we do not implement must be refused, and
        // RFC 5389 §15.9 says the response carries the offending type.
        let request = request_with_attribute([0x71; 12], 0x0033, &[0xde, 0xad, 0xbe, 0xef]);
        let decision = decide(
            &request,
            "198.51.100.9:5000".parse().unwrap(),
            "127.0.0.1:3478".parse().unwrap(),
            Transport::Udp,
            &ServerContext::default(),
            TEST_SOFTWARE,
        )
        .unwrap();
        match decision {
            Decision::Respond(response) => {
                assert_eq!(
                    u16::from_be_bytes([response[0], response[1]]),
                    protocol::BINDING_ERROR_RESPONSE
                );
                let (code, list) = error_details(&response);
                assert_eq!(code, 420);
                // RFC 5389 §15.9: one 16-bit type per unknown attribute, no
                // repeated entry (the alignment padding lives outside the value).
                assert_eq!(list, vec![0x00, 0x33]);
            }
            other => panic!("expected a 420, got {other:?}"),
        }
    }

    #[test]
    fn unknown_attributes_only_apply_to_binding_requests() {
        // An indication is never answered, even carrying an unknown attribute.
        let mut indication = request_with_attribute([0x74; 12], 0x0033, &[0; 4]);
        indication[0..2].copy_from_slice(&0x0011_u16.to_be_bytes());
        let decision = decide(
            &indication,
            "198.51.100.9:5000".parse().unwrap(),
            "127.0.0.1:3478".parse().unwrap(),
            Transport::Udp,
            &ServerContext::default(),
            TEST_SOFTWARE,
        )
        .unwrap();
        assert!(matches!(decision, Decision::Ignore(_)));

        // An unimplemented method keeps its 400 — the 420 check runs only after
        // the method is known to be Binding, so existing behaviour is unchanged.
        let mut allocate = request_with_attribute([0x75; 12], 0x0033, &[0; 4]);
        allocate[0..2].copy_from_slice(&0x0003_u16.to_be_bytes());
        let decision = decide(
            &allocate,
            "198.51.100.9:5000".parse().unwrap(),
            "127.0.0.1:3478".parse().unwrap(),
            Transport::Udp,
            &ServerContext::default(),
            TEST_SOFTWARE,
        )
        .unwrap();
        match decision {
            Decision::Respond(response) => {
                let (code, list) = error_details(&response);
                assert_eq!(code, 400);
                assert!(list.is_empty(), "a 400 must not carry UNKNOWN-ATTRIBUTES");
            }
            other => panic!("expected a 400, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn change_request_without_a_plan_or_on_a_plain_socket_gets_420() {
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let request = change_request(TEST_TRANSACTION, protocol::CHANGE_IP);

        // No RFC 5780 plan at all: the change cannot be honoured -> 420 +
        // UNKNOWN-ATTRIBUTES listing CHANGE-REQUEST (0x0003).
        match decide(
            &request,
            peer,
            "127.0.0.1:3478".parse().unwrap(),
            Transport::Udp,
            &ServerContext::default(),
            TEST_SOFTWARE,
        )
        .unwrap()
        {
            Decision::Respond(response) => {
                let (code, unknown) = error_details(&response);
                assert_eq!(code, 420);
                assert_eq!(unknown, vec![0x00, 0x03]);
            }
            other => panic!("expected a 420, got {other:?}"),
        }

        // A plan exists, but the request arrived on a plain `--listen` socket
        // that is not one of the four plan sockets: same 420.
        let context = rfc5780_context();
        match decide(
            &request,
            peer,
            "127.0.0.3:3478".parse().unwrap(),
            Transport::Udp,
            &context,
            TEST_SOFTWARE,
        )
        .unwrap()
        {
            Decision::Respond(response) => {
                let (code, unknown) = error_details(&response);
                assert_eq!(code, 420);
                assert_eq!(unknown, vec![0x00, 0x03]);
            }
            other => panic!("expected a 420 on a non-plan socket, got {other:?}"),
        }

        // A federated instance's non-ring local address is not a federation
        // socket either.
        let federated = ServerContext {
            plan: None,
            federation: OnceLock::new(),
            ..ServerContext::default()
        };
        federated.set_federation(rfc5780::FederationPlan {
            instance_id: "a".to_string(),
            self_ip: Ipv4Addr::new(127, 0, 0, 1),
            listen_port: 3478,
            alt_port: 3479,
            successor: rfc5780::FederationMember {
                id: "b".to_string(),
                ip: Ipv4Addr::new(127, 0, 0, 2),
            },
            predecessor: rfc5780::FederationMember {
                id: "b".to_string(),
                ip: Ipv4Addr::new(127, 0, 0, 2),
            },
        });
        match decide(
            &request,
            peer,
            "127.0.0.9:3478".parse().unwrap(),
            Transport::Udp,
            &federated,
            TEST_SOFTWARE,
        )
        .unwrap()
        {
            Decision::Respond(response) => assert_eq!(error_details(&response).0, 420),
            other => panic!("expected a 420 for a non-ring federated socket, got {other:?}"),
        }

        // A request carrying both CHANGE-REQUEST and another unknown
        // comprehension-required attribute lists both in one 420.
        let combined = request_with_attributes(
            TEST_TRANSACTION,
            &[
                (
                    protocol::ATTR_CHANGE_REQUEST,
                    &protocol::CHANGE_PORT.to_be_bytes(),
                ),
                (0x0033, b"\xde\xad"),
            ],
        );
        match decide(
            &combined,
            peer,
            "127.0.0.1:3478".parse().unwrap(),
            Transport::Udp,
            &ServerContext::default(),
            TEST_SOFTWARE,
        )
        .unwrap()
        {
            Decision::Respond(response) => {
                let (code, unknown) = error_details(&response);
                assert_eq!(code, 420);
                assert!(
                    unknown.windows(2).any(|pair| pair == [0x00, 0x03]),
                    "CHANGE-REQUEST must be listed: {unknown:?}"
                );
                assert!(
                    unknown.windows(2).any(|pair| pair == [0x00, 0x33]),
                    "the unknown attribute must be listed too: {unknown:?}"
                );
            }
            other => panic!("expected a 420, got {other:?}"),
        }

        // TCP ignores CHANGE-REQUEST and answers the normal Binding on the
        // same connection (RFC 5780 §3.2 filtering tests are UDP-only).
        match decide(
            &request,
            peer,
            "127.0.0.1:3478".parse().unwrap(),
            Transport::Tcp,
            &ServerContext::default(),
            TEST_SOFTWARE,
        )
        .unwrap()
        {
            Decision::Respond(response) => {
                assert_binding_success(&response, TEST_TRANSACTION, peer)
            }
            other => panic!("TCP must answer in-band, got {other:?}"),
        }
    }

    #[test]
    fn authenticated_change_request_420_on_a_plain_socket_is_signed() {
        let context = with_auth(long_term_auth(false));
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        let nonce = context
            .auth
            .as_ref()
            .unwrap()
            .issue_nonce(peer, SystemTime::now());
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Md5);
        let signed = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
                (
                    protocol::ATTR_CHANGE_REQUEST,
                    &protocol::CHANGE_PORT.to_be_bytes(),
                ),
            ],
            &identity,
        );
        let response = success_bytes(
            decide(
                &signed,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        let (code, unknown) = error_details(&response);
        assert_eq!(code, 420);
        assert_eq!(unknown, vec![0x00, 0x03]);
        assert!(
            auth::verify_integrity(&response, &identity.key, auth::KeyAlgorithm::Md5),
            "the 420 must be signed with the request's key"
        );
    }

    #[test]
    fn attributes_after_message_integrity_are_ignored_on_the_request_path() {
        // Unauthenticated: MI + unknown comprehension-required attribute is
        // ignored after MI (RFC 5389 §15.4) -> normal 200, not 420.
        let request = request_with_attributes(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_MESSAGE_INTEGRITY, &[0_u8; 20]),
                (0x0033, b"\xde\xad"),
            ],
        );
        match decide(
            &request,
            "198.51.100.9:5000".parse().unwrap(),
            "127.0.0.1:3478".parse().unwrap(),
            Transport::Udp,
            &ServerContext::default(),
            TEST_SOFTWARE,
        )
        .unwrap()
        {
            Decision::Respond(response) => assert_binding_success(
                &response,
                TEST_TRANSACTION,
                "198.51.100.9:5000".parse().unwrap(),
            ),
            other => panic!("expected a 200, got {other:?}"),
        }

        // MI + CHANGE-REQUEST on a socket without a plan is ignored too: no
        // 420 for an attribute written after the MAC.
        let request = request_with_attributes(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_MESSAGE_INTEGRITY, &[0_u8; 20]),
                (
                    protocol::ATTR_CHANGE_REQUEST,
                    &protocol::CHANGE_PORT.to_be_bytes(),
                ),
            ],
        );
        match decide(
            &request,
            "198.51.100.9:5000".parse().unwrap(),
            "127.0.0.1:3478".parse().unwrap(),
            Transport::Udp,
            &ServerContext::default(),
            TEST_SOFTWARE,
        )
        .unwrap()
        {
            Decision::Respond(response) => {
                assert_eq!(
                    u16::from_be_bytes([response[0], response[1]]),
                    protocol::BINDING_SUCCESS_RESPONSE
                );
            }
            other => panic!("expected a 200, got {other:?}"),
        }

        // MI + PADDING + RESPONSE-PORT after the MAC: the combination check
        // must not see them (otherwise it would answer 400).
        let request = request_with_attributes(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_MESSAGE_INTEGRITY, &[0_u8; 20]),
                (protocol::ATTR_PADDING, &[0_u8; 4]),
                (protocol::ATTR_RESPONSE_PORT, &23480_u16.to_be_bytes()),
            ],
        );
        match decide(
            &request,
            "198.51.100.9:5000".parse().unwrap(),
            "127.0.0.1:3478".parse().unwrap(),
            Transport::Udp,
            &ServerContext::default(),
            TEST_SOFTWARE,
        )
        .unwrap()
        {
            Decision::Respond(response) => assert_eq!(
                u16::from_be_bytes([response[0], response[1]]),
                protocol::BINDING_SUCCESS_RESPONSE
            ),
            other => panic!("expected a 200, got {other:?}"),
        }

        // With authentication: a valid signed request followed by an unknown
        // attribute after MESSAGE-INTEGRITY gets 200 and the answer is signed.
        let context = with_auth(long_term_auth(false));
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        let nonce = context
            .auth
            .as_ref()
            .unwrap()
            .issue_nonce(peer, SystemTime::now());
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Md5);
        let request = request_with_attributes(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
            ],
        );
        let signed = auth::append_integrity(request, &identity.key);
        let signed = append_attribute(signed, 0x0033);
        let response = success_bytes(
            decide(
                &signed,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_binding_success(&response, TEST_TRANSACTION, peer);
        assert!(
            auth::verify_integrity(&response, &identity.key, auth::KeyAlgorithm::Md5),
            "the 200 must be signed with the request's key"
        );
    }

    #[test]
    fn ice_and_auth_attributes_still_get_a_binding_response() {
        // 这些属性一个都不能触发 420：USERNAME / MESSAGE-INTEGRITY 是 RFC 3489 时代
        // 客户端会顺手带的，PRIORITY / USE-CANDIDATE / ICE-CONTROLLING 是 ICE 连通性
        // 检查的标配。把它们当成「未知」会把正常客户端打成 420。
        let request = request_with_attributes(
            [0x76; 12],
            &[
                (protocol::ATTR_USERNAME, b"user:pass"),
                (protocol::ATTR_MESSAGE_INTEGRITY, &[0_u8; 20]),
                (protocol::ATTR_PRIORITY, &[0x6e, 0x00, 0x01, 0xff]),
                (protocol::ATTR_USE_CANDIDATE, &[]),
                (protocol::ATTR_ICE_CONTROLLING, &[0_u8; 8]),
                (protocol::ATTR_FINGERPRINT, &[0_u8; 4]),
            ],
        );

        let decision = decide(
            &request,
            "198.51.100.9:5000".parse().unwrap(),
            "127.0.0.1:3478".parse().unwrap(),
            Transport::Udp,
            &ServerContext::default(),
            TEST_SOFTWARE,
        )
        .unwrap();
        match decision {
            Decision::Respond(response) => {
                assert_eq!(
                    attribute_types(&response),
                    vec![protocol::ATTR_XOR_MAPPED_ADDRESS, protocol::ATTR_SOFTWARE]
                );
            }
            other => panic!("expected a Binding success, got {other:?}"),
        }
    }

    #[test]
    fn mapped_address_is_off_by_default_and_wired_through_the_flag() {
        let request = binding_request([0x77; 12]);
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        let decide_with = |mapped_address: bool| {
            let context = ServerContext {
                federation: Default::default(),
                plan: None,
                udp: Vec::new(),
                mapped_address,
                rfc3489_compat: false,
                hide_software: false,
                respond_fingerprint: false,
                admission: None,
                fingerprint: None,
                alternate_server: None,
                alternate_allow_anonymous: false,
                auth: None,

                allow_anonymous_stun: false,
                no_stun: false,
            };
            match decide(
                &request,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap()
            {
                Decision::Respond(response) => response,
                other => panic!("expected a response, got {other:?}"),
            }
        };

        // 默认关闭：与改造前完全一致（只有 XOR-MAPPED-ADDRESS + SOFTWARE）。
        let plain = decide_with(false);
        assert_eq!(
            attribute_types(&plain),
            vec![protocol::ATTR_XOR_MAPPED_ADDRESS, protocol::ATTR_SOFTWARE]
        );

        // 打开：多一个 MAPPED-ADDRESS，紧跟在 XOR 后面，值就是客户端地址。
        let mapped = decide_with(true);
        assert_eq!(
            attribute_types(&mapped),
            vec![
                protocol::ATTR_XOR_MAPPED_ADDRESS,
                protocol::ATTR_MAPPED_ADDRESS,
                protocol::ATTR_SOFTWARE
            ]
        );
        let message = protocol::parse(&mapped).unwrap();
        let raw = protocol::attributes(message.body)
            .find(|attribute| attribute.attr_type == protocol::ATTR_MAPPED_ADDRESS)
            .expect("MAPPED-ADDRESS");
        assert_eq!(protocol::decode_address_value(raw.value), Some(peer));
        // 除了插入的这个属性，其余字节不变（Message Length 除外）。
        assert_eq!(&mapped[8..HEADER_LEN + 12], &plain[8..HEADER_LEN + 12]);
        assert_eq!(&mapped[HEADER_LEN + 24..], &plain[HEADER_LEN + 12..]);
    }

    // ----- RFC 3489 classic compatibility (--rfc3489-compat) -----

    #[tokio::test]
    async fn rfc3489_compat_answers_classic_binding_with_only_mapped_address() {
        let context = ServerContext {
            rfc3489_compat: true,
            mapped_address: true,
            hide_software: true,
            respond_fingerprint: true,
            ..ServerContext::default()
        };
        let (_server, server_address, stats) = udp_server_with(context).await;
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let client_address = client.local_addr().unwrap();
        let cookie = [0x12, 0x34, 0x56, 0x78];
        let tail = [0x9a; 12];
        let request = classic_binding_request(cookie, tail);

        let (response, from) = udp_exchange(&client, server_address, &request).await;
        assert_eq!(from, server_address);
        assert_eq!(
            u16::from_be_bytes([response[0], response[1]]),
            protocol::BINDING_SUCCESS_RESPONSE
        );
        assert_eq!(&response[4..8], &cookie);
        assert_eq!(&response[8..20], &tail);
        let message = protocol::parse_classic(&response).expect("classic response");
        let attributes: Vec<_> = protocol::attributes(message.body).collect();
        assert_eq!(
            attributes.len(),
            1,
            "classic success must carry only MAPPED-ADDRESS"
        );
        assert_eq!(attributes[0].attr_type, protocol::ATTR_MAPPED_ADDRESS);
        assert_eq!(
            protocol::decode_address_value(attributes[0].value),
            Some(client_address)
        );
        for forbidden in [
            protocol::ATTR_XOR_MAPPED_ADDRESS,
            protocol::ATTR_SOFTWARE,
            protocol::ATTR_FINGERPRINT,
            protocol::ATTR_RESPONSE_ORIGIN,
            protocol::ATTR_OTHER_ADDRESS,
        ] {
            assert!(
                attributes
                    .iter()
                    .all(|attribute| attribute.attr_type != forbidden),
                "classic response must not carry 0x{forbidden:04x}"
            );
        }
        assert_eq!(stats.counters(), (1, 1, 0));

        // The modern path keeps honouring the modern switches (--fingerprint
        // appends FINGERPRINT, --mapped-address adds MAPPED-ADDRESS,
        // --no-software-attribute omits SOFTWARE).
        let modern_tid = [0x66; 12];
        let (modern, _) = udp_exchange(&client, server_address, &binding_request(modern_tid)).await;
        let types = attribute_types(&modern);
        assert!(types.contains(&protocol::ATTR_XOR_MAPPED_ADDRESS));
        assert!(types.contains(&protocol::ATTR_MAPPED_ADDRESS));
        assert!(types.contains(&protocol::ATTR_FINGERPRINT));
        assert!(!types.contains(&protocol::ATTR_SOFTWARE));
        assert_eq!(stats.counters(), (2, 2, 0));
    }

    #[tokio::test]
    async fn rfc3489_compat_unknown_attribute_returns_classic_420() {
        let context = ServerContext {
            rfc3489_compat: true,
            respond_fingerprint: true,
            ..ServerContext::default()
        };
        let (_server, server_address, stats) = udp_server_with(context).await;
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let mut attributes = Vec::new();
        protocol::push_attribute(&mut attributes, 0x0033, &[1, 2, 3, 4]);
        let cookie = [0x0a, 0x0b, 0x0c, 0x0d];
        let tail = [0x11; 12];
        let request = classic_frame(0x0001, cookie, tail, &attributes);

        let (response, _) = udp_exchange(&client, server_address, &request).await;
        assert_eq!(&response[4..20], &request[4..20]);
        let message = protocol::parse_classic(&response).unwrap();
        assert_eq!(
            message.msg_type,
            protocol::message_type(0x0001, MessageClass::ErrorResponse)
        );
        let attrs: Vec<_> = protocol::attributes(message.body).collect();
        assert_eq!(attrs.len(), 2, "ERROR-CODE + UNKNOWN-ATTRIBUTES only");
        assert_eq!(attrs[0].attr_type, protocol::ATTR_ERROR_CODE);
        let code = u16::from(attrs[0].value[2]) * 100 + u16::from(attrs[0].value[3]);
        assert_eq!(code, 420);
        assert_eq!(attrs[1].attr_type, protocol::ATTR_UNKNOWN_ATTRIBUTES);
        assert_eq!(attrs[1].value, &[0x00, 0x33]);
        assert_eq!(stats.counters(), (1, 1, 0));
    }

    #[tokio::test]
    async fn rfc3489_compat_treats_change_request_and_response_address_as_unknown() {
        let context = ServerContext {
            rfc3489_compat: true,
            ..ServerContext::default()
        };
        let (_server, server_address, stats) = udp_server_with(context).await;
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let cookie = [0x0e, 0x0f, 0x10, 0x11];

        async fn classic_420_unknowns(
            client: &UdpSocket,
            server_address: SocketAddr,
            request: &[u8],
        ) -> Vec<u8> {
            let (response, _) = udp_exchange(client, server_address, request).await;
            assert_eq!(&response[4..20], &request[4..20]);
            let message = protocol::parse_classic(&response).unwrap();
            assert_eq!(
                message.msg_type,
                protocol::message_type(0x0001, MessageClass::ErrorResponse)
            );
            let attrs: Vec<_> = protocol::attributes(message.body).collect();
            assert_eq!(attrs[0].attr_type, protocol::ATTR_ERROR_CODE);
            assert_eq!(
                u16::from(attrs[0].value[2]) * 100 + u16::from(attrs[0].value[3]),
                420
            );
            assert_eq!(attrs[1].attr_type, protocol::ATTR_UNKNOWN_ATTRIBUTES);
            attrs[1].value.to_vec()
        }

        // CHANGE-REQUEST is known to the modern parser (RFC 5780) but RFC 5389
        // §12.2 requires classic clients to be answered with 420.
        let mut change = Vec::new();
        protocol::push_attribute(&mut change, protocol::ATTR_CHANGE_REQUEST, &[0, 0, 0, 2]);
        let request = classic_frame(0x0001, cookie, [0x21; 12], &change);
        assert_eq!(
            classic_420_unknowns(&client, server_address, &request).await,
            [0x00, 0x03]
        );

        // Presence alone is enough even when the value is too short for
        // `change_request()`, and a duplicate stays listed once.
        let mut malformed = Vec::new();
        protocol::push_attribute(&mut malformed, protocol::ATTR_CHANGE_REQUEST, &[]);
        protocol::push_attribute(&mut malformed, protocol::ATTR_CHANGE_REQUEST, &[0, 0, 0, 2]);
        let request = classic_frame(0x0001, cookie, [0x22; 12], &malformed);
        assert_eq!(
            classic_420_unknowns(&client, server_address, &request).await,
            [0x00, 0x03]
        );

        // RESPONSE-ADDRESS (0x0002) was removed by RFC 5389 §12.2 and is also
        // reported as unknown.
        let mut response_address = Vec::new();
        protocol::push_attribute(
            &mut response_address,
            0x0002,
            &[0, 1, 0x13, 0x88, 192, 0, 2, 1],
        );
        let request = classic_frame(0x0001, cookie, [0x23; 12], &response_address);
        assert_eq!(
            classic_420_unknowns(&client, server_address, &request).await,
            [0x00, 0x02]
        );

        // Merging keeps first-seen order and does not repeat types.
        let mut combined = Vec::new();
        protocol::push_attribute(&mut combined, protocol::ATTR_CHANGE_REQUEST, &[0, 0, 0, 2]);
        protocol::push_attribute(&mut combined, 0x0033, &[1, 2, 3, 4]);
        protocol::push_attribute(&mut combined, protocol::ATTR_CHANGE_REQUEST, &[]);
        protocol::push_attribute(&mut combined, 0x0002, &[]);
        let request = classic_frame(0x0001, cookie, [0x24; 12], &combined);
        assert_eq!(
            classic_420_unknowns(&client, server_address, &request).await,
            [0x00, 0x03, 0x00, 0x33, 0x00, 0x02]
        );
        assert_eq!(stats.counters(), (4, 4, 0));
    }

    #[tokio::test]
    async fn rfc3489_compat_non_binding_is_400_and_indication_is_ignored() {
        let context = ServerContext {
            rfc3489_compat: true,
            ..ServerContext::default()
        };
        let (_server, server_address, stats) = udp_server_with(context).await;
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let cookie = [0x21, 0x22, 0x23, 0x24];
        let tail = [0x31; 12];

        // Allocate (method 0x0003) without cookie → classic 400 preserving method.
        let allocate = classic_frame(
            protocol::message_type(0x0003, MessageClass::Request),
            cookie,
            tail,
            &[],
        );
        let (response, _) = udp_exchange(&client, server_address, &allocate).await;
        assert_eq!(&response[4..20], &allocate[4..20]);
        let message = protocol::parse_classic(&response).unwrap();
        assert_eq!(
            message.msg_type,
            protocol::message_type(0x0003, MessageClass::ErrorResponse)
        );
        let attrs: Vec<_> = protocol::attributes(message.body).collect();
        assert_eq!(attrs[0].attr_type, protocol::ATTR_ERROR_CODE);
        assert_eq!(
            u16::from(attrs[0].value[2]) * 100 + u16::from(attrs[0].value[3]),
            400
        );

        // Classic indication (0x0011) and a malformed classic frame produce no
        // response; a following modern request can still be answered (so it is
        // the next frame received, not any stray answer).
        client
            .send_to(
                &classic_frame(0x0011, cookie, [0x32; 12], &[]),
                server_address,
            )
            .await
            .unwrap();
        let mut malformed = classic_binding_request(cookie, [0x33; 12]);
        malformed[2..4].copy_from_slice(&6_u16.to_be_bytes());
        client.send_to(&malformed, server_address).await.unwrap();

        let modern_tid = [0x34; 12];
        let (modern, _) = udp_exchange(&client, server_address, &binding_request(modern_tid)).await;
        assert_binding_success(&modern, modern_tid, client.local_addr().unwrap());

        let buckets = stats.buckets(Transport::Udp);
        assert_eq!(buckets.ok, 2, "classic 400 + modern 200");
        assert_eq!(buckets.ignored, 1, "classic indication is ignored");
        assert_eq!(buckets.error, 1, "malformed classic frame is an error");
        assert_eq!(stats.counters(), (4, 2, 1));
    }

    #[tokio::test]
    async fn rfc3489_compat_off_or_mapped_address_alone_still_drops_cookieless() {
        for context in [
            ServerContext::default(),
            ServerContext {
                mapped_address: true,
                fingerprint: Some(FingerprintAction::Answer),
                ..ServerContext::default()
            },
        ] {
            let (_server, server_address, stats) = udp_server_with(context).await;
            let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            client
                .send_to(
                    &classic_binding_request([0xaa; 4], [0xbb; 12]),
                    server_address,
                )
                .await
                .unwrap();
            let answered = drain(&client, Duration::from_millis(150)).await;
            assert_eq!(answered, 0, "without --rfc3489-compat the frame is dropped");
            let buckets = stats.buckets(Transport::Udp);
            assert_eq!(buckets.error, 1);
            assert_eq!(stats.counters(), (1, 0, 1));
        }
    }

    #[tokio::test]
    async fn rfc3489_compat_does_not_apply_to_tcp() {
        let listener = tcp_listener("127.0.0.1:0".parse().unwrap()).unwrap();
        let server_address = listener.local_addr().unwrap();
        let stats = Arc::new(ServerStats::default());
        let context = Arc::new(ServerContext {
            rfc3489_compat: true,
            ..ServerContext::default()
        });
        tokio::spawn(serve_tcp(
            listener,
            context,
            Arc::from(TEST_SOFTWARE),
            stats.clone(),
        ));

        let mut stream = TcpStream::connect(server_address).await.unwrap();
        stream
            .write_all(&classic_binding_request(
                [0x01, 0x02, 0x03, 0x04],
                [0x55; 12],
            ))
            .await
            .unwrap();
        let mut buffer = [0_u8; 64];
        let read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buffer))
            .await
            .expect("TCP close timed out");
        match read {
            Ok(0) => {}
            Ok(n) => panic!("TCP must not answer a classic frame, got {n} bytes"),
            Err(error) => panic!("unexpected TCP read error: {error}"),
        }
        let buckets = stats.buckets(Transport::Tcp);
        assert_eq!(
            buckets.error, 1,
            "bad cookie over TCP is a malformed header"
        );
        assert_eq!(buckets.ok, 0);
    }

    #[tokio::test]
    async fn udp_padding_is_echoed_back_with_the_same_length() {
        let (_server, server_address, stats) = udp_server().await;
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let request = request_with_attribute([0x78; 12], protocol::ATTR_PADDING, &[0x5a; 128]);
        client.send_to(&request, server_address).await.unwrap();

        let mut buffer = [0_u8; 2048];
        let (len, _) = tokio::time::timeout(Duration::from_secs(5), client.recv_from(&mut buffer))
            .await
            .expect("padded response timed out")
            .unwrap();
        let response = &buffer[..len];
        assert_binding_success(response, [0x78; 12], client.local_addr().unwrap());
        let message = protocol::parse(response).unwrap();
        // RFC 5780 §7.6: same length as the request asked for, so an MTU probe
        // measures the path and not our answer's size.
        assert_eq!(protocol::padding_len(message.body), Some(128));
        // 不放大：响应里的 PADDING 不超过请求里的。
        let request_padding = protocol::parse(&request).unwrap();
        assert!(protocol::padding_len(message.body) <= protocol::padding_len(request_padding.body));
        assert_eq!(stats.counters(), (1, 1, 0));
    }

    #[tokio::test]
    async fn udp_response_port_delivers_to_the_named_port() {
        let (_server, server_address, stats) = udp_server().await;
        // RFC 5780 §7.5: "the Binding Response MUST be transmitted to the source
        // IP address of the Binding Request and the port contained in
        // RESPONSE-PORT". The client therefore keeps a *second* socket on the
        // named port — the answer must arrive there, not on the socket that sent
        // the request.
        let inbox = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let inbox_address = inbox.local_addr().unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let transaction_id = [0x7a; 12];

        let request = request_with_attribute(
            transaction_id,
            protocol::ATTR_RESPONSE_PORT,
            &inbox_address.port().to_be_bytes(),
        );
        client.send_to(&request, server_address).await.unwrap();

        let mut buffer = [0_u8; 512];
        let (len, from) =
            tokio::time::timeout(Duration::from_secs(5), inbox.recv_from(&mut buffer))
                .await
                .expect("response did not reach the port named in RESPONSE-PORT")
                .unwrap();
        // Source address/port are unchanged: RESPONSE-PORT is a destination.
        assert_eq!(from, server_address);
        assert_binding_success(&buffer[..len], transaction_id, client.local_addr().unwrap());

        // ...and the request source port must stay quiet: the answer went to the
        // named port instead of back to where the request came from.
        let mut stray = [0_u8; 64];
        let quiet =
            tokio::time::timeout(Duration::from_millis(200), client.recv_from(&mut stray)).await;
        assert!(
            quiet.is_err(),
            "the answer must not also be sent to the request source port"
        );
        assert_eq!(stats.counters(), (1, 1, 0));
    }

    #[test]
    fn response_port_is_a_destination_port_even_when_nothing_listens() {
        // No socket table at all: the port does not have to be one we hold, and
        // `0` must be passed through rather than rejected or panicking (the
        // kernel reports the send error; see `serve_udp`).
        let context = ServerContext::default();
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        for port in [1_u16, 0, 23480, u16::MAX] {
            let request = request_with_attribute(
                [0x7b; 12],
                protocol::ATTR_RESPONSE_PORT,
                &port.to_be_bytes(),
            );
            let decision = decide(
                &request,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap();
            match decision {
                Decision::RespondFrom { from, to, .. } => {
                    assert_eq!(from, local, "source address must not change");
                    assert_eq!(
                        to,
                        SocketAddr::new(peer.ip(), port),
                        "destination must keep the source IP and use RESPONSE-PORT"
                    );
                }
                other => panic!("expected a redirected response, got {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn udp_response_port_with_padding_gets_a_400() {
        let (_server, server_address, stats) = udp_server().await;
        // RFC 5780 §6: "If the Request also contains the RESPONSE-PORT attribute
        // the server MUST return an error response of type 400" (§7.5 says the
        // server "MUST NOT process" the combination). Dropping the datagram
        // would look like a filtered path to the client.
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let request = request_with_attributes(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_RESPONSE_PORT, &23480_u16.to_be_bytes()),
                (protocol::ATTR_PADDING, &[0_u8; 32]),
            ],
        );
        client.send_to(&request, server_address).await.unwrap();

        let mut buffer = [0_u8; 512];
        let (len, from) =
            tokio::time::timeout(Duration::from_secs(5), client.recv_from(&mut buffer))
                .await
                .expect("RESPONSE-PORT + PADDING must be answered with 400")
                .unwrap();
        assert_eq!(from, server_address, "the 400 comes from the entry socket");
        let (code, list) = error_details(&buffer[..len]);
        assert_eq!(code, 400);
        assert!(list.is_empty(), "a 400 must not carry UNKNOWN-ATTRIBUTES");
        assert_eq!(stats.counters(), (1, 1, 0));
    }

    #[test]
    fn response_port_is_udp_only() {
        // Over TCP the answer can only come back on the connection it arrived
        // on, so RESPONSE-PORT (like CHANGE-REQUEST) is ignored there.
        let context = ServerContext::default();
        let request = request_with_attribute(
            [0x79; 12],
            protocol::ATTR_RESPONSE_PORT,
            &3479_u16.to_be_bytes(),
        );
        let peer: SocketAddr = "127.0.0.1:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();

        // TCP: in-band, destination unchanged (still the request source).
        let decision = decide(
            &request,
            peer,
            local,
            Transport::Tcp,
            &context,
            TEST_SOFTWARE,
        )
        .unwrap();
        assert!(
            matches!(decision, Decision::Respond(_)),
            "TCP must answer in-band"
        );

        // ...while UDP moves the destination port, keeping the source socket.
        let decision = decide(
            &request,
            peer,
            local,
            Transport::Udp,
            &context,
            TEST_SOFTWARE,
        )
        .unwrap();
        match decision {
            Decision::RespondFrom { from, to, .. } => {
                assert_eq!(from, local);
                assert_eq!(to, SocketAddr::new(peer.ip(), 3479));
            }
            other => panic!("expected a response to port 3479, got {other:?}"),
        }
    }

    // ---------- 抗滥用（限速 / 在途 / 反射防护 / 名单） ----------

    /// A context whose only configuration is the abuse guard under test.
    fn guarded_context(policy: limit::Policy) -> ServerContext {
        ServerContext {
            admission: Some(limit::Admission::new(policy).expect("policy must build")),
            ..ServerContext::default()
        }
    }

    fn admission_of(context: &ServerContext) -> &Arc<limit::Admission> {
        context
            .admission
            .as_ref()
            .expect("guard must be configured")
    }

    /// A 40-byte `Binding Request` carrying `RESPONSE-PORT` (8 bytes) plus two
    /// inert attributes: the probe used by the "raised `--reflect-min-request`"
    /// tests (`20` is the default, so 28 bytes already clears it).
    fn forty_byte_response_port_request(transaction_id: [u8; 12], port: u16) -> Vec<u8> {
        let request = request_with_attributes(
            transaction_id,
            &[
                (protocol::ATTR_RESPONSE_PORT, &port.to_be_bytes()),
                (protocol::ATTR_PRIORITY, &[0_u8; 4]),
                (protocol::ATTR_SOFTWARE, b""),
            ],
        );
        assert_eq!(request.len(), 40, "helper must produce a 40-byte request");
        request
    }

    /// The smallest datagram that can carry a redirect attribute: 20-byte header
    /// + one 8-byte `RESPONSE-PORT` (4-byte TLV header, 2-byte value, 2-byte pad).
    fn minimal_response_port_request(transaction_id: [u8; 12], port: u16) -> Vec<u8> {
        let request = request_with_attribute(
            transaction_id,
            protocol::ATTR_RESPONSE_PORT,
            &port.to_be_bytes(),
        );
        assert_eq!(
            request.len(),
            28,
            "28 bytes is the smallest RESPONSE-PORT probe"
        );
        request
    }

    #[test]
    fn abuse_guard_is_off_until_a_flag_is_given() {
        assert!(build_policy(&Args::default()).unwrap().is_none());
        // `--allow`/`--deny` alone are a guard too (they change admission).
        let deny_only = build_policy(&Args {
            deny: vec!["127.0.0.1/32".parse().unwrap()],
            ..Args::default()
        })
        .unwrap()
        .expect("a deny list is a guard");
        assert!(deny_only.deny.len() == 1);
        assert!(deny_only.per_ip.is_none());
    }

    #[test]
    fn bare_rate_limit_flags_use_the_documented_defaults() {
        let cli = Cli::try_parse_from(["rstun", "server", "--rate-limit", "--rate-limit-port"])
            .expect("the value of these flags is optional");
        let Command::Server(args) = cli.command;
        let policy = build_policy(&args).unwrap().expect("guard enabled");
        // Design §4: 200 req/s with a burst of 400 per source IP, 20 req/s per
        // source port.
        assert_eq!(policy.per_ip, Some(limit::Rate::new(200.0, 400.0)));
        assert_eq!(policy.per_port, Some(limit::Rate::new(20.0, 40.0)));
    }

    #[test]
    fn one_reflect_flag_enables_the_guard_with_the_documented_defaults() {
        // Either numeric flag turns the guard on; the other value comes from the
        // documented default (min = the 20-byte header, ratio 2.0).
        for args in [
            Args {
                reflect_min_request: Some(20),
                ..Args::default()
            },
            Args {
                reflect_ratio: Some(2.0),
                ..Args::default()
            },
        ] {
            let policy = build_policy(&args).unwrap().expect("guard enabled");
            assert_eq!(
                policy.reflect,
                Some(limit::Reflect {
                    min_request: limit::DEFAULT_REFLECT_MIN_REQUEST,
                    ratio: limit::DEFAULT_REFLECT_RATIO,
                }),
                "{args:?}"
            );
        }
        assert_eq!(limit::DEFAULT_REFLECT_MIN_REQUEST, 20);
        assert_eq!(limit::DEFAULT_REFLECT_RATIO, 2.0);
    }

    #[test]
    fn explicit_rate_limit_values_win() {
        let cli = Cli::try_parse_from([
            "rstun",
            "server",
            "--rate-limit",
            "50",
            "--rate-burst",
            "7",
            "--global-rate",
            "1000",
            "--max-inflight",
            "8",
        ])
        .unwrap();
        let Command::Server(args) = cli.command;
        let policy = build_policy(&args).unwrap().expect("guard enabled");
        assert_eq!(policy.per_ip, Some(limit::Rate::new(50.0, 7.0)));
        assert_eq!(policy.global, Some(limit::Rate::new(1000.0, 2000.0)));
        assert_eq!(policy.max_inflight, Some(8));
    }

    #[test]
    fn unusable_abuse_guard_values_fail_startup() {
        // clap rejects what it cannot parse (negative numbers, bad CIDRs)...
        assert!(Cli::try_parse_from(["rstun", "server", "--rate-limit", "-1"]).is_err());
        assert!(Cli::try_parse_from(["rstun", "server", "--deny", "10.0.0.0/33"]).is_err());
        assert!(Cli::try_parse_from(["rstun", "server", "--allow", "not-a-cidr"]).is_err());
        // ...and `build_policy` rejects values that parse but cannot work.
        for args in [
            Args {
                rate_limit: Some(0),
                ..Args::default()
            },
            Args {
                rate_burst: Some(10),
                ..Args::default()
            },
            Args {
                rate_limit: Some(10),
                rate_burst: Some(0),
                ..Args::default()
            },
            Args {
                rate_limit_port: Some(0),
                ..Args::default()
            },
            Args {
                global_rate: Some(0),
                ..Args::default()
            },
            Args {
                max_inflight: Some(0),
                ..Args::default()
            },
            Args {
                reflect_min_request: Some(19),
                ..Args::default()
            },
            Args {
                reflect_ratio: Some(0.0),
                ..Args::default()
            },
            Args {
                reflect_ratio: Some(-1.0),
                ..Args::default()
            },
        ] {
            assert!(build_policy(&args).is_err(), "{args:?} should be refused");
        }
    }

    /// A policy with only the reflection guard configured.
    fn reflect_policy(min_request: usize, ratio: f64) -> limit::Policy {
        limit::Policy {
            reflect: Some(limit::Reflect { min_request, ratio }),
            ..limit::Policy::default()
        }
    }

    /// `decide_guarded` with a throwaway stats object: these tests assert the
    /// *decision*, and the counters through the context's admission.
    fn guarded(
        datagram: &[u8],
        peer: &str,
        local: &str,
        transport: Transport,
        context: &ServerContext,
    ) -> Decision {
        decide_guarded(
            datagram,
            peer.parse().unwrap(),
            local.parse().unwrap(),
            transport,
            context,
            TEST_SOFTWARE,
            &ServerStats::default(),
        )
        .unwrap()
    }

    /// `--alt-listen` shape: a plan exists, so answers carry the RFC 5780 pair.
    fn alt_listen_context(policy: limit::Policy) -> ServerContext {
        ServerContext {
            federation: Default::default(),
            plan: Some(rfc5780::Plan::new(
                "127.0.0.1:3478".parse().unwrap(),
                "127.0.0.2".parse().unwrap(),
                3479,
            )),
            udp: Vec::new(),
            mapped_address: false,
            rfc3489_compat: false,
            hide_software: false,
            respond_fingerprint: false,
            admission: Some(limit::Admission::new(policy).expect("policy must build")),
            fingerprint: None,
            alternate_server: None,
            alternate_allow_anonymous: false,
            auth: None,

            allow_anonymous_stun: false,
            no_stun: false,
        }
    }

    fn success_bytes(decision: Decision) -> Vec<u8> {
        match decision {
            Decision::Respond(bytes) | Decision::RespondFrom { bytes, .. } => bytes,
            other => panic!("expected a response, got {other:?}"),
        }
    }

    #[test]
    fn reflect_defaults_let_a_real_rfc5780_probe_through() {
        // The real probe coturn's `stunclient` sends: 28-byte RESPONSE-PORT.
        // With the guard on the answer omits the optional SOFTWARE, so the
        // 28-byte probe gets 32 bytes (TEST_SOFTWARE adds 16 here, and 20 with
        // the production string — omitted either way) = 1.14x.
        let context = guarded_context(reflect_policy(
            limit::DEFAULT_REFLECT_MIN_REQUEST,
            limit::DEFAULT_REFLECT_RATIO,
        ));
        let request = minimal_response_port_request(TEST_TRANSACTION, 23480);
        assert_eq!(request.len(), 28);

        match guarded(
            &request,
            "198.51.100.9:5000",
            "127.0.0.1:3478",
            Transport::Udp,
            &context,
        ) {
            Decision::RespondFrom { to, bytes, .. } => {
                assert_eq!(to.port(), 23480, "RESPONSE-PORT must still be honoured");
                assert_eq!(
                    u16::from_be_bytes([bytes[0], bytes[1]]),
                    protocol::BINDING_SUCCESS_RESPONSE
                );
                assert_eq!(
                    attribute_types(&bytes),
                    vec![protocol::ATTR_XOR_MAPPED_ADDRESS],
                    "a small redirect answer carries no SOFTWARE"
                );
                assert_eq!(bytes.len(), 32, "20-byte header + XOR-MAPPED-ADDRESS");
                let policy = limit::Reflect {
                    min_request: limit::DEFAULT_REFLECT_MIN_REQUEST,
                    ratio: limit::DEFAULT_REFLECT_RATIO,
                };
                assert!(
                    policy.allows_response(request.len(), bytes.len()),
                    "{} bytes for a {} byte probe must be inside the policy",
                    bytes.len(),
                    request.len()
                );
            }
            other => panic!("a 28-byte RFC 5780 probe must be answered, got {other:?}"),
        }
        assert_eq!(admission_of(&context).counters().reflect_rejected, 0);
    }

    #[test]
    fn reflect_defaults_cover_the_alt_listen_answer() {
        // The acceptance case: with --alt-listen the answer also carries
        // MAPPED-ADDRESS (12, RFC 5780 §6.1) + RESPONSE-ORIGIN + OTHER-ADDRESS
        // (24 bytes). Without SOFTWARE that is 68 bytes for a 28-byte probe,
        // inside max(28 x 2.0, 28 + 48) = 76. (With SOFTWARE it would be 88 and
        // the guard would refuse it — which is why the omission exists.)
        let context = alt_listen_context(reflect_policy(
            limit::DEFAULT_REFLECT_MIN_REQUEST,
            limit::DEFAULT_REFLECT_RATIO,
        ));
        let request = minimal_response_port_request(TEST_TRANSACTION, 23480);
        let bytes = success_bytes(guarded(
            &request,
            "198.51.100.9:5000",
            "127.0.0.1:3478",
            Transport::Udp,
            &context,
        ));
        assert_eq!(
            bytes.len(),
            68,
            "20 header + XOR 12 + MAPPED 12 + the RFC 5780 pair 24"
        );
        assert_eq!(
            attribute_types(&bytes),
            vec![
                protocol::ATTR_XOR_MAPPED_ADDRESS,
                protocol::ATTR_MAPPED_ADDRESS,
                protocol::ATTR_RESPONSE_ORIGIN,
                protocol::ATTR_OTHER_ADDRESS
            ],
            "RFC 5780 §6.1 requires MAPPED-ADDRESS; no SOFTWARE on a small redirect answer"
        );
        assert!(
            limit::Reflect {
                min_request: 20,
                ratio: limit::DEFAULT_REFLECT_RATIO
            }
            .allows_response(request.len(), bytes.len())
        );
        assert_eq!(admission_of(&context).counters().reflect_rejected, 0);
    }

    #[test]
    fn software_is_dropped_only_for_small_redirect_probes() {
        // The whole matrix of the SOFTWARE rule, in one place. The rule is
        // exactly as wide as the guard's domain (`redirect_is_guarded`):
        //   guard on + UDP + redirect that can be honoured + < 40 bytes -> no SOFTWARE
        //   guard on + UDP + redirect + >= 40                            -> SOFTWARE
        //   guard on + UDP + plain Binding                               -> SOFTWARE (byte-frozen)
        //   guard on + UDP + CHANGE-REQUEST without a plan               -> 420 (fixed shape)
        //   guard on + TCP + redirect                                    -> SOFTWARE
        //   guard off + anything                                         -> SOFTWARE (26.410.100 bytes)
        let small = minimal_response_port_request(TEST_TRANSACTION, 23480);
        let big = forty_byte_response_port_request(TEST_TRANSACTION, 23480);
        let plain = binding_request(TEST_TRANSACTION);
        let change = change_request(TEST_TRANSACTION, protocol::CHANGE_IP);
        assert_eq!(change.len(), 28);
        let guarded_ctx = guarded_context(reflect_policy(20, 2.0));
        let alt_ctx = alt_listen_context(reflect_policy(20, 2.0));
        let plain_ctx = ServerContext::default();

        let has_software = |decision: Decision| {
            attribute_types(&success_bytes(decision)).contains(&protocol::ATTR_SOFTWARE)
        };

        assert!(!has_software(guarded(
            &small,
            "198.51.100.9:5000",
            "127.0.0.1:3478",
            Transport::Udp,
            &guarded_ctx
        )));
        assert!(has_software(guarded(
            &big,
            "198.51.100.9:5000",
            "127.0.0.1:3478",
            Transport::Udp,
            &guarded_ctx
        )));
        assert!(has_software(guarded(
            &plain,
            "198.51.100.9:5000",
            "127.0.0.1:3478",
            Transport::Udp,
            &guarded_ctx
        )));
        // F-A: the rule must not be wider than the guard.
        // 1. TCP: the guard never applies, so the probe keeps its SOFTWARE.
        assert!(has_software(guarded(
            &small,
            "198.51.100.9:5000",
            "127.0.0.1:3478",
            Transport::Tcp,
            &guarded_ctx
        )));
        // 2. UDP without `--alt-listen`: CHANGE-REQUEST cannot redirect, so the
        //    response is the RFC 5780 §6 420 — not a redirect answer, and not
        //    something the guard rejects or strips SOFTWARE from.
        let response = success_bytes(guarded(
            &change,
            "198.51.100.9:5000",
            "127.0.0.1:3478",
            Transport::Udp,
            &guarded_ctx,
        ));
        assert_eq!(error_details(&response).0, 420);
        assert_eq!(admission_of(&guarded_ctx).counters().reflect_rejected, 0);
        // 3. UDP with `--alt-listen`: the same probe *is* guarded, so no SOFTWARE.
        assert!(!has_software(guarded(
            &change,
            "198.51.100.9:5000",
            "127.0.0.1:3478",
            Transport::Udp,
            &alt_ctx
        )));

        // Guard off: the 28-byte redirect probe keeps its SOFTWARE (48 bytes
        // with TEST_SOFTWARE, 52 with the production string), exactly as
        // 26.410.100 answered it.
        let unguarded = success_bytes(guarded(
            &small,
            "198.51.100.9:5000",
            "127.0.0.1:3478",
            Transport::Udp,
            &plain_ctx,
        ));
        assert_eq!(unguarded.len(), 48);
        assert!(attribute_types(&unguarded).contains(&protocol::ATTR_SOFTWARE));
    }

    #[test]
    fn the_guard_actually_rejects_a_padded_redirect_probe() {
        // The case that proves the ratio rule is not a formality: a 40-byte
        // request made of CHANGE-REQUEST (8) + PADDING 8 (12) with
        // --alt-listen would get 20 + XOR 12 + MAPPED 12 + 24 (5780 pair) +
        // SOFTWARE (16 with TEST_SOFTWARE, 20 in production) + PADDING 12 =
        // 96/100 bytes, which is above max(40 x 2.0, 40 + 48) = 88.
        let context = alt_listen_context(reflect_policy(
            limit::DEFAULT_REFLECT_MIN_REQUEST,
            limit::DEFAULT_REFLECT_RATIO,
        ));
        let request = request_with_attributes(
            TEST_TRANSACTION,
            &[
                (
                    protocol::ATTR_CHANGE_REQUEST,
                    &protocol::CHANGE_PORT.to_be_bytes(),
                ),
                (protocol::ATTR_PADDING, &[0_u8; 8]),
            ],
        );
        assert_eq!(request.len(), 40);
        let stats = ServerStats::default();
        let decision = decide_guarded(
            &request,
            "198.51.100.9:5000".parse().unwrap(),
            "127.0.0.1:3478".parse().unwrap(),
            Transport::Udp,
            &context,
            TEST_SOFTWARE,
            &stats,
        )
        .unwrap();
        match decision {
            Decision::Respond(response) => {
                assert_eq!(error_details(&response).0, 400);
                assert!(
                    (response.len() as f64)
                        <= limit::Reflect {
                            min_request: 20,
                            ratio: 2.0
                        }
                        .allowed_response_len(request.len()),
                    "the refusal itself must stay inside the allowance"
                );
            }
            other => panic!("a padded redirect probe must be refused, got {other:?}"),
        }
        assert_eq!(admission_of(&context).counters().reflect_rejected, 1);
        assert_eq!(stats.counters(), (0, 0, 1));

        // More padding makes the request pay for the growth: PADDING 28 gives a
        // 60-byte request, a 120-byte production answer (116 with TEST_SOFTWARE)
        // and max(120, 108) = 120, so it passes — the rule is "answer no bigger
        // than what you sent", not "no PADDING".
        let padded = request_with_attributes(
            TEST_TRANSACTION,
            &[
                (
                    protocol::ATTR_CHANGE_REQUEST,
                    &protocol::CHANGE_PORT.to_be_bytes(),
                ),
                (protocol::ATTR_PADDING, &[0_u8; 28]),
            ],
        );
        assert_eq!(padded.len(), 60);
        assert!(matches!(
            guarded(
                &padded,
                "198.51.100.9:5000",
                "127.0.0.1:3478",
                Transport::Udp,
                &context
            ),
            Decision::RespondFrom { .. }
        ));
    }

    #[test]
    fn reflect_min_request_still_gates_when_raised() {
        // Raising the size floor is the operator's choice; it must still work
        // and must still answer with a 400 when that 400 does not amplify.
        let context = guarded_context(reflect_policy(40, limit::DEFAULT_REFLECT_RATIO));
        let small = minimal_response_port_request(TEST_TRANSACTION, 23480);
        let stats = ServerStats::default();
        let decision = decide_guarded(
            &small,
            "198.51.100.9:5000".parse().unwrap(),
            "127.0.0.1:3478".parse().unwrap(),
            Transport::Udp,
            &context,
            TEST_SOFTWARE,
            &stats,
        )
        .unwrap();
        match decision {
            Decision::Respond(response) => {
                assert_eq!(error_details(&response).0, 400);
                assert!(
                    response.len() <= 40,
                    "the 400 is 40 bytes; it must not amplify either"
                );
            }
            other => panic!("expected a 400, got {other:?}"),
        }
        // A refusal counts both as a reflection rejection and as a dropped
        // request, like every other refusal path.
        assert_eq!(admission_of(&context).counters().reflect_rejected, 1);
        assert_eq!(stats.counters(), (0, 0, 1));

        // 40 bytes clears the raised floor; the 48-byte answer is still inside
        // max(80, 104).
        let big = forty_byte_response_port_request(TEST_TRANSACTION, 23480);
        assert_eq!(
            u16::from_be_bytes({
                let bytes = success_bytes(guarded(
                    &big,
                    "198.51.100.9:5000",
                    "127.0.0.1:3478",
                    Transport::Udp,
                    &context,
                ));
                [bytes[0], bytes[1]]
            }),
            protocol::BINDING_SUCCESS_RESPONSE
        );
    }

    #[test]
    fn reflection_guard_drops_when_even_a_400_would_amplify() {
        // A strict ratio (no allowance on the refusal path): the 40-byte 400 is
        // bigger than 28 x 0.5, so nothing is sent at all.
        let context = guarded_context(reflect_policy(40, 0.5));
        let stats = ServerStats::default();
        let decision = decide_guarded(
            &minimal_response_port_request(TEST_TRANSACTION, 23480),
            "198.51.100.9:5000".parse().unwrap(),
            "127.0.0.1:3478".parse().unwrap(),
            Transport::Udp,
            &context,
            TEST_SOFTWARE,
            &stats,
        )
        .unwrap();
        assert!(
            matches!(decision, Decision::Ignore(_)),
            "a refusal that would amplify must be silent, got {decision:?}"
        );
        assert_eq!(admission_of(&context).counters().reflect_rejected, 1);
        assert_eq!(stats.counters(), (0, 0, 1));
    }

    #[test]
    fn padding_plus_response_port_refusal_goes_through_the_guard() {
        // RFC 5780 §6 already refuses PADDING + RESPONSE-PORT with a 400. With
        // the guard on that refusal is produced by `reflection_refusal` — so it
        // is counted, and it is subject to the same "a refusal must not
        // amplify" rule.
        let port = 23480_u16;
        let request = request_with_attributes(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_RESPONSE_PORT, &port.to_be_bytes()),
                (protocol::ATTR_PADDING, &[0_u8; 4]),
            ],
        );
        assert_eq!(request.len(), 36);

        let context = guarded_context(reflect_policy(20, limit::DEFAULT_REFLECT_RATIO));
        let stats = ServerStats::default();
        let decision = decide_guarded(
            &request,
            "198.51.100.9:5000".parse().unwrap(),
            "127.0.0.1:3478".parse().unwrap(),
            Transport::Udp,
            &context,
            TEST_SOFTWARE,
            &stats,
        )
        .unwrap();
        match decision {
            Decision::Respond(response) => assert_eq!(error_details(&response).0, 400),
            other => panic!("expected the §6 400, got {other:?}"),
        }
        assert_eq!(admission_of(&context).counters().reflect_rejected, 1);
        assert_eq!(stats.counters(), (0, 0, 1));

        // With a ratio that cannot afford the 400 the combination is dropped.
        let strict = guarded_context(reflect_policy(20, 0.5));
        assert!(matches!(
            guarded(
                &request,
                "198.51.100.9:5000",
                "127.0.0.1:3478",
                Transport::Udp,
                &strict
            ),
            Decision::Ignore(_)
        ));
    }

    #[test]
    fn change_request_is_only_gated_when_a_plan_exists() {
        // Without --alt-listen a CHANGE-REQUEST cannot move the answer to
        // another address (we hold none), so it is not a reflection vector and
        // must not be refused for its size.
        let request = change_request(TEST_TRANSACTION, protocol::CHANGE_IP);
        assert_eq!(request.len(), 28);
        let without_plan = guarded_context(reflect_policy(40, limit::DEFAULT_REFLECT_RATIO));
        match guarded(
            &request,
            "198.51.100.9:5000",
            "127.0.0.1:3478",
            Transport::Udp,
            &without_plan,
        ) {
            // No plan: the change cannot be honoured, so RFC 5780 §6 makes the
            // answer a small 420 — not a large redirect, and not something the
            // size floor should reject.
            Decision::Respond(response) => {
                let (code, unknown) = error_details(&response);
                assert_eq!(code, 420);
                assert_eq!(unknown, vec![0x00, 0x03]);
            }
            other => panic!("CHANGE-REQUEST without a plan must get a 420, got {other:?}"),
        }
        assert_eq!(admission_of(&without_plan).counters().reflect_rejected, 0);

        // With a plan the same probe can move the source, so the size floor
        // applies.
        let with_plan = alt_listen_context(reflect_policy(40, limit::DEFAULT_REFLECT_RATIO));
        match guarded(
            &request,
            "198.51.100.9:5000",
            "127.0.0.1:3478",
            Transport::Udp,
            &with_plan,
        ) {
            Decision::Respond(response) => assert_eq!(error_details(&response).0, 400),
            other => panic!("a 28-byte CHANGE-REQUEST with a plan must be refused, got {other:?}"),
        }
        assert_eq!(admission_of(&with_plan).counters().reflect_rejected, 1);
    }

    #[test]
    fn reflection_guard_exempts_allowlisted_sources() {
        // `--allow` says "these sources are mine": they are exempt from the
        // amplification rules, which is the documented way to keep a probing
        // network (or the monitoring host) working with a strict guard.
        let context = guarded_context(limit::Policy {
            reflect: Some(limit::Reflect {
                min_request: 40,
                ratio: 0.1,
            }),
            allow: vec!["198.51.100.0/24".parse().unwrap()],
            ..limit::Policy::default()
        });
        let request = minimal_response_port_request(TEST_TRANSACTION, 23480);
        match guarded(
            &request,
            "198.51.100.9:5000",
            "127.0.0.1:3478",
            Transport::Udp,
            &context,
        ) {
            Decision::RespondFrom { to, .. } => assert_eq!(to.port(), 23480),
            other => panic!("an allowlisted source must not be gated, got {other:?}"),
        }
        assert_eq!(admission_of(&context).counters().reflect_rejected, 0);

        // A source outside the block is still gated by the same policy; at ratio
        // 0.1 even the 40-byte 400 would amplify, so the datagram is dropped.
        match guarded(
            &request,
            "203.0.113.9:5000",
            "127.0.0.1:3478",
            Transport::Udp,
            &context,
        ) {
            Decision::Ignore(reason) => assert!(reason.contains("reflection guard")),
            other => panic!("a non-allowlisted source must be gated, got {other:?}"),
        }
        assert_eq!(admission_of(&context).counters().reflect_rejected, 1);
    }

    #[test]
    fn reflection_guard_ignores_plain_binding_and_the_tcp_path() {
        let context = guarded_context(reflect_policy(40, 0.1));
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();

        // A 20-byte plain Binding request has no redirect attribute: it must not
        // be caught by the size rule (that would break every normal client).
        let plain = binding_request(TEST_TRANSACTION);
        assert_eq!(plain.len(), 20);
        match guarded(
            &plain,
            &peer.to_string(),
            &local.to_string(),
            Transport::Udp,
            &context,
        ) {
            Decision::Respond(response) => {
                assert_binding_success(&response, TEST_TRANSACTION, peer)
            }
            other => panic!("plain Binding must still be answered, got {other:?}"),
        }

        // Over TCP a redirect attribute cannot reflect onto a third party (the
        // answer stays on the connection), so the probe is answered in-band.
        let tcp_probe = minimal_response_port_request(TEST_TRANSACTION, 23480);
        match guarded(
            &tcp_probe,
            &peer.to_string(),
            &local.to_string(),
            Transport::Tcp,
            &context,
        ) {
            Decision::Respond(response) => {
                assert_binding_success(&response, TEST_TRANSACTION, peer)
            }
            other => panic!("TCP must answer in-band, got {other:?}"),
        }
        assert_eq!(admission_of(&context).counters().reflect_rejected, 0);
    }

    #[test]
    fn enabled_guard_leaves_plain_answers_byte_identical() {
        // 「开启准入 ≠ 改协议」：同一请求，开了限速得到的字节必须与关闭时一致。
        let request = binding_request([0x92; 12]);
        let peer: SocketAddr = "198.51.100.9:4242".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        let plain = match decide(
            &request,
            peer,
            local,
            Transport::Udp,
            &ServerContext::default(),
            TEST_SOFTWARE,
        )
        .unwrap()
        {
            Decision::Respond(bytes) => bytes,
            other => panic!("expected a response, got {other:?}"),
        };
        let guarded_context = guarded_context(limit::Policy {
            per_ip: Some(limit::Rate::new(100.0, 100.0)),
            ..limit::Policy::default()
        });
        let guarded_bytes = match guarded(
            &request,
            &peer.to_string(),
            &local.to_string(),
            Transport::Udp,
            &guarded_context,
        ) {
            Decision::Respond(bytes) => bytes,
            other => panic!("expected a response, got {other:?}"),
        };
        assert_eq!(guarded_bytes, plain);
    }

    /// Drain whatever a socket has received within `window`.
    async fn drain(socket: &UdpSocket, window: Duration) -> usize {
        let deadline = tokio::time::Instant::now() + window;
        let mut buffer = [0_u8; 512];
        let mut received = 0;
        while let Ok(Ok(_)) = tokio::time::timeout_at(deadline, socket.recv_from(&mut buffer)).await
        {
            received += 1;
        }
        received
    }

    #[tokio::test]
    async fn rate_limit_drops_the_flooding_source_and_spares_another() {
        let socket = Arc::new(udp_socket("127.0.0.1:0".parse().unwrap()).unwrap());
        let address = socket.local_addr().unwrap();
        let admission = limit::Admission::new(limit::Policy {
            per_ip: Some(limit::Rate::new(1.0, 3.0)),
            ..limit::Policy::default()
        })
        .unwrap();
        let context = Arc::new(ServerContext {
            federation: Default::default(),
            plan: None,
            udp: vec![(address, socket.clone())],
            mapped_address: false,
            rfc3489_compat: false,
            hide_software: false,
            respond_fingerprint: false,
            admission: Some(admission.clone()),
            fingerprint: None,
            alternate_server: None,
            alternate_allow_anonymous: false,
            auth: None,

            allow_anonymous_stun: false,
            no_stun: false,
        });
        let stats = Arc::new(ServerStats::default());
        tokio::spawn(serve_udp(
            socket,
            context,
            Arc::from(TEST_SOFTWARE),
            stats.clone(),
        ));

        let flooder = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        // A second loopback source: 127.0.0.0/8 is local on Linux/macOS. If the
        // sandbox refuses it, skip instead of failing on the environment.
        let Ok(neighbour) = UdpSocket::bind("127.0.0.2:0").await else {
            eprintln!("skipping rate-limit e2e: cannot bind 127.0.0.2");
            return;
        };

        for _ in 0..20 {
            flooder
                .send_to(&binding_request([0x90; 12]), address)
                .await
                .unwrap();
        }
        // A one-second window absorbs CI scheduler stalls; all 20 queued datagrams
        // are still decided in one burst, so the rate-limit bound is unchanged.
        let answered = drain(&flooder, Duration::from_millis(1000)).await;
        assert!(
            (1..=6).contains(&answered),
            "a 3-token burst should answer a handful of 20 requests, got {answered}"
        );
        assert!(
            admission.counters().rate_limited_ip >= 14,
            "the rest must be counted as rate limited: {:?}",
            admission.counters()
        );

        // The other source has its own bucket and is not collateral damage.
        neighbour
            .send_to(&binding_request([0x91; 12]), address)
            .await
            .unwrap();
        let mut buffer = [0_u8; 512];
        let (len, from) =
            tokio::time::timeout(Duration::from_secs(5), neighbour.recv_from(&mut buffer))
                .await
                .expect("another source must still be answered")
                .unwrap();
        assert_eq!(from, address);
        assert_binding_success(&buffer[..len], [0x91; 12], neighbour.local_addr().unwrap());
        assert_eq!(stats.counters().1, answered as u64 + 1);
    }

    #[tokio::test]
    async fn max_inflight_actually_drops_udp_datagrams() {
        // Regression: the serial receive loop holds at most one permit, so a cap
        // above 1 could never trigger and `--max-inflight` was a no-op over UDP.
        // With the cap set, each datagram is handed to its own task while it
        // holds a permit — so the cap is reachable and the excess is counted.
        let socket = Arc::new(udp_socket("127.0.0.1:0".parse().unwrap()).unwrap());
        let address = socket.local_addr().unwrap();
        let admission = limit::Admission::new(limit::Policy {
            max_inflight: Some(1),
            ..limit::Policy::default()
        })
        .unwrap();
        let context = Arc::new(ServerContext {
            federation: Default::default(),
            plan: None,
            udp: vec![(address, socket.clone())],
            mapped_address: false,
            rfc3489_compat: false,
            hide_software: false,
            respond_fingerprint: false,
            admission: Some(admission.clone()),
            fingerprint: None,
            alternate_server: None,
            alternate_allow_anonymous: false,
            auth: None,

            allow_anonymous_stun: false,
            no_stun: false,
        });
        let stats = Arc::new(ServerStats::default());
        tokio::spawn(serve_udp(
            socket,
            context,
            Arc::from(TEST_SOFTWARE),
            stats.clone(),
        ));

        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        for _ in 0..300 {
            client
                .send_to(&binding_request([0x96; 12]), address)
                .await
                .unwrap();
        }
        let answered = drain(&client, Duration::from_millis(500)).await;
        // `#[tokio::test]` runs on a current-thread runtime: the spawned
        // handlers only get polled when the receive loop yields, so the single
        // slot is still held for the following datagrams — the excess must be
        // refused *and counted*, not silently serialised.
        assert!(
            answered < 300,
            "a one-slot cap must refuse some of the 300 datagrams (answered {answered})"
        );
        assert!(
            admission.counters().inflight_dropped > 0,
            "the cap must show up in the counters: {:?}",
            admission.counters()
        );

        // The cap is not a latch: once the queue settles a new request is served.
        let _ = drain(&client, Duration::from_millis(200)).await;
        client
            .send_to(&binding_request([0x97; 12]), address)
            .await
            .unwrap();
        let mut buffer = [0_u8; 512];
        let (len, _) = tokio::time::timeout(Duration::from_secs(5), client.recv_from(&mut buffer))
            .await
            .expect("the server must recover once permits are released")
            .unwrap();
        assert_binding_success(&buffer[..len], [0x97; 12], client.local_addr().unwrap());
    }

    #[tokio::test]
    async fn deny_list_refuses_one_source_without_touching_the_other() {
        let socket = Arc::new(udp_socket("127.0.0.1:0".parse().unwrap()).unwrap());
        let address = socket.local_addr().unwrap();
        let context = Arc::new(ServerContext {
            federation: Default::default(),
            plan: None,
            udp: vec![(address, socket.clone())],
            mapped_address: false,
            rfc3489_compat: false,
            hide_software: false,
            respond_fingerprint: false,
            admission: Some(
                limit::Admission::new(limit::Policy {
                    deny: vec!["127.0.0.1/32".parse().unwrap()],
                    ..limit::Policy::default()
                })
                .unwrap(),
            ),
            fingerprint: None,
            alternate_server: None,
            alternate_allow_anonymous: false,
            auth: None,

            allow_anonymous_stun: false,
            no_stun: false,
        });
        let stats = Arc::new(ServerStats::default());
        tokio::spawn(serve_udp(
            socket,
            context.clone(),
            Arc::from(TEST_SOFTWARE),
            stats.clone(),
        ));

        let Ok(denied) = UdpSocket::bind("127.0.0.1:0").await else {
            return;
        };
        let Ok(allowed) = UdpSocket::bind("127.0.0.2:0").await else {
            eprintln!("skipping deny-list e2e: cannot bind 127.0.0.2");
            return;
        };
        denied
            .send_to(&binding_request([0x92; 12]), address)
            .await
            .unwrap();
        assert_eq!(
            drain(&denied, Duration::from_millis(300)).await,
            0,
            "--deny 127.0.0.1/32 must drop the request outright"
        );

        allowed
            .send_to(&binding_request([0x93; 12]), address)
            .await
            .unwrap();
        let mut buffer = [0_u8; 512];
        let (len, _) = tokio::time::timeout(Duration::from_secs(5), allowed.recv_from(&mut buffer))
            .await
            .expect("a source outside --deny must be answered")
            .unwrap();
        assert_binding_success(&buffer[..len], [0x93; 12], allowed.local_addr().unwrap());
        assert_eq!(stats.counters(), (2, 1, 1));
    }

    // ---------- 协议闭环（FINGERPRINT / 300 / 500） ----------

    /// A request whose `FINGERPRINT` (RFC 5389 §15.5) is the last attribute.
    fn request_with_fingerprint(transaction_id: [u8; 12], attributes: &[(u16, &[u8])]) -> Vec<u8> {
        let mut bytes = request_with_attributes(transaction_id, attributes);
        // The header Length must already include the 8-byte attribute before the
        // CRC is computed (RFC 5389 §15.5), so set it first, then checksum.
        let body_len = (bytes.len() - HEADER_LEN + 8) as u16;
        bytes[2..4].copy_from_slice(&body_len.to_be_bytes());
        let value = protocol::fingerprint_value(&bytes);
        bytes.extend_from_slice(&protocol::ATTR_FINGERPRINT.to_be_bytes());
        bytes.extend_from_slice(&4_u16.to_be_bytes());
        bytes.extend_from_slice(&value.to_be_bytes());
        bytes
    }

    /// Assert the response ends with a valid, independently recomputable
    /// `FINGERPRINT` (`--fingerprint`) and has no attribute after it.
    fn assert_response_fingerprint(response: &[u8]) {
        assert_eq!(
            protocol::check_fingerprint(response),
            protocol::FingerprintVerdict::Valid
        );
        let message = protocol::parse(response).expect("response must parse");
        let types: Vec<u16> = protocol::attributes(message.body)
            .map(|attribute| attribute.attr_type)
            .collect();
        assert_eq!(
            types.last(),
            Some(&protocol::ATTR_FINGERPRINT),
            "FINGERPRINT must be the last attribute"
        );
        let declared = usize::from(u16::from_be_bytes([response[2], response[3]]));
        assert_eq!(declared, response.len() - HEADER_LEN);
        let prefix = &response[..response.len() - protocol::FINGERPRINT_ATTRIBUTE_LEN];
        let value = u32::from_be_bytes(response[response.len() - 4..].try_into().unwrap());
        assert_eq!(
            value,
            crate::crc32::crc32(prefix) ^ protocol::FINGERPRINT_XOR
        );
    }

    fn with_response_fingerprint(context: ServerContext) -> ServerContext {
        ServerContext {
            respond_fingerprint: true,
            ..context
        }
    }

    /// Append one zero-valued attribute *after* an existing FINGERPRINT.
    fn append_attribute(mut request: Vec<u8>, attr_type: u16) -> Vec<u8> {
        let grown = u16::from_be_bytes([request[2], request[3]]) + 4;
        request[2..4].copy_from_slice(&grown.to_be_bytes());
        request.extend_from_slice(&attr_type.to_be_bytes());
        request.extend_from_slice(&0_u16.to_be_bytes());
        request
    }

    fn protocol_context(
        fingerprint: Option<FingerprintAction>,
        alternate_server: Option<SocketAddr>,
    ) -> ServerContext {
        ServerContext {
            fingerprint,
            alternate_server,
            ..ServerContext::default()
        }
    }

    /// A UDP server whose only configuration is the protocol-closure feature
    /// under test (no plan, no guard): the bytes are the frozen default ones.
    async fn udp_server_with_protocol(
        fingerprint: Option<FingerprintAction>,
        alternate_server: Option<SocketAddr>,
        alternate_allow_anonymous: bool,
    ) -> (SocketAddr, Arc<ServerStats>) {
        let socket = Arc::new(udp_socket("127.0.0.1:0".parse().unwrap()).unwrap());
        let address = socket.local_addr().unwrap();
        let context = Arc::new(ServerContext {
            udp: vec![(address, socket.clone())],
            alternate_allow_anonymous,
            ..protocol_context(fingerprint, alternate_server)
        });
        let stats = Arc::new(ServerStats::default());
        tokio::spawn(serve_udp(
            socket,
            context,
            Arc::from(TEST_SOFTWARE),
            stats.clone(),
        ));
        (address, stats)
    }

    #[test]
    fn fingerprint_check_is_off_and_the_action_needs_it() {
        assert_eq!(fingerprint_policy(&Args::default()), Ok(None));

        let cli = Cli::try_parse_from(["rstun", "server", "--check-fingerprint"]).unwrap();
        let Command::Server(args) = cli.command;
        assert_eq!(
            fingerprint_policy(&args),
            Ok(Some(FingerprintAction::Answer))
        );

        let cli = Cli::try_parse_from([
            "rstun",
            "server",
            "--check-fingerprint",
            "--fingerprint-action",
            "drop",
        ])
        .unwrap();
        let Command::Server(args) = cli.command;
        assert_eq!(fingerprint_policy(&args), Ok(Some(FingerprintAction::Drop)));

        // A `drop` action without the switch would be a silent no-op: refused.
        let cli = Cli::try_parse_from(["rstun", "server", "--fingerprint-action", "drop"]).unwrap();
        let Command::Server(args) = cli.command;
        let error = fingerprint_policy(&args).unwrap_err();
        assert!(error.contains("--check-fingerprint"), "{error}");
        // An unknown action is a clap usage error, not a silent default.
        assert!(
            Cli::try_parse_from(["rstun", "server", "--fingerprint-action", "explode"]).is_err()
        );
    }

    #[tokio::test]
    async fn fingerprint_five_states_over_udp() {
        let (address, stats) =
            udp_server_with_protocol(Some(FingerprintAction::Answer), None, false).await;
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let transaction_id = [0xa1; 12];
        let valid = request_with_fingerprint(transaction_id, &[]);
        assert_eq!(valid.len(), HEADER_LEN + 8);

        // 1) Correct fingerprint -> the ordinary Binding success.
        let (response, _) = udp_exchange(&client, address, &valid).await;
        assert_binding_success(&response, transaction_id, client.local_addr().unwrap());
        assert_eq!(stats.fingerprint_rejected(), 0);

        // 2) Wrong CRC -> 400 Bad Request (not a success, not silence).
        let mut mismatch = valid.clone();
        let last = mismatch.len() - 1;
        mismatch[last] ^= 0xff;
        let (response, _) = udp_exchange(&client, address, &mismatch).await;
        assert_eq!(error_details(&response).0, 400);
        assert_eq!(stats.fingerprint_rejected(), 1);
        assert_eq!(stats.counters(), (2, 2, 0));

        // 3) FINGERPRINT followed by another attribute -> 400, even though the
        //    CRC bytes themselves would still be right for that prefix.
        let misplaced = append_attribute(valid.clone(), protocol::ATTR_PADDING);
        let (response, _) = udp_exchange(&client, address, &misplaced).await;
        assert_eq!(error_details(&response).0, 400);
        assert_eq!(stats.fingerprint_rejected(), 2);

        // 4) `--fingerprint-action drop`: the same wrong CRC gets no answer,
        //    but is counted (both as a drop and as a fingerprint rejection).
        let (drop_address, drop_stats) =
            udp_server_with_protocol(Some(FingerprintAction::Drop), None, false).await;
        client.send_to(&mismatch, drop_address).await.unwrap();
        let mut buffer = [0_u8; 256];
        assert!(
            tokio::time::timeout(Duration::from_millis(300), client.recv_from(&mut buffer))
                .await
                .is_err(),
            "drop mode must stay silent"
        );
        assert_eq!(drop_stats.counters(), (1, 0, 1));
        assert_eq!(drop_stats.fingerprint_rejected(), 1);

        // 5) Default (switch off): a broken FINGERPRINT is ignored and the
        //    response is byte-identical to the one for a bare request.
        let (plain_address, plain_stats) = udp_server_with_protocol(None, None, false).await;
        let (response, _) = udp_exchange(&client, plain_address, &mismatch).await;
        assert_binding_success(&response, transaction_id, client.local_addr().unwrap());
        let (bare, _) =
            udp_exchange(&client, plain_address, &binding_request(transaction_id)).await;
        assert_eq!(response, bare, "the attribute must not change any byte");
        assert_eq!(plain_stats.fingerprint_rejected(), 0);
    }

    #[test]
    fn fingerprint_guard_uses_the_request_method_in_the_400() {
        // A non-Binding request with a broken FINGERPRINT keeps its own method in
        // the error response (RFC 5389 §7.3.1), like every other 400.
        let mut request = request_with_fingerprint([0xa2; 12], &[]);
        request[0..2].copy_from_slice(&0x0003_u16.to_be_bytes());
        let context = protocol_context(Some(FingerprintAction::Answer), None);
        match guarded(
            &request,
            "198.51.100.9:5000",
            "127.0.0.1:3478",
            Transport::Udp,
            &context,
        ) {
            Decision::Respond(response) => {
                let msg_type = u16::from_be_bytes([response[0], response[1]]);
                assert_eq!(msg_type, 0x0113, "Allocate error response");
                assert_eq!(error_details(&response).0, 400);
            }
            other => panic!("expected a 400, got {other:?}"),
        }
    }

    #[test]
    fn response_fingerprint_is_off_by_default_and_appended_when_enabled() {
        let request = binding_request([0xc1; 12]);
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();

        let default_response = success_bytes(guarded(
            &request,
            &peer.to_string(),
            &local.to_string(),
            Transport::Udp,
            &ServerContext::default(),
        ));
        assert!(
            !attribute_types(&default_response).contains(&protocol::ATTR_FINGERPRINT),
            "the default response must not carry FINGERPRINT"
        );

        let context = with_response_fingerprint(ServerContext::default());
        let response = success_bytes(guarded(
            &request,
            &peer.to_string(),
            &local.to_string(),
            Transport::Udp,
            &context,
        ));
        assert_eq!(
            response,
            protocol::append_fingerprint(default_response.clone())
        );
        assert_eq!(response.len(), default_response.len() + 8);
        assert_response_fingerprint(&response);
        assert_binding_success(&response, [0xc1; 12], peer);
    }

    #[test]
    fn response_fingerprint_is_last_on_success_error_and_redirect_paths() {
        let request = binding_request([0xc2; 12]);
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        let peer_text = peer.to_string();
        let local_text = local.to_string();
        let fingerprint_only = || with_response_fingerprint(ServerContext::default());

        // 200 success.
        let response = success_bytes(guarded(
            &request,
            &peer_text,
            &local_text,
            Transport::Udp,
            &fingerprint_only(),
        ));
        assert_binding_success(&response, [0xc2; 12], peer);
        assert_response_fingerprint(&response);

        // 420 unknown comprehension-required attribute.
        let unknown = request_with_attribute([0xc3; 12], 0x0033, &[]);
        let response = success_bytes(guarded(
            &unknown,
            &peer_text,
            &local_text,
            Transport::Udp,
            &fingerprint_only(),
        ));
        assert_eq!(error_details(&response).0, 420);
        assert_response_fingerprint(&response);

        // 400 Bad Request (PADDING + RESPONSE-PORT, RFC 5780 §6).
        let combo = request_with_attributes(
            [0xc4; 12],
            &[
                (protocol::ATTR_RESPONSE_PORT, &23480_u16.to_be_bytes()),
                (protocol::ATTR_PADDING, &[0_u8; 4]),
            ],
        );
        let response = success_bytes(guarded(
            &combo,
            &peer_text,
            &local_text,
            Transport::Udp,
            &fingerprint_only(),
        ));
        assert_eq!(error_details(&response).0, 400);
        assert_response_fingerprint(&response);

        // 401 challenge (long-term credentials, no integrity attribute).
        let auth_context = with_response_fingerprint(with_auth(long_term_auth(false)));
        let response = success_bytes(guarded(
            &request,
            &peer_text,
            &local_text,
            Transport::Udp,
            &auth_context,
        ));
        assert_eq!(error_details(&response).0, 401);
        let types = attribute_types(&response);
        for expected in [
            protocol::ATTR_REALM,
            protocol::ATTR_NONCE,
            auth::ATTR_PASSWORD_ALGORITHMS,
        ] {
            assert!(
                types.contains(&expected),
                "the 401 must still carry 0x{expected:04x}"
            );
        }
        assert_response_fingerprint(&response);

        // 300 Try Alternate (anonymous opt-in keeps it unsigned).
        let anonymous = ServerContext {
            alternate_server: Some("192.0.2.9:3478".parse().unwrap()),
            alternate_allow_anonymous: true,
            respond_fingerprint: true,
            ..ServerContext::default()
        };
        let response = success_bytes(guarded(
            &request,
            &peer_text,
            &local_text,
            Transport::Udp,
            &anonymous,
        ));
        assert_eq!(error_details(&response).0, 300);
        assert_response_fingerprint(&response);
    }

    #[test]
    fn response_fingerprint_on_438_stale_nonce_is_last() {
        let auth = long_term_auth(false);
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        // A nonce issued two hours ago has already expired (default lifetime 1h).
        let stale_nonce = auth.issue_nonce(peer, SystemTime::now() - Duration::from_secs(7200));
        let context = ServerContext {
            auth: Some(auth),
            respond_fingerprint: true,
            ..ServerContext::default()
        };
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Md5);
        let signed = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, stale_nonce.as_bytes()),
            ],
            &identity,
        );
        let response = success_bytes(guarded(
            &signed,
            &peer.to_string(),
            &local.to_string(),
            Transport::Udp,
            &context,
        ));
        assert_eq!(error_details(&response).0, 438);
        assert!(attribute_types(&response).contains(&protocol::ATTR_NONCE));
        assert_response_fingerprint(&response);
    }

    #[test]
    fn response_fingerprint_coexists_with_message_integrity_and_padding() {
        let auth = long_term_auth(false);
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        let nonce = auth.issue_nonce(peer, SystemTime::now());
        let context = ServerContext {
            auth: Some(auth),
            respond_fingerprint: true,
            ..ServerContext::default()
        };
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Md5);
        // PADDING must be before MESSAGE-INTEGRITY in a request (attributes
        // after MI are ignored); append_integrity puts MI at the very end.
        let frame = request_with_attributes(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
                (protocol::ATTR_PADDING, &[0_u8; 8]),
            ],
        );
        let signed = auth::append_integrity(frame, &identity.key);
        let response = success_bytes(guarded(
            &signed,
            &peer.to_string(),
            &local.to_string(),
            Transport::Udp,
            &context,
        ));
        assert_binding_success(&response, TEST_TRANSACTION, peer);
        let types = attribute_types(&response);
        assert!(types.contains(&protocol::ATTR_MESSAGE_INTEGRITY));
        assert_eq!(
            &types[types.len() - 2..],
            &[protocol::ATTR_PADDING, protocol::ATTR_FINGERPRINT],
            "MI goes before PADDING and FINGERPRINT stays last"
        );
        assert!(auth::verify_integrity(
            &response,
            &identity.key,
            auth::KeyAlgorithm::Md5
        ));
        assert_response_fingerprint(&response);
    }

    #[test]
    fn response_fingerprint_on_signed_300_keeps_integrity_verifiable() {
        let auth = long_term_auth(false);
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        let nonce = auth.issue_nonce(peer, SystemTime::now());
        let context = ServerContext {
            auth: Some(auth),
            alternate_server: Some("192.0.2.9:3478".parse().unwrap()),
            respond_fingerprint: true,
            ..ServerContext::default()
        };
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Md5);
        let signed = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
            ],
            &identity,
        );
        let response = success_bytes(guarded(
            &signed,
            &peer.to_string(),
            &local.to_string(),
            Transport::Udp,
            &context,
        ));
        assert_eq!(error_details(&response).0, 300);
        assert!(attribute_types(&response).contains(&protocol::ATTR_MESSAGE_INTEGRITY));
        assert!(auth::verify_integrity(
            &response,
            &identity.key,
            auth::KeyAlgorithm::Md5
        ));
        assert_response_fingerprint(&response);
    }

    #[test]
    fn response_fingerprint_combines_with_check_fingerprint() {
        let context = ServerContext {
            fingerprint: Some(FingerprintAction::Answer),
            respond_fingerprint: true,
            ..ServerContext::default()
        };
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        let peer_text = peer.to_string();
        let local_text = local.to_string();

        // A valid request FINGERPRINT is accepted and the answer gets its own.
        let valid = request_with_fingerprint([0xc5; 12], &[]);
        let response = success_bytes(guarded(
            &valid,
            &peer_text,
            &local_text,
            Transport::Udp,
            &context,
        ));
        assert_binding_success(&response, [0xc5; 12], peer);
        assert_response_fingerprint(&response);

        // A bad request FINGERPRINT still gets 400, also finalized.
        let mut mismatch = valid.clone();
        let last = mismatch.len() - 1;
        mismatch[last] ^= 0xff;
        let response = success_bytes(guarded(
            &mismatch,
            &peer_text,
            &local_text,
            Transport::Udp,
            &context,
        ));
        assert_eq!(error_details(&response).0, 400);
        assert_response_fingerprint(&response);
    }

    #[test]
    fn reflection_estimate_includes_the_response_fingerprint() {
        // 28-byte alt-listen probe: 68 bytes + 8 fingerprint = 76, exactly
        // allowed(28) = max(56, 76) = 76 -> still answered.
        let context = with_response_fingerprint(alt_listen_context(reflect_policy(
            limit::DEFAULT_REFLECT_MIN_REQUEST,
            limit::DEFAULT_REFLECT_RATIO,
        )));
        let small = minimal_response_port_request(TEST_TRANSACTION, 23480);
        let bytes = success_bytes(guarded(
            &small,
            "198.51.100.9:5000",
            "127.0.0.1:3478",
            Transport::Udp,
            &context,
        ));
        assert_eq!(bytes.len(), 76);
        assert_eq!(
            attribute_types(&bytes),
            vec![
                protocol::ATTR_XOR_MAPPED_ADDRESS,
                protocol::ATTR_MAPPED_ADDRESS,
                protocol::ATTR_RESPONSE_ORIGIN,
                protocol::ATTR_OTHER_ADDRESS,
                protocol::ATTR_FINGERPRINT
            ]
        );
        assert_response_fingerprint(&bytes);
        assert_eq!(admission_of(&context).counters().reflect_rejected, 0);

        // 40-byte probe: 88 + 8 = 96 > allowed(40) = 88 -> refused. The 400
        // itself is 40 + 8 = 48 bytes and still clears the strict ratio.
        let context = with_response_fingerprint(alt_listen_context(reflect_policy(
            limit::DEFAULT_REFLECT_MIN_REQUEST,
            limit::DEFAULT_REFLECT_RATIO,
        )));
        let big = forty_byte_response_port_request(TEST_TRANSACTION, 23480);
        match guarded(
            &big,
            "198.51.100.9:5000",
            "127.0.0.1:3478",
            Transport::Udp,
            &context,
        ) {
            Decision::Respond(bytes) => {
                assert_eq!(error_details(&bytes).0, 400);
                assert_eq!(bytes.len(), 48);
                assert_response_fingerprint(&bytes);
            }
            other => panic!("expected a 400 refusal, got {other:?}"),
        }
        assert_eq!(admission_of(&context).counters().reflect_rejected, 1);

        // The refusal's own amplification check is measured after the +8:
        // with ratio 1.1 a 40-byte request may only receive 44 bytes, so the
        // 48-byte finalized 400 is dropped instead of sent.
        let context = with_response_fingerprint(alt_listen_context(reflect_policy(
            limit::DEFAULT_REFLECT_MIN_REQUEST,
            1.1,
        )));
        assert!(matches!(
            guarded(
                &big,
                "198.51.100.9:5000",
                "127.0.0.1:3478",
                Transport::Udp,
                &context
            ),
            Decision::Ignore(_)
        ));
        assert_eq!(admission_of(&context).counters().reflect_rejected, 1);

        // Strict alternate-server estimate: signed 300 / 401 challenge +8 still
        // drives the refusal.
        let context = ServerContext {
            alternate_server: Some("192.0.2.9:3478".parse().unwrap()),
            respond_fingerprint: true,
            ..with_auth(long_term_auth(false))
        };
        let context = ServerContext {
            admission: guarded_context(reflect_policy(20, limit::DEFAULT_REFLECT_RATIO)).admission,
            ..context
        };
        match guarded(
            &small,
            "198.51.100.9:5000",
            "127.0.0.1:3478",
            Transport::Udp,
            &context,
        ) {
            Decision::Respond(bytes) => {
                assert_eq!(error_details(&bytes).0, 400);
                assert_eq!(bytes.len(), 48);
                assert_response_fingerprint(&bytes);
            }
            other => panic!("expected the reflection refusal, got {other:?}"),
        }
        assert_eq!(admission_of(&context).counters().reflect_rejected, 1);
    }

    #[test]
    fn no_software_attribute_omits_software_from_binding_success_only() {
        let request = binding_request([0xd1; 12]);
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        let peer_text = peer.to_string();
        let local_text = local.to_string();

        // Default: SOFTWARE is present (byte-frozen default).
        let default = success_bytes(guarded(
            &request,
            &peer_text,
            &local_text,
            Transport::Udp,
            &ServerContext::default(),
        ));
        assert!(attribute_types(&default).contains(&protocol::ATTR_SOFTWARE));

        // Hidden: STUN Binding success has no SOFTWARE, default shape otherwise.
        let hidden_context = ServerContext {
            hide_software: true,
            ..ServerContext::default()
        };
        let hidden = success_bytes(guarded(
            &request,
            &peer_text,
            &local_text,
            Transport::Udp,
            &hidden_context,
        ));
        assert_eq!(
            attribute_types(&hidden),
            vec![protocol::ATTR_XOR_MAPPED_ADDRESS]
        );
        assert_eq!(hidden.len(), 32);
        assert_binding_success(&hidden, [0xd1; 12], peer);

        // It overrides the small-probe omission too: even a probe the guard
        // would treat differently never sees SOFTWARE.
        let guarded_hidden = ServerContext {
            hide_software: true,
            ..alt_listen_context(reflect_policy(20, limit::DEFAULT_REFLECT_RATIO))
        };
        let big = forty_byte_response_port_request(TEST_TRANSACTION, 23480);
        let response = success_bytes(guarded(
            &big,
            &peer_text,
            &local_text,
            Transport::Udp,
            &guarded_hidden,
        ));
        assert!(!attribute_types(&response).contains(&protocol::ATTR_SOFTWARE));
        assert_eq!(
            response.len(),
            68,
            "XOR + MAPPED + RFC 5780 pair, no SOFTWARE"
        );
        assert_eq!(admission_of(&guarded_hidden).counters().reflect_rejected, 0);

        // Combines with --mapped-address and --fingerprint.
        let combined = ServerContext {
            hide_software: true,
            respond_fingerprint: true,
            mapped_address: true,
            ..ServerContext::default()
        };
        let response = success_bytes(guarded(
            &request,
            &peer_text,
            &local_text,
            Transport::Udp,
            &combined,
        ));
        assert_eq!(
            attribute_types(&response),
            vec![
                protocol::ATTR_XOR_MAPPED_ADDRESS,
                protocol::ATTR_MAPPED_ADDRESS,
                protocol::ATTR_FINGERPRINT
            ]
        );
        assert_response_fingerprint(&response);

        // And with RFC 5780: still no SOFTWARE, FINGERPRINT stays last.
        let rfc5780 = ServerContext {
            hide_software: true,
            respond_fingerprint: true,
            plan: Some(rfc5780::Plan::new(
                "127.0.0.1:3478".parse().unwrap(),
                "127.0.0.2".parse().unwrap(),
                3479,
            )),
            ..ServerContext::default()
        };
        let response = success_bytes(guarded(
            &request,
            &peer_text,
            "127.0.0.1:3478",
            Transport::Udp,
            &rfc5780,
        ));
        assert_eq!(
            attribute_types(&response),
            vec![
                protocol::ATTR_XOR_MAPPED_ADDRESS,
                protocol::ATTR_MAPPED_ADDRESS,
                protocol::ATTR_RESPONSE_ORIGIN,
                protocol::ATTR_OTHER_ADDRESS,
                protocol::ATTR_FINGERPRINT
            ]
        );
        assert_response_fingerprint(&response);
    }

    #[test]
    fn response_fingerprint_survives_maximum_padding() {
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        let peer_text = peer.to_string();
        let local_text = local.to_string();

        // Largest request PADDING with only the attribute itself: body
        // 4 + 65528 = 65532 (the largest 4-byte-multiple body).
        let padding = vec![0_u8; 65528];
        let request =
            request_with_attributes([0xd6; 12], &[(protocol::ATTR_PADDING, padding.as_slice())]);
        assert_eq!(request.len(), HEADER_LEN + 65532);
        let context = with_response_fingerprint(ServerContext::default());
        let response = success_bytes(guarded(
            &request,
            &peer_text,
            &local_text,
            Transport::Udp,
            &context,
        ));
        assert_eq!(response.len(), HEADER_LEN + 65532);
        assert_eq!(
            usize::from(u16::from_be_bytes([response[2], response[3]])),
            65532
        );
        assert_response_fingerprint(&response);
        let message = protocol::parse(&response).unwrap();
        assert_eq!(
            protocol::padding_len(message.body),
            Some(65492),
            "PADDING is clamped to leave room for the fingerprint"
        );

        // Short-term auth + RFC 5780 with the largest request PADDING that
        // still fits alongside USERNAME + MI: body 8 + 4 + 65496 + 24 = 65532.
        // The reserve must cover both MI and FINGERPRINT and clamp PADDING.
        let short_auth = auth::Auth::short_term(vec![auth::User {
            username: "u".to_string(),
            password: "pass".to_string(),
        }]);
        let context = ServerContext {
            auth: Some(short_auth),
            respond_fingerprint: true,
            plan: Some(rfc5780::Plan::new(
                local,
                "127.0.0.2".parse().unwrap(),
                3479,
            )),
            ..ServerContext::default()
        };
        let identity = auth::Identity {
            username: "u".to_string(),
            key: b"pass".to_vec(),
            integrity: auth::KeyAlgorithm::Md5,
        };
        let padding = vec![0_u8; 65496];
        let frame = request_with_attributes(
            [0xd7; 12],
            &[
                (protocol::ATTR_USERNAME, b"u"),
                (protocol::ATTR_PADDING, padding.as_slice()),
            ],
        );
        let signed = auth::append_integrity(frame, &identity.key);
        assert_eq!(signed.len(), HEADER_LEN + 65532);
        let response = success_bytes(guarded(
            &signed,
            &peer_text,
            &local_text,
            Transport::Udp,
            &context,
        ));
        assert_eq!(response.len(), HEADER_LEN + 65532);
        assert_eq!(
            usize::from(u16::from_be_bytes([response[2], response[3]])),
            65532
        );
        assert!(response_is_encodable(&response));
        assert_response_fingerprint(&response);
        assert!(auth::verify_integrity(
            &response,
            &identity.key,
            auth::KeyAlgorithm::Md5
        ));
        let types = attribute_types(&response);
        assert_eq!(
            &types[types.len() - 3..],
            &[
                protocol::ATTR_MESSAGE_INTEGRITY,
                protocol::ATTR_PADDING,
                protocol::ATTR_FINGERPRINT
            ]
        );
        let message = protocol::parse(&response).unwrap();
        let echoed_padding = protocol::attributes(message.body)
            .find(|attribute| attribute.attr_type == protocol::ATTR_PADDING)
            .expect("PADDING attribute")
            .value
            .len();
        assert_eq!(echoed_padding, 65432);

        // Long-term explicit negotiation answers MI-SHA256 (36B) even when the
        // request was signed with legacy MI (24B). With a compact realm the
        // response is larger than the maximum-size request, so its PADDING is
        // clamped for the 36B integrity attribute + FINGERPRINT reserve.
        let long_auth = auth::Auth::long_term(
            "r".to_string(),
            b"nonce-secret".to_vec(),
            vec![auth::User {
                username: "u".to_string(),
                password: "pass".to_string(),
            }],
            Duration::from_secs(auth::DEFAULT_NONCE_LIFETIME),
            false,
        );
        let nonce = long_auth.issue_nonce(peer, SystemTime::now());
        let context = ServerContext {
            auth: Some(long_auth),
            respond_fingerprint: true,
            plan: Some(rfc5780::Plan::new(
                local,
                "127.0.0.2".parse().unwrap(),
                3479,
            )),
            ..ServerContext::default()
        };
        let key = auth::long_term_key(auth::KeyAlgorithm::Sha256, "u", "r", "pass");
        let list = [0_u8, 1, 0, 0, 0, 2, 0, 0];
        let algorithm = [0_u8, 2, 0, 0];
        let long_padding = vec![0_u8; 65428];
        let frame = request_with_attributes(
            [0xe7; 12],
            &[
                (protocol::ATTR_USERNAME, b"u"),
                (protocol::ATTR_REALM, b"r"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
                (auth::ATTR_PASSWORD_ALGORITHMS, &list),
                (protocol::ATTR_PASSWORD_ALGORITHM, &algorithm),
                (protocol::ATTR_PADDING, long_padding.as_slice()),
            ],
        );
        let signed = auth::append_integrity_with(frame, &key, auth::KeyAlgorithm::Md5);
        assert_eq!(signed.len(), HEADER_LEN + 65532);
        let response = success_bytes(guarded(
            &signed,
            &peer_text,
            &local_text,
            Transport::Udp,
            &context,
        ));
        assert_eq!(response.len(), HEADER_LEN + 65532);
        assert_eq!(
            usize::from(u16::from_be_bytes([response[2], response[3]])),
            65532
        );
        assert!(response_is_encodable(&response));
        assert_response_fingerprint(&response);
        assert!(auth::verify_integrity(
            &response,
            &key,
            auth::KeyAlgorithm::Sha256
        ));
        let types = attribute_types(&response);
        assert_eq!(
            &types[types.len() - 3..],
            &[
                protocol::ATTR_MESSAGE_INTEGRITY_SHA256,
                protocol::ATTR_PADDING,
                protocol::ATTR_FINGERPRINT
            ]
        );
        let message = protocol::parse(&response).unwrap();
        let echoed_padding = protocol::attributes(message.body)
            .find(|attribute| attribute.attr_type == protocol::ATTR_PADDING)
            .expect("PADDING attribute")
            .value
            .len();
        assert_eq!(echoed_padding, 65420);
    }

    #[test]
    fn response_fingerprint_leaves_500_and_non_response_decisions_alone() {
        let context = with_response_fingerprint(ServerContext::default());
        let request = binding_request([0xd8; 12]);

        // 500 Server Error is emitted below `decide`: fixed 40 bytes, no
        // FINGERPRINT even with the switch on.
        let error = server_error_bytes(&request, protocol::ERROR_SERVER_ERROR)
            .expect("the request parses enough for a 500");
        assert_eq!(error.len(), 40);
        assert!(!attribute_types(&error).contains(&protocol::ATTR_FINGERPRINT));
        let parsed = protocol::parse(&request).unwrap();
        assert_eq!(
            error,
            protocol::server_error_response(&parsed.transaction_id, BINDING_METHOD)
        );

        // TURN / ignored decisions pass through finalize untouched.
        let payload = vec![0x01, 0x03, 0x00, 0x00, 0x21, 0x12, 0xa4, 0x42];
        match finalize_decision(
            Decision::Bind {
                response: payload.clone(),
                id: 7,
            },
            &context,
        ) {
            Decision::Bind { response, id } => {
                assert_eq!(id, 7);
                assert_eq!(response, payload);
            }
            other => panic!("expected Bind, got {other:?}"),
        }
        match finalize_decision(
            Decision::BoundRemote {
                response: payload.clone(),
                owner: "node-b".to_string(),
            },
            &context,
        ) {
            Decision::BoundRemote { response, owner } => {
                assert_eq!(owner, "node-b");
                assert_eq!(response, payload);
            }
            other => panic!("expected BoundRemote, got {other:?}"),
        }
        assert!(matches!(
            finalize_decision(Decision::Ignore("not a request"), &context),
            Decision::Ignore("not a request")
        ));

        // Non-Binding methods answered by the STUN decision path keep their
        // own `<method> Error Response 400` and are finalized too.
        let mut allocate = binding_request([0xd9; 12]);
        allocate[0..2].copy_from_slice(&0x0003_u16.to_be_bytes());
        let response = success_bytes(guarded(
            &allocate,
            "198.51.100.9:5000",
            "127.0.0.1:3478",
            Transport::Udp,
            &context,
        ));
        assert_eq!(u16::from_be_bytes([response[0], response[1]]), 0x0113);
        assert_eq!(error_details(&response).0, 400);
        assert_response_fingerprint(&response);
    }

    #[tokio::test]
    async fn turn_responses_keep_software_and_skip_fingerprint_when_switches_on() {
        let auth_impl = long_term_auth(false);
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let socket = Arc::new(udp_socket("127.0.0.1:0".parse().unwrap()).unwrap());
        let local = socket.local_addr().unwrap();
        let nonce = auth_impl.issue_nonce(peer, SystemTime::now());
        let context = ServerContext {
            auth: Some(auth_impl),
            udp: vec![(local, socket)],
            hide_software: true,
            respond_fingerprint: true,
            ..ServerContext::default()
        };
        let turn = turn::Turn::new(turn::Config::default(), "rstun/test");
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Md5);
        let signed = |method: u16, transaction_id: [u8; 12], attributes: &[(u16, &[u8])]| {
            let mut body = Vec::new();
            for (attr_type, value) in attributes {
                protocol::push_attribute(&mut body, *attr_type, value);
            }
            let frame = protocol::encode_message(
                protocol::message_type(method, MessageClass::Request),
                &protocol::TransactionId(transaction_id),
                &body,
            );
            auth::seal(frame, &identity)
        };

        let transport = [17_u8, 0, 0, 0];
        let lifetime = 300_u32.to_be_bytes();
        let allocate = signed(
            turn::ALLOCATE_METHOD,
            [0xda; 12],
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
                (turn::ATTR_REQUESTED_TRANSPORT, transport.as_slice()),
                (turn::ATTR_LIFETIME, lifetime.as_slice()),
            ],
        );
        let decision = turn
            .handle(
                &allocate,
                peer,
                local,
                turn::ClientTransport::Udp,
                &context,
                None,
            )
            .await
            .expect("TURN handles the Allocate")
            .expect("the Allocate parses");
        let response = success_bytes(decision);
        assert_eq!(
            protocol::message_class(u16::from_be_bytes([response[0], response[1]])),
            MessageClass::SuccessResponse
        );
        let types = attribute_types(&response);
        assert!(
            types.contains(&protocol::ATTR_SOFTWARE),
            "TURN success keeps SOFTWARE even with --no-software-attribute"
        );
        assert!(
            !types.contains(&protocol::ATTR_FINGERPRINT),
            "--fingerprint only covers the STUN Binding decision path"
        );

        // Release the allocation so the test leaves no relay socket behind.
        let zero_lifetime = 0_u32.to_be_bytes();
        let refresh = signed(
            turn::REFRESH_METHOD,
            [0xdb; 12],
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
                (turn::ATTR_LIFETIME, zero_lifetime.as_slice()),
            ],
        );
        let decision = turn
            .handle(
                &refresh,
                peer,
                local,
                turn::ClientTransport::Udp,
                &context,
                None,
            )
            .await
            .expect("TURN handles the Refresh")
            .expect("the Refresh parses");
        let response = success_bytes(decision);
        assert_eq!(
            protocol::message_class(u16::from_be_bytes([response[0], response[1]])),
            MessageClass::SuccessResponse
        );
    }

    #[tokio::test]
    async fn anonymous_alternate_server_answers_every_binding_with_300() {
        let server: SocketAddr = "192.0.2.9:3478".parse().unwrap();
        let (address, stats) = udp_server_with_protocol(None, Some(server), true).await;
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();

        // Plain Binding *and* a redirect probe: the 300 wins over RFC 5780 and
        // always leaves from the socket that received the request. Anonymous
        // opt-in mode keeps the legacy unsigned pre-auth answer.
        for request in [
            binding_request([0xb1; 12]),
            change_request([0xb2; 12], protocol::CHANGE_PORT),
        ] {
            let (response, from) = udp_exchange(&client, address, &request).await;
            assert_eq!(from, address, "redirect must not move the source");
            assert_eq!(
                u16::from_be_bytes([response[0], response[1]]),
                protocol::BINDING_ERROR_RESPONSE
            );
            let (code, unknown) = error_details(&response);
            assert_eq!(code, 300);
            assert!(unknown.is_empty());
            let message = protocol::parse(&response).unwrap();
            let alternate = protocol::attributes(message.body)
                .find(|attribute| attribute.attr_type == protocol::ATTR_ALTERNATE_SERVER)
                .expect("ALTERNATE-SERVER");
            assert_eq!(
                protocol::decode_address_value(alternate.value),
                Some(server)
            );
            // A redirect answer carries no mapped address: it is not an answer
            // *about* the peer, it is an instruction.
            assert!(
                protocol::attributes(message.body)
                    .all(|attribute| attribute.attr_type != ATTR_XOR_MAPPED_ADDRESS)
            );
            assert!(
                attribute_types(&response)
                    .iter()
                    .all(|attr| *attr != protocol::ATTR_MESSAGE_INTEGRITY
                        && *attr != protocol::ATTR_MESSAGE_INTEGRITY_SHA256),
                "anonymous mode is unsigned"
            );
        }
        assert_eq!(stats.counters(), (2, 2, 0));
    }

    #[test]
    fn alternate_server_keeps_400_for_other_methods_and_takes_the_first_address() {
        let server: SocketAddr = "192.0.2.9:3478".parse().unwrap();
        let context = ServerContext {
            alternate_server: Some(server),
            alternate_allow_anonymous: true,
            ..ServerContext::default()
        };

        // Non-Binding methods keep their 400 (a redirect would not be an answer).
        let mut allocate = binding_request([0xb3; 12]);
        allocate[0..2].copy_from_slice(&0x0003_u16.to_be_bytes());
        match decide(
            &allocate,
            "198.51.100.9:5000".parse().unwrap(),
            "127.0.0.1:3478".parse().unwrap(),
            Transport::Udp,
            &context,
            TEST_SOFTWARE,
        )
        .unwrap()
        {
            Decision::Respond(response) => assert_eq!(error_details(&response).0, 400),
            other => panic!("expected a 400, got {other:?}"),
        }

        // Repeated flag: the first address wins (the rest are warned about).
        let cli = Cli::try_parse_from([
            "rstun",
            "server",
            "--alternate-server",
            "192.0.2.9:3478",
            "--alternate-server",
            "192.0.2.10:3478",
        ])
        .unwrap();
        let Command::Server(args) = cli.command;
        assert_eq!(
            alternate_server(&args),
            Some("192.0.2.9:3478".parse().unwrap())
        );
    }

    #[test]
    fn alternate_server_startup_validation_requires_credentials_or_anonymous_opt_in() {
        let server: SocketAddr = "192.0.2.9:3478".parse().unwrap();
        // Strict default with credentials: fine.
        let strict = Args {
            alternate_server: vec![server],
            ..Args::default()
        };
        assert_eq!(validate_alternate(&strict, true), Ok(()));
        // Strict default without any credentials: refused at startup.
        let error = validate_alternate(&strict, false).unwrap_err();
        assert!(
            error.contains("--alternate-server needs authentication"),
            "{error}"
        );
        assert!(error.contains("--alternate-allow-anonymous"), "{error}");
        // Anonymous opt-in only needs --alternate-server.
        let anonymous = Args {
            alternate_server: vec![server],
            alternate_allow_anonymous: true,
            ..Args::default()
        };
        assert_eq!(validate_alternate(&anonymous, false), Ok(()));
        // The anonymous switch alone is a half-configuration.
        let alone = Args {
            alternate_allow_anonymous: true,
            ..Args::default()
        };
        let error = validate_alternate(&alone, true).unwrap_err();
        assert!(
            error.contains("--alternate-allow-anonymous needs --alternate-server"),
            "{error}"
        );
        // Without --alternate-server the default path is untouched.
        assert_eq!(validate_alternate(&Args::default(), false), Ok(()));
    }

    #[test]
    fn rfc3489_compat_startup_validation_allows_only_unauthenticated_basic_stun() {
        let compat = Args {
            rfc3489_compat: true,
            ..Args::default()
        };
        assert_eq!(validate_rfc3489_compat(&compat, false), Ok(()));
        // The flag is off by default: no validation effect on other starts.
        assert_eq!(validate_rfc3489_compat(&Args::default(), true), Ok(()));

        // Modern non-auth switches may coexist.
        let modern = Args {
            rfc3489_compat: true,
            tcp: true,
            mapped_address: true,
            no_software_attribute: true,
            fingerprint: true,
            check_fingerprint: true,
            rate_limit: Some(10),
            reflect_ratio: Some(1.5),
            ..Args::default()
        };
        assert_eq!(validate_rfc3489_compat(&modern, false), Ok(()));

        // Every auth / TURN / redirect combination is refused with a clear reason.
        let server: SocketAddr = "192.0.2.9:3478".parse().unwrap();
        let cases: [(&str, Args); 7] = [
            (
                "authentication",
                Args {
                    rfc3489_compat: true,
                    auth_user: Some("user".into()),
                    auth_pass: Some("pass".into()),
                    ..Args::default()
                },
            ),
            (
                "authentication",
                Args {
                    rfc3489_compat: true,
                    realm: Some("example.org".into()),
                    auth_secret: Some("secret".into()),
                    auth_user: Some("user".into()),
                    auth_pass: Some("pass".into()),
                    ..Args::default()
                },
            ),
            (
                "authentication",
                Args {
                    rfc3489_compat: true,
                    auth_file: Some(PathBuf::from("/tmp/users")),
                    ..Args::default()
                },
            ),
            (
                "--turn",
                Args {
                    rfc3489_compat: true,
                    turn: true,
                    ..Args::default()
                },
            ),
            (
                "--alternate-server",
                Args {
                    rfc3489_compat: true,
                    alternate_server: vec![server],
                    alternate_allow_anonymous: true,
                    ..Args::default()
                },
            ),
            (
                "--alternate-server",
                Args {
                    rfc3489_compat: true,
                    alternate_server: vec![server],
                    ..Args::default()
                },
            ),
            (
                "--alternate-server",
                Args {
                    rfc3489_compat: true,
                    alternate_allow_anonymous: true,
                    ..Args::default()
                },
            ),
        ];
        for (needle, args) in cases {
            let error = validate_rfc3489_compat(&args, args.auth_user.is_some())
                .expect_err("combination must refuse to start");
            assert!(error.contains("--rfc3489-compat"), "{error}");
            assert!(error.contains(needle), "{needle}: {error}");
            assert!(
                error.contains(
                    "cannot be combined with authentication / --turn / --alternate-server"
                ),
                "{error}"
            );
        }
        // `auth_configured` alone (built Auth) is enough even if every raw auth
        // flag was somehow absent from `Args`.
        assert!(validate_rfc3489_compat(&compat, true).is_err());
    }

    #[tokio::test]
    async fn rfc3489_compat_validation_runs_before_binding() {
        let occupied = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let address = occupied.local_addr().unwrap();
        let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::fmt()
            .with_writer(LogBuffer(captured.clone()))
            .with_ansi(false)
            .with_max_level(tracing::Level::INFO)
            .finish();
        let args = Args {
            listen: vec![address],
            rfc3489_compat: true,
            auth_user: Some("user".into()),
            auth_pass: Some("pass".into()),
            ..Args::default()
        };
        let guard = tracing::subscriber::set_default(subscriber);
        let code = run(args, Vec::new()).await;
        drop(guard);
        assert_eq!(code, ExitCode::FAILURE);
        let logs = String::from_utf8(captured.lock().unwrap().clone()).unwrap();
        assert!(
            logs.contains("invalid RFC 3489 compatibility configuration"),
            "{logs}"
        );
        assert!(
            logs.contains("--rfc3489-compat is only for unauthenticated basic STUN over UDP"),
            "{logs}"
        );
        assert!(!logs.contains("failed to bind"), "{logs}");
    }

    #[test]
    fn rfc3489_compat_alone_starts_and_logs_the_enabled_mode() {
        let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::fmt()
            .with_writer(LogBuffer(captured.clone()))
            .with_ansi(false)
            .with_max_level(tracing::Level::INFO)
            .finish();
        let args = Args {
            listen: vec!["127.0.0.1:0".parse().unwrap()],
            rfc3489_compat: true,
            ..Args::default()
        };
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let guard = tracing::subscriber::set_default(subscriber);
        let started = rt.block_on(async {
            let task = tokio::spawn(run(args, Vec::new()));
            let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
            let mut started = false;
            loop {
                let log = String::from_utf8(captured.lock().unwrap().clone()).unwrap();
                if log.contains("RFC 3489 classic Binding compatibility enabled (--rfc3489-compat)")
                {
                    started = true;
                    break;
                }
                if task.is_finished() || tokio::time::Instant::now() >= deadline {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            task.abort();
            let _ = task.await;
            started
        });
        drop(guard);
        assert!(started, "the enabled-mode startup log was not emitted");
    }

    #[test]
    fn auth_configuration_enforces_realm_and_username_length_bounds() {
        // --realm: 127 characters is accepted, 128 is rejected (not truncated).
        let realm_ok = "r".repeat(auth::TEXT_MAX_CHARS - 1);
        let args = Args {
            realm: Some(realm_ok),
            auth_secret: Some("secret".into()),
            auth_user: Some("user".into()),
            auth_pass: Some("pass".into()),
            ..Args::default()
        };
        assert!(build_auth(&args).is_ok());

        let realm_too_long = "r".repeat(auth::TEXT_MAX_CHARS);
        let args = Args {
            realm: Some(realm_too_long),
            auth_secret: Some("secret".into()),
            auth_user: Some("user".into()),
            auth_pass: Some("pass".into()),
            ..Args::default()
        };
        let error = build_auth(&args).unwrap_err();
        assert!(
            error.contains("--realm must be fewer than 128 characters"),
            "{error}"
        );

        // --auth-user: 508 bytes accepted, 509 rejected.
        let user_ok = "u".repeat(auth::USERNAME_MAX_BYTES - 1);
        let args = Args {
            auth_user: Some(user_ok),
            auth_pass: Some("pass".into()),
            ..Args::default()
        };
        assert!(build_auth(&args).is_ok());

        let user_too_long = "u".repeat(auth::USERNAME_MAX_BYTES);
        let args = Args {
            auth_user: Some(user_too_long),
            auth_pass: Some("pass".into()),
            ..Args::default()
        };
        let error = build_auth(&args).unwrap_err();
        assert!(
            error.contains("--auth-user user name must be fewer than 509"),
            "{error}"
        );

        // --auth-file: same boundary through `build_auth` (path:line reported).
        let path = std::env::temp_dir().join(format!(
            "rstun-auth-boundary-{}-{}.txt",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let user_ok = "u".repeat(auth::USERNAME_MAX_BYTES - 1);
        std::fs::write(&path, format!("{user_ok}:pass\n")).unwrap();
        let args = Args {
            auth_file: Some(path.clone()),
            ..Args::default()
        };
        assert!(build_auth(&args).is_ok());

        let user_too_long = "u".repeat(auth::USERNAME_MAX_BYTES);
        std::fs::write(&path, format!("{user_too_long}:pass\n")).unwrap();
        let args = Args {
            auth_file: Some(path.clone()),
            ..Args::default()
        };
        let error = build_auth(&args).unwrap_err();
        assert!(error.contains("509"), "{error}");
        assert!(error.contains(":1:"), "{error}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn server_generated_software_and_reason_phrases_stay_under_128_characters() {
        let software = format!("rstun/{BUILD_VERSION}");
        assert!(
            software.chars().count() < auth::TEXT_MAX_CHARS,
            "SOFTWARE too long: {software}"
        );
        for reason in [
            "Bad Request",
            "Unknown Attribute",
            "Try Alternate",
            "Unauthorized",
            "Stale Nonce",
            "Server Error",
            // Every reason phrase emitted by the TURN dispatcher.
            "Unsupported Transport Protocol",
            "Wrong Credentials",
            "Allocation Mismatch",
            "Allocation Quota Reached",
            "Address Family not Supported",
            "Insufficient Capacity",
            "Peer Address Family Mismatch",
            "Connection Already Exists",
            "Connection Timeout or Failure",
            "Forbidden",
        ] {
            assert!(
                reason.chars().count() < auth::TEXT_MAX_CHARS,
                "reason phrase too long: {reason}"
            );
        }
    }

    struct LogBuffer(Arc<std::sync::Mutex<Vec<u8>>>);

    struct LogWriter(Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for LogWriter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogBuffer {
        type Writer = LogWriter;

        fn make_writer(&'a self) -> Self::Writer {
            LogWriter(self.0.clone())
        }
    }

    #[tokio::test]
    async fn alternate_server_validation_runs_before_binding() {
        // Occupy the requested listen address: if `run` tries to bind before
        // validating `--alternate-server`, the error becomes "failed to bind"
        // instead of the actionable configuration error.
        let occupied = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let address = occupied.local_addr().unwrap();
        let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::fmt()
            .with_writer(LogBuffer(captured.clone()))
            .with_ansi(false)
            .with_max_level(tracing::Level::INFO)
            .finish();
        let args = Args {
            listen: vec![address],
            alternate_server: vec!["192.0.2.9:3478".parse().unwrap()],
            ..Args::default()
        };
        let guard = tracing::subscriber::set_default(subscriber);
        let code = run(args, Vec::new()).await;
        drop(guard);
        assert_eq!(code, ExitCode::FAILURE);
        let logs = String::from_utf8(captured.lock().unwrap().clone()).unwrap();
        assert!(
            logs.contains("invalid alternate-server configuration"),
            "configuration error must win over bind: {logs}"
        );
        assert!(
            logs.contains("--alternate-server needs authentication"),
            "{logs}"
        );
        assert!(
            !logs.contains("failed to bind"),
            "bind must not run before configuration validation: {logs}"
        );
    }

    #[test]
    fn strict_alternate_server_requires_a_valid_credential_and_signs_the_300() {
        let server: SocketAddr = "192.0.2.9:3478".parse().unwrap();
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        let context = ServerContext {
            alternate_server: Some(server),
            ..with_auth(long_term_auth(false))
        };

        // No credentials: the authentication challenge wins (401), not a 300.
        let response = success_bytes(
            decide(
                &binding_request(TEST_TRANSACTION),
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_eq!(error_attribute_types(&response).0, 401);

        // Valid long-term credential: signed 300, same key the request used,
        // no mapped address, and still wins over an unknown attribute (420)
        // and a CHANGE-REQUEST routing attribute.
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Md5);
        let nonce = context
            .auth
            .as_ref()
            .unwrap()
            .issue_nonce(peer, SystemTime::now());
        let signed = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
                (0x7f01, b"\xde\xad"),
                (
                    protocol::ATTR_CHANGE_REQUEST,
                    &protocol::CHANGE_PORT.to_be_bytes(),
                ),
            ],
            &identity,
        );
        let response = success_bytes(
            decide(
                &signed,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_eq!(error_attribute_types(&response).0, 300);
        assert!(auth::verify_integrity(
            &response,
            &identity.key,
            auth::KeyAlgorithm::Md5
        ));
        let message = protocol::parse(&response).unwrap();
        let alternate = protocol::attributes(message.body)
            .find(|attribute| attribute.attr_type == protocol::ATTR_ALTERNATE_SERVER)
            .expect("ALTERNATE-SERVER");
        assert_eq!(
            protocol::decode_address_value(alternate.value),
            Some(server)
        );
        assert!(
            protocol::attributes(message.body)
                .all(|attribute| attribute.attr_type != ATTR_XOR_MAPPED_ADDRESS)
        );

        // Short-term credential: signed 300 with the password key.
        let short = ServerContext {
            alternate_server: Some(server),
            ..with_auth(auth::Auth::short_term(vec![auth::User {
                username: "user".to_string(),
                password: "pass".to_string(),
            }]))
        };
        let identity = auth::Identity {
            username: "user".to_string(),
            key: b"pass".to_vec(),
            integrity: auth::KeyAlgorithm::Md5,
        };
        let signed = authenticated_request(
            TEST_TRANSACTION,
            &[(protocol::ATTR_USERNAME, b"user")],
            &identity,
        );
        let response = success_bytes(
            decide(&signed, peer, local, Transport::Udp, &short, TEST_SOFTWARE).unwrap(),
        );
        assert_eq!(error_attribute_types(&response).0, 300);
        assert!(auth::verify_integrity(
            &response,
            &identity.key,
            auth::KeyAlgorithm::Md5
        ));

        // RFC 8489 explicit negotiation: the 300 is answered with a single
        // MESSAGE-INTEGRITY-SHA256, not downgraded to MD5.
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Sha256);
        let mut algorithm = Vec::new();
        algorithm.extend_from_slice(&auth::PASSWORD_ALGORITHM_SHA256.to_be_bytes());
        algorithm.extend_from_slice(&0_u16.to_be_bytes());
        let signed = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
                (auth::ATTR_PASSWORD_ALGORITHMS, &[0, 1, 0, 0, 0, 2, 0, 0]),
                (protocol::ATTR_PASSWORD_ALGORITHM, &algorithm),
            ],
            &identity,
        );
        let response = success_bytes(
            decide(
                &signed,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_eq!(error_attribute_types(&response).0, 300);
        assert!(auth::verify_integrity(
            &response,
            &identity.key,
            auth::KeyAlgorithm::Sha256
        ));
        let types = attribute_types(&response);
        assert_eq!(
            types
                .iter()
                .filter(|&&attr| attr == protocol::ATTR_MESSAGE_INTEGRITY
                    || attr == protocol::ATTR_MESSAGE_INTEGRITY_SHA256)
                .count(),
            1,
            "the 300 must carry exactly one integrity attribute"
        );
        assert!(types.contains(&protocol::ATTR_MESSAGE_INTEGRITY_SHA256));
    }

    #[test]
    fn alternate_server_is_not_sent_across_address_families() {
        let server: SocketAddr = "192.0.2.9:3478".parse().unwrap();
        let v6_peer: SocketAddr = "[2001:db8::1]:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();

        // Anonymous mode: a v6 request gets a normal Binding answer, no 300.
        let anonymous = ServerContext {
            alternate_server: Some(server),
            alternate_allow_anonymous: true,
            ..ServerContext::default()
        };
        let response = success_bytes(
            decide(
                &binding_request(TEST_TRANSACTION),
                v6_peer,
                local,
                Transport::Udp,
                &anonymous,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_binding_success(&response, TEST_TRANSACTION, v6_peer);
        assert!(
            attribute_types(&response)
                .iter()
                .all(|attr| *attr != protocol::ATTR_ALTERNATE_SERVER)
        );

        // Strict mode with a valid v6 credential: signed 200, still no 300.
        let context = ServerContext {
            alternate_server: Some(server),
            ..with_auth(long_term_auth(false))
        };
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Md5);
        let nonce = context
            .auth
            .as_ref()
            .unwrap()
            .issue_nonce(v6_peer, SystemTime::now());
        let signed = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
            ],
            &identity,
        );
        let response = success_bytes(
            decide(
                &signed,
                v6_peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_binding_success(&response, TEST_TRANSACTION, v6_peer);
        assert!(auth::verify_integrity(
            &response,
            &identity.key,
            auth::KeyAlgorithm::Md5
        ));
        assert!(
            attribute_types(&response)
                .iter()
                .all(|attr| *attr != protocol::ATTR_ALTERNATE_SERVER)
        );
    }

    #[test]
    fn alternate_server_answer_is_what_the_reflection_guard_estimates() {
        // Anonymous mode: the guard measures the exact unsigned 56-byte 300.
        let server: SocketAddr = "192.0.2.9:3478".parse().unwrap();
        let context = ServerContext {
            alternate_server: Some(server),
            alternate_allow_anonymous: true,
            ..guarded_context(reflect_policy(20, limit::DEFAULT_REFLECT_RATIO))
        };
        let request = minimal_response_port_request(TEST_TRANSACTION, 23480);
        match guarded(
            &request,
            "198.51.100.9:5000",
            "127.0.0.1:3478",
            Transport::Udp,
            &context,
        ) {
            Decision::Respond(bytes) => {
                assert_eq!(error_details(&bytes).0, 300);
                assert_eq!(bytes.len(), 56);
                assert!(
                    limit::Reflect {
                        min_request: 20,
                        ratio: limit::DEFAULT_REFLECT_RATIO,
                    }
                    .allows_response(request.len(), bytes.len())
                );
            }
            other => panic!("a 28-byte probe must still get the 300, got {other:?}"),
        }
        assert_eq!(admission_of(&context).counters().reflect_rejected, 0);

        // Strict mode with authentication: the same credential-less probe would
        // actually get the 108-byte 401, so the guard's estimate (the upper bound
        // of signed 300 and challenge) must reject it with a 400.
        let strict = ServerContext {
            alternate_server: Some(server),
            ..with_auth(long_term_auth(false))
        };
        let strict = ServerContext {
            admission: guarded_context(reflect_policy(20, limit::DEFAULT_REFLECT_RATIO)).admission,
            ..strict
        };
        match guarded(
            &request,
            "198.51.100.9:5000",
            "127.0.0.1:3478",
            Transport::Udp,
            &strict,
        ) {
            Decision::Respond(bytes) => {
                assert_eq!(
                    error_details(&bytes).0,
                    400,
                    "108 > allowed(28) = 76 -> refuse with a 40-byte 400"
                );
                assert_eq!(bytes.len(), 40);
            }
            other => panic!("expected a 400 refusal, got {other:?}"),
        }
        assert_eq!(admission_of(&strict).counters().reflect_rejected, 1);
    }

    #[test]
    fn server_error_mapping_only_covers_internal_failures() {
        use std::io::ErrorKind;

        // The client's address problem: the datagram never left (or can never
        // arrive), so claiming "server error" would be wrong and noisy.
        for kind in [
            ErrorKind::ConnectionRefused,
            ErrorKind::NetworkUnreachable,
            ErrorKind::AddrNotAvailable,
        ] {
            assert_eq!(
                server_error_for(&std::io::Error::from(kind)),
                None,
                "{kind:?} must not map to 500"
            );
        }
        // Everything else is a failure on our side of the send.
        for kind in [
            ErrorKind::InvalidInput,
            ErrorKind::PermissionDenied,
            ErrorKind::BrokenPipe,
            ErrorKind::TimedOut,
            ErrorKind::WouldBlock,
            ErrorKind::Other,
        ] {
            assert_eq!(
                server_error_for(&std::io::Error::from(kind)),
                Some(protocol::ERROR_SERVER_ERROR),
                "{kind:?} must map to 500"
            );
        }
    }

    #[tokio::test]
    async fn server_error_answer_is_forty_bytes_with_the_transaction_id() {
        let server = Arc::new(udp_socket("127.0.0.1:0".parse().unwrap()).unwrap());
        let local = server.local_addr().unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let peer = client.local_addr().unwrap();
        let request = binding_request([0xc1; 12]);
        let stats = ServerStats::default();

        send_server_error(
            &server,
            local,
            peer,
            &request,
            &stats,
            protocol::ERROR_SERVER_ERROR,
        )
        .await;

        let mut buffer = [0_u8; 256];
        let (len, from) =
            tokio::time::timeout(Duration::from_secs(5), client.recv_from(&mut buffer))
                .await
                .expect("500 was not delivered")
                .unwrap();
        assert_eq!(from, local);
        let response = &buffer[..len];
        assert_eq!(response.len(), 40, "500 must stay a fixed 40 bytes");
        assert_eq!(&response[8..20], &[0xc1; 12]);
        let (code, unknown) = error_details(response);
        assert_eq!(code, 500);
        assert!(unknown.is_empty());
        assert_eq!(stats.counters(), (0, 1, 0));
    }

    #[test]
    fn wire_invariants_and_the_server_error_builder() {
        let transaction_id = protocol::TransactionId([0xd1; 12]);
        let good = protocol::server_error_response(&transaction_id, protocol::BINDING_REQUEST);
        assert!(response_is_encodable(&good));

        // Anything that is not a complete STUN frame is refused before sending.
        assert!(!response_is_encodable(&[]));
        assert!(!response_is_encodable(&[0_u8; protocol::HEADER_LEN - 1]));
        let mut wrong_length = good.clone();
        wrong_length[2..4].copy_from_slice(&0_u16.to_be_bytes());
        assert!(!response_is_encodable(&wrong_length));
        let mut truncated = good.clone();
        truncated.pop();
        assert!(!response_is_encodable(&truncated));

        // The 500 builder needs only a parseable frame, and its bytes are the
        // fixed `Server Error` response (no internal detail can ride along).
        let request = binding_request([0xd2; 12]);
        assert_eq!(
            server_error_bytes(&request, protocol::ERROR_SERVER_ERROR),
            Some(protocol::server_error_response(
                &protocol::TransactionId([0xd2; 12]),
                protocol::BINDING_REQUEST
            ))
        );
        assert_eq!(
            server_error_bytes(b"not stun", protocol::ERROR_SERVER_ERROR),
            None
        );
    }

    /// A real failed `send_to`: the kernel refuses destination port 0 (EINVAL),
    /// so `server_error_for` maps it to 500 and the client sees the error answer
    /// instead of dead air. Linux-only because the errno is what makes it
    /// deterministic; elsewhere the mapping is covered by the table test.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn udp_send_failure_answers_500_server_error() {
        let (_server, address, stats) = udp_server().await;
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let transaction_id = [0xc2; 12];
        let request = request_with_attribute(
            transaction_id,
            protocol::ATTR_RESPONSE_PORT,
            &0_u16.to_be_bytes(),
        );
        client.send_to(&request, address).await.unwrap();

        let mut buffer = [0_u8; 512];
        let (len, from) =
            tokio::time::timeout(Duration::from_secs(5), client.recv_from(&mut buffer))
                .await
                .expect("a failed send_to must be answered with 500")
                .unwrap();
        assert_eq!(from, address);
        let (code, unknown) = error_details(&buffer[..len]);
        assert_eq!(code, 500);
        assert!(unknown.is_empty());
        assert_eq!(stats.counters(), (1, 1, 0));
    }

    // ---------- CLI ----------

    #[test]
    fn legacy_mode_defaults_to_the_wildcard_and_no_plan() {
        let (addresses, plan) = resolve_listen(&Args::default()).unwrap();
        assert_eq!(
            addresses,
            vec![SocketAddr::from(([0, 0, 0, 0], DEFAULT_PORT))]
        );
        assert_eq!(plan, None);
    }

    #[test]
    fn alt_listen_builds_the_four_socket_plan() {
        let args = Args {
            listen: vec!["203.0.113.5:3478".parse().unwrap()],
            alt_listen: Some("203.0.113.50:3478".parse().unwrap()),
            alt_port: Some(3479),
            ..Args::default()
        };
        let (addresses, plan) = resolve_listen(&args).unwrap();
        assert_eq!(
            addresses,
            vec!["203.0.113.5:3478".parse::<SocketAddr>().unwrap()]
        );
        assert_eq!(
            plan.unwrap().sockets(),
            [
                "203.0.113.5:3478".parse().unwrap(),
                "203.0.113.50:3478".parse().unwrap(),
                "203.0.113.5:3479".parse().unwrap(),
                "203.0.113.50:3479".parse().unwrap(),
            ]
        );
    }

    #[test]
    fn wildcard_listen_is_refused_when_rfc5780_is_enabled() {
        // 0.0.0.0 cannot answer "which address did this arrive on?" when every
        // address is its own socket: the fix is to write the concrete IP, and the
        // error has to say so (no silent downgrade to plain RFC 5389).
        for wildcard in ["0.0.0.0:3478", "[::]:3478"] {
            let args = Args {
                listen: vec![wildcard.parse().unwrap()],
                alt_listen: Some("203.0.113.50:3478".parse().unwrap()),
                ..Args::default()
            };
            let error = resolve_listen(&args).unwrap_err();
            assert!(error.contains("concrete --listen"), "{wildcard}: {error}");
        }
    }

    #[test]
    fn alt_listen_takes_the_first_ipv4_listen_in_cli_order() {
        // CLI 顺序是 `.8` 在前、`.5` 在后；绑定用的列表会排成 `.5, .8`。
        // 所以「primary == .8」只有在**取原始顺序**时才成立 —— 这条正好锁住
        // resolve_listen 不能先 sort 再选 primary。
        let args = Args {
            listen: vec![
                "192.0.2.8:3478".parse().unwrap(),
                "192.0.2.5:3478".parse().unwrap(),
            ],
            alt_listen: Some("192.0.2.7:3478".parse().unwrap()),
            alt_port: Some(3479),
            ..Args::default()
        };
        let (addresses, plan) = resolve_listen(&args).unwrap();
        let plan = plan.expect("--alt-listen 应当启用 RFC 5780");
        assert_eq!(
            plan.primary,
            "192.0.2.8:3478".parse::<SocketAddr>().unwrap()
        );
        // 所有 --listen 都留在绑定列表里（排序去重），但只有四 socket 参与 5780。
        assert_eq!(
            addresses,
            vec![
                "192.0.2.5:3478".parse::<SocketAddr>().unwrap(),
                "192.0.2.8:3478".parse::<SocketAddr>().unwrap(),
            ]
        );
        assert_eq!(
            plan.sockets(),
            [
                "192.0.2.8:3478".parse().unwrap(),
                "192.0.2.7:3478".parse().unwrap(),
                "192.0.2.8:3479".parse().unwrap(),
                "192.0.2.7:3479".parse().unwrap(),
            ]
        );
    }

    #[test]
    fn alt_listen_ignores_listen_v6_when_picking_the_primary() {
        let args = Args {
            listen: vec!["192.0.2.5:3478".parse().unwrap()],
            listen_v6: vec!["[::]:3478".parse().unwrap()],
            alt_listen: Some("192.0.2.7:3478".parse().unwrap()),
            alt_port: Some(3479),
            ..Args::default()
        };
        let (addresses, plan) = resolve_listen(&args).unwrap();
        assert_eq!(
            plan.unwrap().primary,
            "192.0.2.5:3478".parse::<SocketAddr>().unwrap()
        );
        // v6 仍在绑定列表里（只做普通 Binding），没有被 5780 吃掉。
        assert!(
            addresses.contains(&"[::]:3478".parse::<SocketAddr>().unwrap()),
            "{addresses:?}"
        );
    }

    #[test]
    fn alt_listen_without_any_ipv4_listen_is_refused() {
        let args = Args {
            listen_v6: vec!["[::]:3478".parse().unwrap()],
            alt_listen: Some("192.0.2.7:3478".parse().unwrap()),
            ..Args::default()
        };
        let error = resolve_listen(&args).unwrap_err();
        assert!(error.contains("IPv4"), "{error}");
        assert!(error.contains("--listen-v6"), "{error}");
    }

    #[test]
    fn alt_listen_with_only_the_default_wildcard_still_says_concrete() {
        // 完全没给 --listen/--listen-v6 → 默认补 `0.0.0.0:3478`：错误必须仍是
        // 「wildcard 不能配 5780」，不能退化成「缺地址」之类的另一条消息。
        let args = Args {
            alt_listen: Some("192.0.2.7:3478".parse().unwrap()),
            ..Args::default()
        };
        let error = resolve_listen(&args).unwrap_err();
        assert!(error.contains("concrete --listen"), "{error}");
    }

    #[test]
    fn alt_listen_on_the_same_ip_is_still_refused() {
        let args = Args {
            listen: vec!["192.0.2.5:3478".parse().unwrap()],
            alt_listen: Some("192.0.2.5:3478".parse().unwrap()),
            ..Args::default()
        };
        let error = resolve_listen(&args).unwrap_err();
        assert!(error.contains("second IP"), "{error}");
    }

    #[test]
    fn alt_port_without_alt_listen_is_refused() {
        let args = Args {
            alt_port: Some(3479),
            ..Args::default()
        };
        let error = resolve_listen(&args).unwrap_err();
        assert!(error.contains("--alt-listen"), "{error}");
    }

    // ----- authentication (RFC 5389 §10 / RFC 8489 §9.2) -----

    /// A long-term context with one user `user:pass` in realm `example.org`.
    fn long_term_auth(require_sha256: bool) -> auth::Auth {
        auth::Auth::long_term(
            "example.org".to_string(),
            b"nonce-secret".to_vec(),
            vec![auth::User {
                username: "user".to_string(),
                password: "pass".to_string(),
            }],
            Duration::from_secs(auth::DEFAULT_NONCE_LIFETIME),
            require_sha256,
        )
    }

    fn with_auth(auth: auth::Auth) -> ServerContext {
        ServerContext {
            auth: Some(auth),
            ..ServerContext::default()
        }
    }

    // ----- TURN configuration (prd R2 / R5) -----

    #[test]
    fn turn_requires_long_term_credentials() {
        // No credentials at all.
        let args = Args {
            turn: true,
            ..Args::default()
        };
        assert!(build_turn(&args, None).is_err());

        // Short-term credentials are not enough.
        let short = auth::Auth::short_term(vec![auth::User {
            username: "user".to_string(),
            password: "pass".to_string(),
        }]);
        assert!(build_turn(&args, Some(&short)).is_err());

        // Long-term credentials enable the defaults.
        let long = long_term_auth(false);
        let config = build_turn(&args, Some(&long)).unwrap().expect("enabled");
        assert_eq!(config.relay_ports, turn::DEFAULT_RELAY_PORTS);
        assert_eq!(
            config.max_allocations_per_user,
            turn::DEFAULT_MAX_ALLOCATIONS_PER_USER
        );
    }

    #[test]
    fn turn_flags_need_turn_and_config_is_validated() {
        let long = long_term_auth(false);
        // TURN-only flags without --turn are a startup error, not a no-op.
        let args = Args {
            relay_ports: Some("5000-5001".to_string()),
            ..Args::default()
        };
        assert!(build_turn(&args, Some(&long)).is_err());

        // RFC 6062's switch is a TURN flag too.
        let args = Args {
            turn_tcp_relay: true,
            ..Args::default()
        };
        assert!(build_turn(&args, Some(&long)).is_err());

        let args = Args {
            turn: true,
            turn_tcp_relay: true,
            ..Args::default()
        };
        let config = build_turn(&args, Some(&long)).unwrap().expect("enabled");
        assert!(config.tcp_relay);

        let args = Args {
            turn: true,
            relay_ports: Some("6000-5000".to_string()),
            ..Args::default()
        };
        assert!(build_turn(&args, Some(&long)).is_err());

        let args = Args {
            turn: true,
            max_allocations_per_user: Some(0),
            ..Args::default()
        };
        assert!(build_turn(&args, Some(&long)).is_err());

        let args = Args {
            turn: true,
            allocation_lifetime: Some(u64::MAX),
            ..Args::default()
        };
        assert!(build_turn(&args, Some(&long)).is_err());
    }

    /// B1: without `--tcp-relay-ports`, the TCP relay range must follow
    /// `--relay-ports` (not the built-in 49152-65535). Otherwise a deployment
    /// that moved the UDP range into a firewall window would still open TCP
    /// relay listeners outside it.
    #[test]
    fn tcp_relay_ports_default_to_the_udp_range() {
        let long = long_term_auth(false);
        let args = Args {
            turn: true,
            turn_tcp_relay: true,
            relay_ports: Some("50000-50100".to_string()),
            ..Args::default()
        };
        let config = build_turn(&args, Some(&long)).unwrap().expect("enabled");
        assert_eq!(config.relay_ports, (50000, 50100));
        assert_eq!(config.tcp_relay_ports, config.relay_ports);

        // An explicit range still wins.
        let args = Args {
            turn: true,
            turn_tcp_relay: true,
            relay_ports: Some("50000-50100".to_string()),
            tcp_relay_ports: Some("50200-50300".to_string()),
            ..Args::default()
        };
        let config = build_turn(&args, Some(&long)).unwrap().expect("enabled");
        assert_eq!(config.tcp_relay_ports, (50200, 50300));
    }

    #[test]
    fn turn_t2_flags_are_validated_before_serving() {
        let long = long_term_auth(false);
        // T2-only flags without --turn: refused (same rule as the T1 flags).
        for args in [
            Args {
                turn_bandwidth: Some(0),
                ..Args::default()
            },
            Args {
                turn_tls_listen: vec!["127.0.0.1:5349".parse().unwrap()],
                ..Args::default()
            },
            Args {
                turn_dtls_listen: vec!["127.0.0.1:5349".parse().unwrap()],
                ..Args::default()
            },
            Args {
                rest_secret: Some("secret".to_string()),
                ..Args::default()
            },
        ] {
            assert!(build_turn(&args, Some(&long)).is_err());
        }

        // Standalone STUN secure listeners are NOT TURN flags: they do not make
        // `build_turn` demand `--turn` (they are validated by the shared secure
        // listener validation instead).
        for args in [
            Args {
                stun_tls_listen: vec!["127.0.0.1:5349".parse().unwrap()],
                ..Args::default()
            },
            Args {
                stun_dtls_listen: vec!["127.0.0.1:5350".parse().unwrap()],
                ..Args::default()
            },
            Args {
                tls_cert: Some(PathBuf::from("/tmp/cert.pem")),
                tls_key: Some(PathBuf::from("/tmp/key.pem")),
                ..Args::default()
            },
        ] {
            assert!(
                build_turn(&args, Some(&long)).unwrap().is_none(),
                "secure-listener material is not a TURN-only flag"
            );
        }

        // Bandwidth is a transport-independent knob: the lean build accepts it.
        let args = Args {
            turn: true,
            turn_bandwidth: Some(4096),
            ..Args::default()
        };
        let config = build_turn(&args, Some(&long)).unwrap().expect("enabled");
        assert_eq!(config.bandwidth, 4096);
    }

    /// Material handling only exists when the transport was compiled in; the
    /// lean build's answer to these flags is the feature error (next test).
    /// Every secure listener kind shares the same pair/poll validation.
    #[cfg(feature = "tls")]
    #[test]
    fn tls_flags_need_certificate_material() {
        // A listener without material is a refused start, never a silent
        // plaintext fallback (design §5). This holds for TURN and STUN alike.
        for (args, listener) in [
            (
                Args {
                    turn_tls_listen: vec!["127.0.0.1:5349".parse().unwrap()],
                    ..Args::default()
                },
                "--turn-tls-listen",
            ),
            (
                Args {
                    stun_tls_listen: vec!["127.0.0.1:5349".parse().unwrap()],
                    ..Args::default()
                },
                "--stun-tls-listen",
            ),
            (
                Args {
                    tls_cert: Some(PathBuf::from("/tmp/cert.pem")),
                    stun_tls_listen: vec!["127.0.0.1:5349".parse().unwrap()],
                    ..Args::default()
                },
                "--stun-tls-listen",
            ),
        ] {
            let message = validate_secure_listeners(&args).unwrap_err();
            assert!(message.contains("--tls-cert"), "{listener}: {message}");
            assert!(message.contains("--tls-key"), "{listener}: {message}");
        }
        // Cert alone / key alone are half pairs.
        let args = Args {
            stun_tls_listen: vec!["127.0.0.1:5349".parse().unwrap()],
            tls_cert: Some(PathBuf::from("/tmp/cert.pem")),
            ..Args::default()
        };
        assert!(
            validate_secure_listeners(&args)
                .unwrap_err()
                .contains("--tls-cert needs --tls-key"),
            "--tls-cert alone"
        );
        let args = Args {
            stun_tls_listen: vec!["127.0.0.1:5349".parse().unwrap()],
            tls_key: Some(PathBuf::from("/tmp/key.pem")),
            ..Args::default()
        };
        assert!(
            validate_secure_listeners(&args)
                .unwrap_err()
                .contains("--tls-key needs --tls-cert"),
            "--tls-key alone"
        );
        // Material without any secure listener is a half configuration; the
        // error points at all four listener flags.
        for args in [
            Args {
                tls_cert: Some(PathBuf::from("/tmp/cert.pem")),
                tls_key: Some(PathBuf::from("/tmp/key.pem")),
                ..Args::default()
            },
            Args {
                tls_key: Some(PathBuf::from("/tmp/key.pem")),
                ..Args::default()
            },
        ] {
            let message = validate_secure_listeners(&args).unwrap_err();
            for flag in [
                "--stun-tls-listen",
                "--stun-dtls-listen",
                "--turn-tls-listen",
                "--turn-dtls-listen",
            ] {
                assert!(message.contains(flag), "missing {flag}: {message}");
            }
        }

        // The complete pair is accepted for a standalone STUN listener without
        // `--turn`, and `build_turn` stays `None`.
        let args = Args {
            stun_tls_listen: vec!["127.0.0.1:5349".parse().unwrap()],
            tls_cert: Some(PathBuf::from("/tmp/cert.pem")),
            tls_key: Some(PathBuf::from("/tmp/key.pem")),
            ..Args::default()
        };
        let scopes = validate_secure_listeners(&args).expect("STUN TLS is self-contained");
        assert!(scopes.stun && !scopes.turn && scopes.any());
        let long = long_term_auth(false);
        assert!(build_turn(&args, Some(&long)).unwrap().is_none());

        // The complete pair with a TURN TLS listener still reaches the TURN
        // config, and with a DTLS listener too when the feature is on.
        #[cfg(feature = "dtls")]
        let turn_dtls_listen = vec!["127.0.0.1:5350".parse().unwrap()];
        #[cfg(not(feature = "dtls"))]
        let turn_dtls_listen = Vec::new();
        let args = Args {
            turn: true,
            turn_tls_listen: vec!["127.0.0.1:5349".parse().unwrap()],
            turn_dtls_listen,
            tls_cert: Some(PathBuf::from("/tmp/cert.pem")),
            tls_key: Some(PathBuf::from("/tmp/key.pem")),
            turn_bandwidth: Some(4096),
            ..Args::default()
        };
        let scopes = validate_secure_listeners(&args).expect("valid pair");
        assert!(scopes.turn && !scopes.stun);
        let config = build_turn(&args, Some(&long)).unwrap().expect("enabled");
        assert_eq!(config.bandwidth, 4096);
    }

    /// `--tls-cert-poll`: default 30 s, `0` = SIGHUP only (no poll interval at
    /// all), any positive value is taken verbatim. `0` is the "no polling task"
    /// contract: the reloader gets `None` and its timer arm never fires.
    #[test]
    fn cert_poll_interval_defaults_to_30s_and_can_be_disabled() {
        assert_eq!(
            cert_poll_interval(None, true, true).unwrap(),
            Some(Duration::from_secs(30)),
            "not passed → the documented 30 s default"
        );
        assert_eq!(
            cert_poll_interval(None, true, false).unwrap(),
            Some(CERT_POLL_INTERVAL),
            "the default is build- and platform-independent"
        );
        assert_eq!(
            cert_poll_interval(Some(0), true, true).unwrap(),
            None,
            "0 = no polling task; SIGHUP is the only trigger"
        );
        assert_eq!(
            cert_poll_interval(Some(2), true, true).unwrap(),
            Some(Duration::from_secs(2)),
            "a positive value is the interval, in seconds"
        );
    }

    /// The two half configurations: a poll interval with no `turns:`/DTLS
    /// listener would never take effect, and `0` where there is no `SIGHUP`
    /// (Windows) would leave a certificate that can never rotate.
    #[test]
    fn cert_poll_needs_a_secure_listener_and_a_signal_source() {
        for seconds in [Some(0), Some(2), Some(30)] {
            let error = cert_poll_interval(seconds, false, true).unwrap_err();
            assert!(
                error.contains("--tls-cert-poll") && error.contains("--turn-tls-listen"),
                "{error}"
            );
        }

        let error = cert_poll_interval(Some(0), true, false).unwrap_err();
        assert!(
            error.contains("--tls-cert-poll") && error.contains("SIGHUP"),
            "the error must say why 0 is refused there: {error}"
        );
        // Windows keeps rotating: a positive interval (and the default) works.
        assert_eq!(
            cert_poll_interval(Some(2), true, false).unwrap(),
            Some(Duration::from_secs(2))
        );
        assert_eq!(
            cert_poll_interval(None, true, false).unwrap(),
            Some(CERT_POLL_INTERVAL)
        );
    }

    /// Shared secure-listener validation is where the flag's half
    /// configurations are refused: a value with no secure listener, and `0`
    /// without a SIGHUP source; any of the four listeners accepts it.
    #[cfg(feature = "tls")]
    #[test]
    fn tls_cert_poll_needs_a_secure_listener() {
        for seconds in [0, 2] {
            let args = Args {
                turn: true,
                tls_cert_poll: Some(seconds),
                ..Args::default()
            };
            let message = validate_secure_listeners(&args).unwrap_err();
            assert!(
                message.contains("--tls-cert-poll") && message.contains("--turn-tls-listen"),
                "poll {seconds}: {message}"
            );
        }

        // With a secure listener the value is accepted (the paths themselves
        // are only read at startup, so a placeholder pair is enough here).
        for listener in [
            Args {
                turn: true,
                turn_tls_listen: vec!["127.0.0.1:5349".parse().unwrap()],
                ..Args::default()
            },
            Args {
                stun_tls_listen: vec!["127.0.0.1:5349".parse().unwrap()],
                ..Args::default()
            },
        ] {
            let args = Args {
                tls_cert: Some(PathBuf::from("/tmp/cert.pem")),
                tls_key: Some(PathBuf::from("/tmp/key.pem")),
                tls_cert_poll: Some(2),
                ..listener.clone()
            };
            assert!(validate_secure_listeners(&args).is_ok());
            let zero = Args {
                tls_cert: Some(PathBuf::from("/tmp/cert.pem")),
                tls_key: Some(PathBuf::from("/tmp/key.pem")),
                tls_cert_poll: Some(0),
                ..listener
            };
            // `0` means "SIGHUP only", so it needs a platform that has SIGHUP.
            #[cfg(unix)]
            assert!(
                validate_secure_listeners(&zero).is_ok(),
                "0 on unix is legal"
            );
            #[cfg(not(unix))]
            assert!(
                validate_secure_listeners(&zero).is_err(),
                "0 without SIGHUP would freeze the certificate"
            );
        }

        // A poll interval without any secure listener is still refused; it is
        // no longer a TURN-only flag (so `build_turn` itself accepts it).
        let args = Args {
            tls_cert_poll: Some(30),
            ..Args::default()
        };
        let message = validate_secure_listeners(&args).unwrap_err();
        assert!(message.contains("--tls-cert-poll"), "{message}");
        let long = long_term_auth(false);
        assert!(build_turn(&args, Some(&long)).unwrap().is_none());
    }

    /// The lean build must not pretend: the flag exists (help is build-independent)
    /// but the start is refused with the feature name the operator has to build.
    #[cfg(not(feature = "tls"))]
    #[test]
    fn lean_build_refuses_tls_flags_with_the_feature_name() {
        for args in [
            Args {
                turn: true,
                turn_tls_listen: vec!["127.0.0.1:5349".parse().unwrap()],
                ..Args::default()
            },
            Args {
                turn: true,
                tls_cert: Some(PathBuf::from("/tmp/cert.pem")),
                tls_key: Some(PathBuf::from("/tmp/key.pem")),
                turn_tls_listen: vec!["127.0.0.1:5349".parse().unwrap()],
                ..Args::default()
            },
            Args {
                turn: true,
                tls_cert_poll: Some(0),
                turn_tls_listen: vec!["127.0.0.1:5349".parse().unwrap()],
                ..Args::default()
            },
            Args {
                stun_tls_listen: vec!["127.0.0.1:5349".parse().unwrap()],
                ..Args::default()
            },
            Args {
                stun_tls_listen: vec!["127.0.0.1:5349".parse().unwrap()],
                tls_cert: Some(PathBuf::from("/tmp/cert.pem")),
                tls_key: Some(PathBuf::from("/tmp/key.pem")),
                tls_cert_poll: Some(30),
                ..Args::default()
            },
        ] {
            let message = validate_secure_listeners(&args).unwrap_err();
            assert!(message.contains("`tls` feature"), "{message}");
            assert!(
                message.contains("--features tls,dtls"),
                "the error must say how to fix it: {message}"
            );
        }
    }

    #[cfg(not(feature = "dtls"))]
    #[test]
    fn build_without_dtls_refuses_dtls_listeners_with_the_feature_name() {
        for args in [
            Args {
                turn: true,
                turn_dtls_listen: vec!["127.0.0.1:5350".parse().unwrap()],
                ..Args::default()
            },
            Args {
                stun_dtls_listen: vec!["127.0.0.1:5350".parse().unwrap()],
                ..Args::default()
            },
        ] {
            let message = validate_secure_listeners(&args).unwrap_err();
            assert!(message.contains("`dtls` feature"), "{message}");
            assert!(
                message.contains("--features tls,dtls"),
                "the error must say how to fix it: {message}"
            );
        }
    }

    /// A lean build gives DTLS flags + cert/key a DTLS-feature error naming the
    /// DTLS flags, even though the TLS material flags are present too.
    #[cfg(not(feature = "tls"))]
    #[test]
    fn lean_build_reports_dtls_feature_when_dtls_flags_carry_cert_material() {
        for args in [
            Args {
                stun_dtls_listen: vec!["127.0.0.1:5350".parse().unwrap()],
                tls_cert: Some(PathBuf::from("/tmp/cert.pem")),
                tls_key: Some(PathBuf::from("/tmp/key.pem")),
                ..Args::default()
            },
            Args {
                turn: true,
                turn_dtls_listen: vec!["127.0.0.1:5350".parse().unwrap()],
                tls_cert: Some(PathBuf::from("/tmp/cert.pem")),
                tls_key: Some(PathBuf::from("/tmp/key.pem")),
                ..Args::default()
            },
        ] {
            let message = validate_secure_listeners(&args).unwrap_err();
            assert!(message.contains("`dtls` feature"), "{message}");
            for flag in ["--stun-dtls-listen", "--turn-dtls-listen"] {
                assert!(message.contains(flag), "missing {flag}: {message}");
            }
            assert!(
                message.contains("--features tls,dtls"),
                "the error must say how to fix it: {message}"
            );
        }
    }

    #[test]
    fn rest_credentials_need_realm_and_nonce_secret_but_no_stored_user() {
        // `--rest-secret` without `--realm` / `--auth-secret`: refused.
        let args = Args {
            rest_secret: Some("secret".to_string()),
            ..Args::default()
        };
        assert!(build_auth(&args).is_err());

        let args = Args {
            rest_secret: Some("secret".to_string()),
            realm: Some("example.org".to_string()),
            ..Args::default()
        };
        assert!(
            build_auth(&args).is_err(),
            "--rest-secret needs --auth-secret"
        );

        // Realm + nonce secret + REST secret: no stored user is needed.
        let args = Args {
            rest_secret: Some("secret".to_string()),
            realm: Some("example.org".to_string()),
            auth_secret: Some("nonce-secret".to_string()),
            ..Args::default()
        };
        let auth = build_auth(&args).unwrap().expect("long-term mode");
        assert!(auth.has_rest_secret());
        assert_eq!(auth.user_count(), 0);

        // An empty REST secret is a half configuration.
        let args = Args {
            rest_secret: Some(String::new()),
            realm: Some("example.org".to_string()),
            auth_secret: Some("nonce-secret".to_string()),
            ..Args::default()
        };
        assert!(build_auth(&args).is_err());

        // And `--turn` accepts REST-only credentials (mode is long-term).
        let args = Args {
            turn: true,
            rest_secret: Some("secret".to_string()),
            realm: Some("example.org".to_string()),
            auth_secret: Some("nonce-secret".to_string()),
            tls_cert: None,
            ..Args::default()
        };
        let auth = build_auth(&args).unwrap().expect("long-term mode");
        assert!(build_turn(&args, Some(&auth)).unwrap().is_some());
    }

    #[cfg(feature = "dtls")]
    #[test]
    fn dtls_pem_uses_the_private_key_tag_webrtc_dtls_expects() {
        // `webrtc-dtls` requires `PRIVATE_KEY` first, then `CERTIFICATE`
        // blocks; standard tools write `PRIVATE KEY`, so the DER is re-wrapped.
        let certs = vec![tokio_rustls::rustls::pki_types::CertificateDer::from(vec![
            0x30, 0x01, 0x02,
        ])];
        let pem = dtls_pem(&[0x30, 0x02, 0x01, 0x03], &certs);
        assert!(pem.starts_with("-----BEGIN PRIVATE_KEY-----\n"), "{pem}");
        assert!(pem.contains("-----BEGIN CERTIFICATE-----\n"), "{pem}");
        assert!(pem.ends_with("-----END CERTIFICATE-----\n"), "{pem}");
        assert!(
            !pem.contains("BEGIN PRIVATE KEY"),
            "tag must be PRIVATE_KEY"
        );
    }

    /// **Test-only** self-signed RSA-2048 pair (`CN=rstun-test-invalid`),
    /// generated for this test: never trusted, never used at runtime. It exists
    /// so the B1 regression (an RSA certificate is valid for `turns:` but not for
    /// DTLS) is covered without shelling out to `openssl`, which the Windows and
    /// macOS CI runners do not have.
    #[cfg(feature = "tls")]
    const TEST_RSA_CERT_PEM: &str = include_str!("../tests/fixtures/rsa-test-only.crt.pem");
    #[cfg(feature = "tls")]
    const TEST_RSA_KEY_PEM: &str = include_str!("../tests/fixtures/rsa-test-only.key.pem");

    /// Write the embedded PEM pair to a private temp dir; returns `(dir, cert, key)`.
    #[cfg(feature = "tls")]
    fn rsa_test_pair() -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "rstun-rsa-pair-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let cert = dir.join("cert.pem");
        let key = dir.join("key.pem");
        std::fs::write(&cert, TEST_RSA_CERT_PEM).unwrap();
        std::fs::write(&key, TEST_RSA_KEY_PEM).unwrap();
        (dir, cert, key)
    }

    /// B1: with no `--turn-dtls-listen`, the DTLS-only key rules (PKCS#8 +
    /// ECDSA P-256/Ed25519) must not be applied. A Let's Encrypt RSA pair must
    /// start a `turns:`-only server. With DTLS requested the same pair is still
    /// refused, at startup, with an actionable message.
    #[cfg(feature = "dtls")]
    #[test]
    fn full_build_accepts_an_rsa_certificate_when_dtls_is_off() {
        let (dir, cert, key) = rsa_test_pair();
        let material = load_secure_material(&cert, &key, false)
            .expect("an RSA pair is fine for turns: when DTLS is not requested");
        assert!(
            material.material.dtls.is_none(),
            "no DTLS listener → no DTLS material to build"
        );
        assert_eq!(
            material.material.tls_turn.alpn_protocols,
            vec![b"stun.turn".to_vec()],
            "TURN TLS advertises alpn stun.turn"
        );
        assert_eq!(
            material.material.tls_stun.alpn_protocols,
            vec![b"stun.nat-discovery".to_vec()],
            "STUN TLS advertises alpn stun.nat-discovery"
        );

        let Err(error) = load_secure_material(&cert, &key, true) else {
            panic!("DTLS still cannot sign with RSA: the start must be refused");
        };
        assert!(
            error.contains("ECDSA P-256") && error.contains("DTLS"),
            "the error must name the DTLS restriction: {error}"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A fresh, unique temp directory for the reload tests.
    #[cfg(feature = "tls")]
    fn material_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rstun-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A [`SecureSetup`] plus its two live paths, seeded with the RSA fixture.
    /// RSA is fine here because these tests never request DTLS material.
    #[cfg(feature = "tls")]
    fn seeded_setup(
        tag: &str,
    ) -> (
        std::path::PathBuf,
        SecureSetup,
        std::path::PathBuf,
        std::path::PathBuf,
    ) {
        let dir = material_dir(tag);
        let cert = dir.join("cert.pem");
        let key = dir.join("key.pem");
        std::fs::write(&cert, TEST_RSA_CERT_PEM).unwrap();
        std::fs::write(&key, TEST_RSA_KEY_PEM).unwrap();
        let loaded = load_secure_material(&cert, &key, false).expect("seed material");
        let stats = Arc::new(SecureStats::default());
        stats.set_not_after(loaded.not_after);
        (
            dir.clone(),
            SecureSetup {
                slot: Arc::new(std::sync::RwLock::new(loaded.material)),
                cert: cert.clone(),
                key: key.clone(),
                needs_dtls: false,
                poll: Some(CERT_POLL_INTERVAL),
                stats,
            },
            cert,
            key,
        )
    }

    /// D2 + D3: a successful reload swaps the whole `SharedMaterial`; a rejected
    /// one leaves the old `Arc` live (established sessions and new handshakes
    /// keep the same config) and counts exactly one failure after its retry.
    #[cfg(feature = "tls")]
    #[tokio::test]
    async fn reload_swaps_atomically_and_keeps_the_old_material_on_failure() {
        let (dir, setup, cert, key) = seeded_setup("reload");
        let original = current_material(&setup.slot);

        assert!(
            reload_secure_material(&setup).await,
            "same bytes still parse"
        );
        let after_ok = current_material(&setup.slot);
        assert!(
            !Arc::ptr_eq(&original, &after_ok),
            "a reload rebuilds the whole ServerConfig on purpose"
        );
        assert!(
            !Arc::ptr_eq(&original.tls_turn, &after_ok.tls_turn)
                && !Arc::ptr_eq(&original.tls_stun, &after_ok.tls_stun),
            "both TLS role configs are rebuilt and swapped together"
        );
        assert_eq!(
            after_ok.tls_stun.alpn_protocols,
            vec![b"stun.nat-discovery".to_vec()]
        );
        assert_eq!(setup.stats.snapshot().reload_ok, 1);
        assert_eq!(setup.stats.snapshot().reload_failed, 0);

        // A key that is not a key: rejected after the 1 s retry.
        std::fs::write(
            &key,
            "-----BEGIN PRIVATE KEY-----\nnot base64 at all\n-----END PRIVATE KEY-----\n",
        )
        .unwrap();
        assert!(!reload_secure_material(&setup).await);
        let after_failure = current_material(&setup.slot);
        assert!(
            Arc::ptr_eq(&after_ok, &after_failure),
            "a rejected reload must not touch the live material"
        );
        assert!(Arc::ptr_eq(&after_ok.tls_stun, &after_failure.tls_stun));
        let counts = setup.stats.snapshot();
        assert_eq!(counts.reload_failed, 1, "one failure, not one per attempt");
        assert_eq!(counts.reload_ok, 1);

        // A truncated certificate is the same class of rejection, with the
        // startup text (the reload rules *are* the startup rules).
        std::fs::write(&key, TEST_RSA_KEY_PEM).unwrap();
        std::fs::write(&cert, &TEST_RSA_CERT_PEM.as_bytes()[..200]).unwrap();
        assert!(!reload_secure_material(&setup).await);
        assert!(Arc::ptr_eq(&after_ok, &current_material(&setup.slot)));
        assert_eq!(setup.stats.snapshot().reload_failed, 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// D3 / implement.md 1.3: cert and key are two files, so the first parse
    /// can legitimately fail while the key is still the old one. The 1 s retry
    /// must then succeed **without counting a failure**.
    ///
    /// Real time, not `tokio::time::pause`: the helper has to actually write the
    /// file, and 300 ms sits well inside the 1 s retry window. Pausing would
    /// need tokio's `test-util` feature and would make the helper's file write
    /// race the manual `advance`.
    #[cfg(feature = "tls")]
    #[tokio::test]
    async fn reload_retries_once_across_the_half_written_window() {
        let (dir, setup, _cert, key) = seeded_setup("half-write");
        let before = current_material(&setup.slot);

        // "cert written, key not yet": the pair does not match.
        std::fs::write(
            &key,
            "-----BEGIN PRIVATE KEY-----\nnot base64 at all\n-----END PRIVATE KEY-----\n",
        )
        .unwrap();
        let key_path = key.clone();
        // A plain OS thread: the write must land well inside the 1 s retry
        // window even if the async runtime itself is stalled by CI load.
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            std::fs::write(&key_path, TEST_RSA_KEY_PEM).unwrap();
        });

        assert!(
            reload_secure_material(&setup).await,
            "the retry must pick up the completed pair"
        );
        writer.join().unwrap();
        let counts = setup.stats.snapshot();
        assert_eq!(counts.reload_ok, 1);
        assert_eq!(
            counts.reload_failed, 0,
            "a recovered retry is not a failure"
        );
        assert!(
            !Arc::ptr_eq(&before, &current_material(&setup.slot)),
            "the successful retry must swap the slot"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The reload must use the **same** `needs_dtls` as startup: a pair that is
    /// fine for `turns:` is refused when the deployment also has a DTLS
    /// listener. Same files, same entry point — only the flag differs.
    #[cfg(all(feature = "tls", feature = "dtls"))]
    #[tokio::test]
    async fn reload_threads_needs_dtls_into_the_startup_rules() {
        let (dir, mut setup, _cert, _key) = seeded_setup("needs-dtls");
        let before = current_material(&setup.slot);

        // RSA is accepted for TLS and refused for DTLS (webrtc-dtls signs with
        // ECDSA P-256 / Ed25519 only); `seeded_setup` loads needs_dtls = false.
        setup.needs_dtls = true;
        assert!(
            !reload_secure_material(&setup).await,
            "an RSA pair must be rejected for a DTLS deployment"
        );
        assert!(Arc::ptr_eq(&before, &current_material(&setup.slot)));
        assert_eq!(setup.stats.snapshot().reload_failed, 1);

        // Same bytes with the DTLS rules off → accepted. If the reload dropped
        // the flag (always `false`), the assert above would fail instead.
        setup.needs_dtls = false;
        assert!(reload_secure_material(&setup).await);
        assert_eq!(setup.stats.snapshot().reload_ok, 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The `(mtime, len)` gate: unchanged files compare equal, a rewrite is
    /// detected, and a file that is momentarily missing (a `rename` in
    /// progress) reports `None` instead of a false "changed".
    #[cfg(feature = "tls")]
    #[test]
    fn material_stamp_tracks_rewrites_and_missing_files() {
        let (dir, setup, cert, key) = seeded_setup("stamp");
        let first = material_stamp(&setup).expect("both files exist");
        assert_eq!(material_stamp(&setup), Some(first));

        std::fs::write(&cert, format!("{TEST_RSA_CERT_PEM}\n")).unwrap();
        let rewritten = material_stamp(&setup).expect("still both files");
        assert_ne!(first, rewritten, "(mtime, len) must notice the rewrite");

        std::fs::remove_file(&key).unwrap();
        assert_eq!(material_stamp(&setup), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The expiry gauge is computed against the wall clock when scraped, so a
    /// long-lived process does not report a stale "time left".
    #[cfg(feature = "tls")]
    #[test]
    fn secure_stats_expiry_follows_the_clock_and_marks_unknown_as_minus_one() {
        let stats = SecureStats::default();
        assert_eq!(stats.snapshot().cert_expires_seconds, -1);

        stats.set_not_after(Some(unix_seconds_now() + 600));
        let left = stats.snapshot().cert_expires_seconds;
        assert!((595..=600).contains(&left), "expected ~600, got {left}");

        stats.set_not_after(Some(unix_seconds_now() - 60));
        assert!(stats.snapshot().cert_expires_seconds < 0);

        stats.set_not_after(None);
        assert_eq!(stats.snapshot().cert_expires_seconds, -1);
    }

    /// `x509-parser` reads the leaf's validity (the only reason it is a direct
    /// dependency); the fixture expires in 2126.
    #[cfg(feature = "tls")]
    #[test]
    fn load_reads_the_leaf_not_after() {
        let (dir, cert, key) = rsa_test_pair();
        let loaded = load_secure_material(&cert, &key, false).expect("RSA is fine for TLS");
        let not_after = loaded.not_after.expect("the fixture DER must parse");
        assert!(
            not_after > 1_700_000_000,
            "sanity: post-2023, got {not_after}"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// **Test-only** self-signed ECDSA P-256 pair (`CN=rstun-test-invalid`,
    /// SAN `rstun-test-invalid` + `127.0.0.1`), generated once for the
    /// Binding-over-TLS/DTLS tests: never trusted, never used at runtime.
    /// `webrtc-dtls` can only sign with ECDSA P-256 / Ed25519, so the RSA
    /// fixture above cannot be used for the DTLS leg.
    #[cfg(feature = "tls")]
    const TEST_ECDSA_CERT_PEM: &str = include_str!("../tests/fixtures/ecdsa-test-only.crt.pem");
    #[cfg(feature = "tls")]
    const TEST_ECDSA_KEY_PEM: &str = include_str!("../tests/fixtures/ecdsa-test-only.key.pem");

    #[cfg(feature = "tls")]
    fn ecdsa_test_material(tag: &str, needs_dtls: bool) -> (std::path::PathBuf, LoadedMaterial) {
        let dir = material_dir(tag);
        let cert = dir.join("cert.pem");
        let key = dir.join("key.pem");
        std::fs::write(&cert, TEST_ECDSA_CERT_PEM).unwrap();
        std::fs::write(&key, TEST_ECDSA_KEY_PEM).unwrap();
        let loaded =
            load_secure_material(&cert, &key, needs_dtls).expect("ECDSA fixture must load");
        (dir, loaded)
    }

    /// Client-side verifier for the self-signed test fixture (accepts any
    /// certificate, exactly like `insecure_skip_verify` on the DTLS side). The
    /// handshake signature is still verified by the crypto provider.
    #[cfg(feature = "tls")]
    #[derive(Debug)]
    struct AcceptAnyServerCert {
        provider: Arc<tokio_rustls::rustls::crypto::CryptoProvider>,
    }

    #[cfg(feature = "tls")]
    impl tokio_rustls::rustls::client::danger::ServerCertVerifier for AcceptAnyServerCert {
        fn verify_server_cert(
            &self,
            _end_entity: &tokio_rustls::rustls::pki_types::CertificateDer<'_>,
            _intermediates: &[tokio_rustls::rustls::pki_types::CertificateDer<'_>],
            _server_name: &tokio_rustls::rustls::pki_types::ServerName<'_>,
            _ocsp_response: &[u8],
            _now: tokio_rustls::rustls::pki_types::UnixTime,
        ) -> Result<
            tokio_rustls::rustls::client::danger::ServerCertVerified,
            tokio_rustls::rustls::Error,
        > {
            Ok(tokio_rustls::rustls::client::danger::ServerCertVerified::assertion())
        }

        fn verify_tls12_signature(
            &self,
            message: &[u8],
            cert: &tokio_rustls::rustls::pki_types::CertificateDer<'_>,
            dss: &tokio_rustls::rustls::DigitallySignedStruct,
        ) -> Result<
            tokio_rustls::rustls::client::danger::HandshakeSignatureValid,
            tokio_rustls::rustls::Error,
        > {
            tokio_rustls::rustls::crypto::verify_tls12_signature(
                message,
                cert,
                dss,
                &self.provider.signature_verification_algorithms,
            )
        }

        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &tokio_rustls::rustls::pki_types::CertificateDer<'_>,
            dss: &tokio_rustls::rustls::DigitallySignedStruct,
        ) -> Result<
            tokio_rustls::rustls::client::danger::HandshakeSignatureValid,
            tokio_rustls::rustls::Error,
        > {
            tokio_rustls::rustls::crypto::verify_tls13_signature(
                message,
                cert,
                dss,
                &self.provider.signature_verification_algorithms,
            )
        }

        fn supported_verify_schemes(&self) -> Vec<tokio_rustls::rustls::SignatureScheme> {
            self.provider
                .signature_verification_algorithms
                .supported_schemes()
        }
    }

    /// Read one STUN frame (header + declared body) from a stream, with a 5 s
    /// budget per read — no fixed sleep, no port race.
    #[cfg(feature = "tls")]
    async fn read_stream_frame<S>(stream: &mut S) -> Vec<u8>
    where
        S: tokio::io::AsyncRead + Unpin,
    {
        let mut header = [0_u8; HEADER_LEN];
        tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut header))
            .await
            .expect("timed out reading STUN header")
            .expect("read STUN header");
        let frame_len = protocol::peek_frame_len(&header).expect("valid STUN header");
        let mut frame = vec![0_u8; frame_len];
        frame[..HEADER_LEN].copy_from_slice(&header);
        if frame_len > HEADER_LEN {
            tokio::time::timeout(
                Duration::from_secs(5),
                stream.read_exact(&mut frame[HEADER_LEN..]),
            )
            .await
            .expect("timed out reading STUN body")
            .expect("read STUN body");
        }
        frame
    }

    /// Client-side rustls connector with the self-signed-fixture verifier and
    /// the given ALPN offer list (`[]` = no ALPN extension at all).
    #[cfg(feature = "tls")]
    fn tls_client_connector(alpn: &[&[u8]]) -> tokio_rustls::TlsConnector {
        let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
        let mut client_config =
            tokio_rustls::rustls::ClientConfig::builder_with_provider(provider.clone())
                .with_safe_default_protocol_versions()
                .expect("default protocol versions")
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(AcceptAnyServerCert {
                    provider: provider.clone(),
                }))
                .with_no_client_auth();
        client_config.alpn_protocols = alpn.iter().map(|protocol| protocol.to_vec()).collect();
        tokio_rustls::TlsConnector::from(Arc::new(client_config))
    }

    #[cfg(feature = "tls")]
    async fn tls_connect(
        local: SocketAddr,
        alpn: &[&[u8]],
    ) -> std::io::Result<tokio_rustls::client::TlsStream<TcpStream>> {
        let tcp = TcpStream::connect(local).await?;
        let connector = tls_client_connector(alpn);
        let server_name =
            tokio_rustls::rustls::pki_types::ServerName::try_from("rstun-test-invalid").unwrap();
        match tokio::time::timeout(Duration::from_secs(5), connector.connect(server_name, tcp))
            .await
        {
            Ok(result) => result,
            Err(_) => Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "TLS connect timed out",
            )),
        }
    }

    /// Serve GET on the ops endpoint (`/healthz`, `/metrics`), with a bounded
    /// response read so polling tests cannot hang on a stalled socket.
    #[cfg(feature = "tls")]
    async fn ops_http_get(address: SocketAddr, path: &str) -> std::io::Result<String> {
        let mut stream = TcpStream::connect(address).await?;
        stream
            .write_all(format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").as_bytes())
            .await?;
        let mut bytes = Vec::new();
        tokio::time::timeout(Duration::from_secs(2), stream.read_to_end(&mut bytes))
            .await
            .map_err(|_| {
                std::io::Error::new(std::io::ErrorKind::TimedOut, "ops HTTP timed out")
            })??;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    #[cfg(feature = "tls")]
    fn metric_i64(text: &str, name: &str) -> Option<i64> {
        text.lines().find_map(|line| {
            let mut fields = line.split_whitespace();
            if fields.next() != Some(name) {
                return None;
            }
            fields.next()?.parse().ok()
        })
    }

    /// Serve standalone STUN over TLS on an ephemeral loopback port.
    #[cfg(feature = "tls")]
    async fn start_stun_tls_server(
        loaded: LoadedMaterial,
        context: Arc<ServerContext>,
    ) -> (SocketAddr, Arc<ServerStats>, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let local = listener.local_addr().unwrap();
        let slot: MaterialSlot = Arc::new(std::sync::RwLock::new(loaded.material));
        let stats = Arc::new(ServerStats::default());
        let software: Arc<str> = Arc::from(TEST_SOFTWARE);
        let server_stats = stats.clone();
        let server = tokio::spawn(async move {
            let _ = serve_stun_tls(listener, slot, context, software, stats).await;
        });
        (local, server_stats, server)
    }

    /// Serve standalone STUN over DTLS on an ephemeral loopback port.
    #[cfg(feature = "dtls")]
    async fn start_stun_dtls_server(
        loaded: LoadedMaterial,
        context: Arc<ServerContext>,
    ) -> (SocketAddr, Arc<ServerStats>, tokio::task::JoinHandle<()>) {
        let mut listen_config = webrtc_util::conn::conn_udp_listener::ListenConfig {
            accept_filter: Some(Box::new(|packet: &[u8]| {
                // ContentType::Handshake == 22, record header is 13 bytes
                // (same filter as the server's DTLS listener).
                let looks_like_handshake = packet.len() >= 13 && packet[0] == 22;
                Box::pin(async move { looks_like_handshake })
            })),
            ..Default::default()
        };
        let listener = listen_config
            .listen("127.0.0.1:0")
            .await
            .expect("STUN DTLS listener bind");
        let local = webrtc_util::conn::Listener::addr(&listener)
            .await
            .expect("STUN DTLS listener addr");
        let slot: MaterialSlot = Arc::new(std::sync::RwLock::new(loaded.material));
        let stats = Arc::new(ServerStats::default());
        let software: Arc<str> = Arc::from(TEST_SOFTWARE);
        let server_stats = stats.clone();
        let server = tokio::spawn(async move {
            let _ = serve_stun_dtls(listener, slot, context, software, stats).await;
        });
        (local, server_stats, server)
    }

    #[cfg(feature = "dtls")]
    async fn connect_dtls_stun_client(
        server: SocketAddr,
    ) -> (Arc<dyn webrtc_util::conn::Conn + Send + Sync>, SocketAddr) {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let client_address = socket.local_addr().unwrap();
        socket.connect(server).await.unwrap();
        let client_config = webrtc_dtls::config::Config {
            insecure_skip_verify: true,
            server_name: "rstun-test-invalid".to_string(),
            ..Default::default()
        };
        let socket_conn: Arc<dyn webrtc_util::conn::Conn + Send + Sync> = Arc::new(socket);
        let client = tokio::time::timeout(
            Duration::from_secs(10),
            webrtc_dtls::conn::DTLSConn::new(socket_conn, client_config, true, None),
        )
        .await
        .expect("DTLS handshake timed out")
        .expect("DTLS handshake");
        (Arc::new(client), client_address)
    }

    #[cfg(feature = "dtls")]
    async fn dtls_exchange(
        client: &Arc<dyn webrtc_util::conn::Conn + Send + Sync>,
        request: &[u8],
    ) -> Vec<u8> {
        client.send(request).await.expect("DTLS send");
        let mut buffer = vec![0_u8; UDP_RECV_BUFFER];
        let length = tokio::time::timeout(Duration::from_secs(5), client.recv(&mut buffer))
            .await
            .expect("timed out waiting for DTLS response")
            .expect("DTLS recv");
        buffer[..length].to_vec()
    }

    /// Standalone STUN over TLS without `--turn` or credentials: anonymous
    /// Binding answers 200 + XOR-MAPPED-ADDRESS. ALPN `stun.nat-discovery` is
    /// negotiated when offered, a client without ALPN still works, and an
    /// offer that only names another role's protocol is refused.
    #[cfg(feature = "tls")]
    #[tokio::test]
    async fn stun_over_tls_answers_binding_and_negotiates_alpn() {
        let (dir, loaded) = ecdsa_test_material("stun-tls-binding", false);
        let context = Arc::new(ServerContext::default());
        let (local, stats, server) = start_stun_tls_server(loaded, context).await;

        // With the STUN ALPN: negotiated and served.
        let mut tls = tls_connect(local, &[b"stun.nat-discovery"])
            .await
            .expect("TLS connect with stun.nat-discovery");
        assert_eq!(
            tls.get_ref().1.alpn_protocol(),
            Some(b"stun.nat-discovery".as_ref()),
            "server must select stun.nat-discovery"
        );
        let client_address = tls.get_ref().0.local_addr().unwrap();
        let transaction_id = [0xf1; 12];
        tls.write_all(&binding_request(transaction_id))
            .await
            .expect("write Binding over STUN TLS");
        let response = read_stream_frame(&mut tls).await;
        assert_binding_success(&response, transaction_id, client_address);
        assert!(attribute_types(&response).contains(&protocol::ATTR_SOFTWARE));
        let _ = tls.shutdown().await;

        // Without any ALPN extension: compatible (rustls leaves it unset).
        let mut tls = tls_connect(local, &[])
            .await
            .expect("TLS connect without ALPN must succeed");
        assert_eq!(tls.get_ref().1.alpn_protocol(), None);
        let client_address = tls.get_ref().0.local_addr().unwrap();
        let transaction_id = [0xf2; 12];
        tls.write_all(&binding_request(transaction_id))
            .await
            .expect("write Binding over STUN TLS without ALPN");
        let response = read_stream_frame(&mut tls).await;
        assert_binding_success(&response, transaction_id, client_address);
        let _ = tls.shutdown().await;

        // Only the other role's ALPN: the handshake must fail, never
        // silently negotiate a different role's protocol.
        for offered in [b"stun.turn".as_slice(), b"h2".as_slice()] {
            let result = tls_connect(local, &[offered]).await;
            assert!(
                result.is_err(),
                "ALPN {:?} must be refused on the STUN listener",
                String::from_utf8_lossy(offered)
            );
        }

        // The refused handshakes did not take the listener down and did not
        // count as answered requests; the two good bindings did.
        assert_eq!(stats.counters(), (2, 2, 0));
        server.abort();
        let _ = server.await;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The STUN TLS listener reuses the whole Binding decision path:
    /// authentication (401 challenge then signed 200), `--fingerprint` and
    /// `--no-software-attribute` behave exactly like on plaintext transports.
    #[cfg(feature = "tls")]
    #[tokio::test]
    async fn stun_over_tls_uses_the_shared_decision_path() {
        let (dir, loaded) = ecdsa_test_material("stun-tls-auth", false);
        let context = Arc::new(ServerContext {
            auth: Some(long_term_auth(false)),
            hide_software: true,
            respond_fingerprint: true,
            ..ServerContext::default()
        });
        let (local, _stats, server) = start_stun_tls_server(loaded, context).await;

        let mut tls = tls_connect(local, &[b"stun.nat-discovery"])
            .await
            .expect("TLS connect");
        let client_address = tls.get_ref().0.local_addr().unwrap();

        let transaction_id = [0xf3; 12];
        tls.write_all(&binding_request(transaction_id))
            .await
            .expect("write anonymous Binding");
        let challenge = read_stream_frame(&mut tls).await;
        let (code, types) = error_attribute_types(&challenge);
        assert_eq!(code, 401);
        for expected in [
            protocol::ATTR_REALM,
            protocol::ATTR_NONCE,
            auth::ATTR_PASSWORD_ALGORITHMS,
        ] {
            assert!(types.contains(&expected));
        }
        assert_response_fingerprint(&challenge);

        let nonce = nonce_of(&challenge);
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Md5);
        let signed = authenticated_request(
            transaction_id,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
            ],
            &identity,
        );
        tls.write_all(&signed).await.expect("write signed Binding");
        let success = read_stream_frame(&mut tls).await;
        assert_binding_success(&success, transaction_id, client_address);
        assert!(
            !attribute_types(&success).contains(&protocol::ATTR_SOFTWARE),
            "--no-software-attribute must apply over TLS"
        );
        assert_response_fingerprint(&success);
        assert!(auth::verify_integrity(
            &success,
            &identity.key,
            auth::KeyAlgorithm::Md5
        ));

        let _ = tls.shutdown().await;
        server.abort();
        let _ = server.await;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `--rfc3489-compat` is plain-UDP only: a cookieless frame over the
    /// standalone STUN TLS listener is still a bad magic cookie (counted as an
    /// error and the connection closed), never a classic response.
    #[cfg(feature = "tls")]
    #[tokio::test]
    async fn rfc3489_compat_does_not_apply_to_stun_tls() {
        let (dir, loaded) = ecdsa_test_material("stun-tls-rfc3489", false);
        let context = Arc::new(ServerContext {
            rfc3489_compat: true,
            ..ServerContext::default()
        });
        let (local, stats, server) = start_stun_tls_server(loaded, context).await;

        let mut tls = tls_connect(local, &[])
            .await
            .expect("TLS connect without ALPN");
        tls.write_all(&classic_binding_request([1, 2, 3, 4], [0x55; 12]))
            .await
            .expect("write classic frame over STUN TLS");
        let mut buffer = [0_u8; 64];
        let read = tokio::time::timeout(Duration::from_secs(5), tls.read(&mut buffer))
            .await
            .expect("STUN TLS close timed out");
        match read {
            Ok(0) => {}
            Ok(n) => panic!("TLS must not answer a classic frame, got {n} bytes"),
            Err(_) => {}
        }
        let buckets = stats.buckets(Transport::Tcp);
        assert_eq!(buckets.ok, 0);
        assert_eq!(buckets.error, 1, "bad cookie over TLS is an error");

        server.abort();
        let _ = server.await;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// End-to-end startup with a standalone STUN secure listener and no
    /// `--turn`: `/healthz` counts the new listener, and the shared secure
    /// material/reloader setup accepts a STUN-only deployment.
    #[cfg(feature = "tls")]
    #[tokio::test]
    async fn run_healthz_counts_standalone_stun_secure_listeners() {
        let dir = material_dir("healthz-stun");
        let cert = dir.join("cert.pem");
        let key = dir.join("key.pem");
        std::fs::write(&cert, TEST_ECDSA_CERT_PEM).unwrap();
        std::fs::write(&key, TEST_ECDSA_KEY_PEM).unwrap();
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let health_addr = probe.local_addr().unwrap();
        drop(probe);

        #[cfg(feature = "dtls")]
        let (stun_dtls_listen, expected_listeners) =
            (vec!["127.0.0.1:0".parse().unwrap()], 3_usize);
        #[cfg(not(feature = "dtls"))]
        let (stun_dtls_listen, expected_listeners) = (Vec::new(), 2_usize);

        let args = Args {
            listen: vec!["127.0.0.1:0".parse().unwrap()],
            health_listen: Some(health_addr),
            stun_tls_listen: vec!["127.0.0.1:0".parse().unwrap()],
            stun_dtls_listen,
            tls_cert: Some(cert),
            tls_key: Some(key),
            ..Args::default()
        };
        let task = tokio::spawn(run(args, Vec::new()));

        let mut reply = None;
        for _ in 0..100 {
            if let Ok(response) = async {
                let mut stream = TcpStream::connect(health_addr).await?;
                stream
                    .write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\n\r\n")
                    .await?;
                let mut bytes = Vec::new();
                tokio::time::timeout(Duration::from_secs(2), stream.read_to_end(&mut bytes))
                    .await
                    .map_err(|_| {
                        std::io::Error::new(std::io::ErrorKind::TimedOut, "healthz timed out")
                    })??;
                std::io::Result::Ok(String::from_utf8_lossy(&bytes).into_owned())
            }
            .await
            {
                reply = Some(response);
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let reply = reply.expect("healthz did not become reachable");
        assert!(
            reply.contains(&format!("\"listeners\":{expected_listeners}")),
            "listener count must include the STUN secure listeners: {reply}"
        );

        task.abort();
        let _ = task.await;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Real `run` with only `--stun-tls-listen` (no `--turn`, no TURN secure
    /// listener): `/metrics` exposes the STUN certificate families and never
    /// the TURN ones, and the certificate reloader really starts (a polled
    /// rotation changes both `reload_total{result="ok"}` and the expiry gauge).
    #[cfg(feature = "tls")]
    #[tokio::test]
    async fn run_stun_tls_only_exposes_stun_metrics_and_reloads_certificate() {
        let dir = material_dir("stun-only-metrics");
        let cert = dir.join("cert.pem");
        let key = dir.join("key.pem");
        std::fs::write(&cert, TEST_ECDSA_CERT_PEM).unwrap();
        std::fs::write(&key, TEST_ECDSA_KEY_PEM).unwrap();
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let health_addr = probe.local_addr().unwrap();
        drop(probe);

        let args = Args {
            listen: vec!["127.0.0.1:0".parse().unwrap()],
            health_listen: Some(health_addr),
            stun_tls_listen: vec!["127.0.0.1:0".parse().unwrap()],
            tls_cert: Some(cert.clone()),
            tls_key: Some(key.clone()),
            tls_cert_poll: Some(1),
            ..Args::default()
        };
        let task = tokio::spawn(run(args, Vec::new()));

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let metrics = loop {
            match ops_http_get(health_addr, "/metrics").await {
                Ok(reply) => break reply,
                Err(_) if tokio::time::Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                Err(error) => panic!("metrics endpoint did not become reachable: {error}"),
            }
        };
        assert!(
            metrics.contains("# TYPE rstun_stun_tls_reload_total counter"),
            "{metrics}"
        );
        assert!(
            metrics.contains("rstun_stun_tls_reload_total{result=\"ok\"} 0"),
            "{metrics}"
        );
        assert!(
            metrics.contains("rstun_stun_tls_reload_total{result=\"failed\"} 0"),
            "{metrics}"
        );
        assert!(
            metrics.contains("# TYPE rstun_stun_tls_cert_expires_seconds gauge"),
            "{metrics}"
        );
        let initial_expiry = metric_i64(&metrics, "rstun_stun_tls_cert_expires_seconds")
            .expect("STUN expiry gauge must be numeric");
        assert!(
            !metrics.contains("rstun_turn_tls_"),
            "STUN-only start must not emit TURN certificate metrics: {metrics}"
        );

        // Rotate to the RSA fixture: a different certificate (different
        // notAfter) and different file sizes, so the 1 s poller sees the
        // (mtime, len) change and swaps the live material.
        std::fs::write(&cert, TEST_RSA_CERT_PEM).unwrap();
        std::fs::write(&key, TEST_RSA_KEY_PEM).unwrap();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let (reloaded, expiry) = loop {
            if let Ok(reply) = ops_http_get(health_addr, "/metrics").await {
                let ok = reply.contains("rstun_stun_tls_reload_total{result=\"ok\"} 1");
                let expiry = metric_i64(&reply, "rstun_stun_tls_cert_expires_seconds");
                if ok && expiry.is_some_and(|value| value != initial_expiry) {
                    break (reply, expiry.expect("expiry gauge"));
                }
            }
            if tokio::time::Instant::now() >= deadline {
                panic!("certificate poller did not apply the rotated pair in time");
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert!(
            reloaded.contains("rstun_stun_tls_reload_total{result=\"failed\"} 0"),
            "{reloaded}"
        );
        assert!(
            !reloaded.contains("rstun_turn_tls_"),
            "reload must keep TURN certificate metrics absent: {reloaded}"
        );
        assert!(
            expiry != initial_expiry,
            "the rotated certificate must change the expiry gauge: {expiry} vs {initial_expiry}"
        );

        task.abort();
        let _ = task.await;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A TURN method on the standalone STUN TLS listener is just an
    /// unsupported method on the Binding decision path (no TURN relay there).
    #[cfg(feature = "tls")]
    #[tokio::test]
    async fn stun_tls_listener_answers_turn_allocate_with_400() {
        let (dir, loaded) = ecdsa_test_material("stun-tls-no-turn", false);
        let context = Arc::new(ServerContext::default());
        let (local, _stats, server) = start_stun_tls_server(loaded, context).await;

        let mut tls = tls_connect(local, &[])
            .await
            .expect("TLS connect without ALPN");
        let mut allocate = binding_request([0xf4; 12]);
        allocate[0..2].copy_from_slice(&turn::ALLOCATE_METHOD.to_be_bytes());
        tls.write_all(&allocate)
            .await
            .expect("write Allocate over STUN TLS");
        let response = read_stream_frame(&mut tls).await;
        let (code, _) = error_attribute_types(&response);
        assert_eq!(
            code, 400,
            "no TURN on this listener → unsupported method 400"
        );
        assert_eq!(
            protocol::message_class(u16::from_be_bytes([response[0], response[1]])),
            MessageClass::ErrorResponse
        );

        let _ = tls.shutdown().await;
        server.abort();
        let _ = server.await;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The TURN TLS listener advertises `stun.turn`: that ALPN negotiates, no
    /// ALPN stays compatible, and an offer naming only `stun.nat-discovery` is
    /// refused (no cross-role negotiation).
    #[cfg(feature = "tls")]
    #[tokio::test]
    async fn turn_tls_listener_negotiates_stun_turn_alpn() {
        let (dir, loaded) = ecdsa_test_material("turn-tls-alpn", false);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let local = listener.local_addr().unwrap();
        let slot: MaterialSlot = Arc::new(std::sync::RwLock::new(loaded.material));
        let context = Arc::new(ServerContext::default());
        let turn = Arc::new(turn::Turn::new(turn::Config::default(), "rstun/test"));
        let stats = Arc::new(ServerStats::default());
        stats.set_turn(turn);
        let software: Arc<str> = Arc::from(TEST_SOFTWARE);
        let server = tokio::spawn(async move {
            let _ = serve_turn_tls(listener, slot, context, software, stats).await;
        });

        let mut tls = tls_connect(local, &[b"stun.turn"])
            .await
            .expect("TLS connect with stun.turn");
        assert_eq!(tls.get_ref().1.alpn_protocol(), Some(b"stun.turn".as_ref()));
        let _ = tls.shutdown().await;

        let mut tls = tls_connect(local, &[])
            .await
            .expect("TLS connect without ALPN stays compatible");
        assert_eq!(tls.get_ref().1.alpn_protocol(), None);
        let _ = tls.shutdown().await;

        let result = tls_connect(local, &[b"stun.nat-discovery"]).await;
        assert!(
            result.is_err(),
            "stun.nat-discovery must not negotiate on the TURN listener"
        );

        server.abort();
        let _ = server.await;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Standalone STUN over DTLS without `--turn`/credentials: anonymous
    /// Binding 200 + XOR-MAPPED-ADDRESS; a TURN Allocate is an unsupported
    /// method (400). DTLS negotiates no ALPN (webrtc-dtls 0.12 has no ALPN).
    #[cfg(feature = "dtls")]
    #[tokio::test]
    async fn stun_over_dtls_answers_binding_without_turn() {
        let (dir, loaded) = ecdsa_test_material("stun-dtls-binding", true);
        let context = Arc::new(ServerContext::default());
        let (local, stats, server) = start_stun_dtls_server(loaded, context).await;

        let (client, client_address) = connect_dtls_stun_client(local).await;
        let transaction_id = [0xf5; 12];
        let response = dtls_exchange(&client, &binding_request(transaction_id)).await;
        assert_binding_success(&response, transaction_id, client_address);
        assert!(attribute_types(&response).contains(&protocol::ATTR_SOFTWARE));

        let mut allocate = binding_request([0xf6; 12]);
        allocate[0..2].copy_from_slice(&turn::ALLOCATE_METHOD.to_be_bytes());
        let response = dtls_exchange(&client, &allocate).await;
        let (code, _) = error_attribute_types(&response);
        assert_eq!(code, 400, "no TURN on the STUN DTLS listener");
        assert_eq!(
            protocol::message_class(u16::from_be_bytes([response[0], response[1]])),
            MessageClass::ErrorResponse
        );

        let _ = client.close().await;
        assert_eq!(stats.counters(), (2, 2, 0));
        server.abort();
        let _ = server.await;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Standalone STUN over DTLS reuses the shared auth path: anonymous Binding
    /// gets the 401 challenge, the long-term signed request gets 200.
    #[cfg(feature = "dtls")]
    #[tokio::test]
    async fn stun_over_dtls_uses_the_stun_auth_path() {
        let (dir, loaded) = ecdsa_test_material("stun-dtls-auth", true);
        let context = Arc::new(with_auth(long_term_auth(false)));
        let (local, _stats, server) = start_stun_dtls_server(loaded, context).await;

        let (client, client_address) = connect_dtls_stun_client(local).await;
        let transaction_id = [0xf7; 12];
        let challenge = dtls_exchange(&client, &binding_request(transaction_id)).await;
        let (code, types) = error_attribute_types(&challenge);
        assert_eq!(code, 401);
        for expected in [
            protocol::ATTR_REALM,
            protocol::ATTR_NONCE,
            auth::ATTR_PASSWORD_ALGORITHMS,
        ] {
            assert!(types.contains(&expected));
        }

        let nonce = nonce_of(&challenge);
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Md5);
        let signed = authenticated_request(
            transaction_id,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
            ],
            &identity,
        );
        let success = dtls_exchange(&client, &signed).await;
        assert_binding_success(&success, transaction_id, client_address);
        assert!(attribute_types(&success).contains(&protocol::ATTR_MESSAGE_INTEGRITY));
        assert!(auth::verify_integrity(
            &success,
            &identity.key,
            auth::KeyAlgorithm::Md5
        ));

        let _ = client.close().await;
        server.abort();
        let _ = server.await;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// RFC 8489 §11: over a standalone STUN DTLS session, a cookieless request
    /// gets `500 Server Error` (standard header + magic cookie + post-cookie
    /// transaction id + request method), a cookieless indication is ignored, a
    /// malformed frame stays on the error path, and a normal Cookie request is
    /// unchanged. `--rfc3489-compat` must never turn DTLS into classic mode.
    #[cfg(feature = "dtls")]
    #[tokio::test]
    async fn stun_dtls_cookieless_request_gets_500_and_ignores_indication() {
        let (dir, loaded) = ecdsa_test_material("stun-dtls-cookieless", true);
        let context = Arc::new(ServerContext {
            rfc3489_compat: true,
            ..ServerContext::default()
        });
        let (local, stats, server) = start_stun_dtls_server(loaded, context).await;
        let (client, client_address) = connect_dtls_stun_client(local).await;
        let cookie = [0xde, 0xad, 0xbe, 0xef];

        // Binding request without magic cookie → standard 500 Server Error.
        let tail = [0x42; 12];
        let request = classic_binding_request(cookie, tail);
        let response = dtls_exchange(&client, &request).await;
        assert_eq!(response.len(), 40, "500 Server Error is a fixed 40 bytes");
        assert_eq!(&response[4..8], &protocol::MAGIC_COOKIE.to_be_bytes());
        assert_eq!(&response[8..20], &tail);
        assert_eq!(
            u16::from_be_bytes([response[0], response[1]]),
            protocol::message_type(0x0001, MessageClass::ErrorResponse)
        );
        assert_eq!(error_attribute_types(&response).0, 500);

        // Allocate method without cookie → 500 preserving the method (not a
        // classic 400/420, and not a TURN Allocate).
        let allocate_type = protocol::message_type(0x0003, MessageClass::Request);
        let allocate = classic_frame(allocate_type, cookie, [0x43; 12], &[]);
        let response = dtls_exchange(&client, &allocate).await;
        assert_eq!(&response[4..8], &protocol::MAGIC_COOKIE.to_be_bytes());
        assert_eq!(&response[8..20], &[0x43; 12]);
        assert_eq!(
            u16::from_be_bytes([response[0], response[1]]),
            protocol::message_type(0x0003, MessageClass::ErrorResponse)
        );
        assert_eq!(error_attribute_types(&response).0, 500);

        // Cookieless indication → no response; malformed cookieless → dropped.
        // Send both, then a normal Cookie request: its 200 is the next frame
        // received if (and only if) the first two produced no reply.
        client
            .send(&classic_frame(0x0011, cookie, [0x44; 12], &[]))
            .await
            .expect("DTLS send indication");
        let mut malformed = classic_binding_request(cookie, [0x45; 12]);
        malformed[2..4].copy_from_slice(&6_u16.to_be_bytes());
        client.send(&malformed).await.expect("DTLS send malformed");

        let transaction_id = [0x46; 12];
        let modern = dtls_exchange(&client, &binding_request(transaction_id)).await;
        assert_binding_success(&modern, transaction_id, client_address);
        assert!(attribute_types(&modern).contains(&protocol::ATTR_SOFTWARE));

        let _ = client.close().await;
        let buckets = stats.buckets(Transport::Udp);
        assert_eq!(buckets.ok, 3, "two 500s + the normal 200");
        assert_eq!(buckets.ignored, 1, "cookieless indication is ignored");
        assert_eq!(buckets.error, 1, "malformed cookieless frame is an error");
        assert_eq!(stats.counters(), (5, 3, 1));
        server.abort();
        let _ = server.await;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Standalone STUN over DTLS reuses the shared admission rules: when the
    /// in-flight slot is already held, the listener closes the new DTLS peer
    /// without starting a handshake and counts the refusal.
    #[cfg(feature = "dtls")]
    #[tokio::test]
    async fn stun_dtls_refuses_connections_when_inflight_is_full() {
        let (dir, loaded) = ecdsa_test_material("stun-dtls-inflight", true);
        let admission = limit::Admission::new(limit::Policy {
            max_inflight: Some(1),
            ..limit::Policy::default()
        })
        .unwrap();
        let context = Arc::new(ServerContext {
            admission: Some(admission.clone()),
            ..ServerContext::default()
        });
        let (local, stats, server) = start_stun_dtls_server(loaded, context.clone()).await;

        // Occupy the single in-flight slot; a handshake-looking datagram (DTLS
        // record ContentType::Handshake == 22) then has to be refused before
        // `DTLSConn::new` starts.
        let _held = context
            .acquire_inflight()
            .expect("admission configured")
            .expect("first permit");
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let mut handshake_like = [0_u8; 13];
        handshake_like[0] = 22;
        client.send_to(&handshake_like, local).await.unwrap();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while admission.counters().inflight_dropped == 0 {
            assert!(
                tokio::time::Instant::now() < deadline,
                "in-flight refusal was not counted: {:?}",
                admission.counters()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(stats.counters(), (0, 0, 1));
        assert_eq!(stats.buckets(Transport::Udp).dropped, 1);

        drop(_held);
        server.abort();
        let _ = server.await;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Binding over a real TLS connection to the `turns:` path: an anonymous
    /// request gets the 401 challenge; a long-term signed request gets 200 with
    /// `XOR-MAPPED-ADDRESS` and a verifiable `MESSAGE-INTEGRITY`.
    #[cfg(feature = "tls")]
    #[tokio::test]
    async fn binding_over_tls_uses_the_stun_auth_path() {
        let (dir, loaded) = ecdsa_test_material("tls-binding", false);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let local = listener.local_addr().unwrap();
        let slot: MaterialSlot = Arc::new(std::sync::RwLock::new(loaded.material.clone()));
        let context = Arc::new(with_auth(long_term_auth(false)));
        let turn = Arc::new(turn::Turn::new(turn::Config::default(), "rstun/test"));
        let stats = Arc::new(ServerStats::default());
        stats.set_turn(turn.clone());
        let software: Arc<str> = Arc::from(TEST_SOFTWARE);
        let server = {
            let context = context.clone();
            let stats = stats.clone();
            let software = software.clone();
            tokio::spawn(async move {
                let _ = serve_turn_tls(listener, slot, context, software, stats).await;
            })
        };

        let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
        let client_config =
            tokio_rustls::rustls::ClientConfig::builder_with_provider(provider.clone())
                .with_safe_default_protocol_versions()
                .expect("default protocol versions")
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(AcceptAnyServerCert {
                    provider: provider.clone(),
                }))
                .with_no_client_auth();
        let connector = tokio_rustls::TlsConnector::from(Arc::new(client_config));
        let tcp = TcpStream::connect(local).await.expect("TCP connect");
        let client_address = tcp.local_addr().unwrap();
        let server_name =
            tokio_rustls::rustls::pki_types::ServerName::try_from("rstun-test-invalid").unwrap();
        let mut tls =
            tokio::time::timeout(Duration::from_secs(5), connector.connect(server_name, tcp))
                .await
                .expect("TLS connect timed out")
                .expect("TLS connect");

        let transaction_id = [0xe1; 12];
        tls.write_all(&binding_request(transaction_id))
            .await
            .expect("write Binding over TLS");
        let challenge = read_stream_frame(&mut tls).await;
        let (code, types) = error_attribute_types(&challenge);
        assert_eq!(code, 401, "anonymous Binding over TLS must get 401");
        for expected in [
            protocol::ATTR_REALM,
            protocol::ATTR_NONCE,
            auth::ATTR_PASSWORD_ALGORITHMS,
        ] {
            assert!(types.contains(&expected), "401 must carry 0x{expected:04x}");
        }

        let nonce = nonce_of(&challenge);
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Md5);
        let signed = authenticated_request(
            transaction_id,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
            ],
            &identity,
        );
        tls.write_all(&signed)
            .await
            .expect("write signed Binding over TLS");
        let success = read_stream_frame(&mut tls).await;
        assert_binding_success(&success, transaction_id, client_address);
        assert!(attribute_types(&success).contains(&protocol::ATTR_MESSAGE_INTEGRITY));
        assert!(auth::verify_integrity(
            &success,
            &identity.key,
            auth::KeyAlgorithm::Md5
        ));

        let _ = tls.shutdown().await;
        server.abort();
        let _ = server.await;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Binding over a real DTLS connection to the `--turn-dtls-listen` path:
    /// same 401 challenge -> signed 200 + `XOR-MAPPED-ADDRESS` flow, driven by
    /// `serve_turn_dtls` with the ECDSA P-256 fixture and a real `webrtc-dtls`
    /// client. No fixed sleep: the handshake and reads have explicit budgets.
    #[cfg(feature = "dtls")]
    #[tokio::test]
    async fn binding_over_dtls_uses_the_stun_auth_path() {
        let (dir, loaded) = ecdsa_test_material("dtls-binding", true);
        let material_slot: MaterialSlot = Arc::new(std::sync::RwLock::new(loaded.material));
        let mut listen_config = webrtc_util::conn::conn_udp_listener::ListenConfig {
            accept_filter: Some(Box::new(|packet: &[u8]| {
                // ContentType::Handshake == 22, record header is 13 bytes
                // (same filter as the server's DTLS listener).
                let looks_like_handshake = packet.len() >= 13 && packet[0] == 22;
                Box::pin(async move { looks_like_handshake })
            })),
            ..Default::default()
        };
        let listener = listen_config
            .listen("127.0.0.1:0")
            .await
            .expect("DTLS listener bind");
        let server_address = webrtc_util::conn::Listener::addr(&listener)
            .await
            .expect("DTLS listener addr");
        let context = Arc::new(with_auth(long_term_auth(false)));
        let turn = Arc::new(turn::Turn::new(turn::Config::default(), "rstun/test"));
        let stats = Arc::new(ServerStats::default());
        stats.set_turn(turn.clone());
        let software: Arc<str> = Arc::from(TEST_SOFTWARE);
        let server = {
            let context = context.clone();
            let stats = stats.clone();
            let software = software.clone();
            let material_slot = material_slot.clone();
            tokio::spawn(async move {
                let _ = serve_turn_dtls(listener, material_slot, context, software, stats).await;
            })
        };

        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let client_address = socket.local_addr().unwrap();
        socket.connect(server_address).await.unwrap();
        let client_config = webrtc_dtls::config::Config {
            insecure_skip_verify: true,
            server_name: "rstun-test-invalid".to_string(),
            ..Default::default()
        };
        let socket_conn: Arc<dyn webrtc_util::conn::Conn + Send + Sync> = Arc::new(socket);
        let client = tokio::time::timeout(
            Duration::from_secs(10),
            webrtc_dtls::conn::DTLSConn::new(socket_conn, client_config, true, None),
        )
        .await
        .expect("DTLS handshake timed out")
        .expect("DTLS handshake");

        use webrtc_util::conn::Conn as _;

        let transaction_id = [0xe2; 12];
        client
            .send(&binding_request(transaction_id))
            .await
            .expect("DTLS send Binding");
        let mut buffer = vec![0_u8; 2048];
        let length = tokio::time::timeout(Duration::from_secs(5), client.recv(&mut buffer))
            .await
            .expect("timed out waiting for the DTLS 401")
            .expect("DTLS recv");
        let challenge = buffer[..length].to_vec();
        let (code, types) = error_attribute_types(&challenge);
        assert_eq!(code, 401, "anonymous Binding over DTLS must get 401");
        for expected in [
            protocol::ATTR_REALM,
            protocol::ATTR_NONCE,
            auth::ATTR_PASSWORD_ALGORITHMS,
        ] {
            assert!(types.contains(&expected), "401 must carry 0x{expected:04x}");
        }

        let nonce = nonce_of(&challenge);
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Md5);
        let signed = authenticated_request(
            transaction_id,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
            ],
            &identity,
        );
        client
            .send(&signed)
            .await
            .expect("DTLS send signed Binding");
        let length = tokio::time::timeout(Duration::from_secs(5), client.recv(&mut buffer))
            .await
            .expect("timed out waiting for the DTLS 200")
            .expect("DTLS recv");
        let success = buffer[..length].to_vec();
        assert_binding_success(&success, transaction_id, client_address);
        assert!(attribute_types(&success).contains(&protocol::ATTR_MESSAGE_INTEGRITY));
        assert!(auth::verify_integrity(
            &success,
            &identity.key,
            auth::KeyAlgorithm::Md5
        ));

        let _ = client.close().await;
        server.abort();
        let _ = server.await;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// RFC 8489 §11 on the TURN DTLS listener: a cookieless request is answered
    /// with `500 Server Error` before TURN dispatch (method preserved), a
    /// cookieless indication is ignored, and normal Cookie Binding / TURN
    /// Allocate requests still reach their usual auth path (401 challenge).
    #[cfg(feature = "dtls")]
    #[tokio::test]
    async fn turn_dtls_cookieless_request_gets_500_and_normal_path_is_unchanged() {
        let (dir, loaded) = ecdsa_test_material("turn-dtls-cookieless", true);
        let material_slot: MaterialSlot = Arc::new(std::sync::RwLock::new(loaded.material));
        let mut listen_config = webrtc_util::conn::conn_udp_listener::ListenConfig {
            accept_filter: Some(Box::new(|packet: &[u8]| {
                let looks_like_handshake = packet.len() >= 13 && packet[0] == 22;
                Box::pin(async move { looks_like_handshake })
            })),
            ..Default::default()
        };
        let listener = listen_config
            .listen("127.0.0.1:0")
            .await
            .expect("DTLS listener bind");
        let server_address = webrtc_util::conn::Listener::addr(&listener)
            .await
            .expect("DTLS listener addr");
        // `--rfc3489-compat` must not turn TURN DTLS into classic mode: the
        // cookieless request still gets the standard 500 below.
        let context = Arc::new(ServerContext {
            rfc3489_compat: true,
            ..with_auth(long_term_auth(false))
        });
        let turn = Arc::new(turn::Turn::new(turn::Config::default(), "rstun/test"));
        let stats = Arc::new(ServerStats::default());
        stats.set_turn(turn.clone());
        let software: Arc<str> = Arc::from(TEST_SOFTWARE);
        let server = {
            let context = context.clone();
            let stats = stats.clone();
            let software = software.clone();
            let material_slot = material_slot.clone();
            tokio::spawn(async move {
                let _ = serve_turn_dtls(listener, material_slot, context, software, stats).await;
            })
        };

        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        socket.connect(server_address).await.unwrap();
        let client_config = webrtc_dtls::config::Config {
            insecure_skip_verify: true,
            server_name: "rstun-test-invalid".to_string(),
            ..Default::default()
        };
        let socket_conn: Arc<dyn webrtc_util::conn::Conn + Send + Sync> = Arc::new(socket);
        let client = tokio::time::timeout(
            Duration::from_secs(10),
            webrtc_dtls::conn::DTLSConn::new(socket_conn, client_config, true, None),
        )
        .await
        .expect("DTLS handshake timed out")
        .expect("DTLS handshake");

        use webrtc_util::conn::Conn as _;
        let exchange = |request: Vec<u8>| {
            let client = &client;
            async move {
                client.send(&request).await.expect("DTLS send");
                let mut buffer = vec![0_u8; 2048];
                let length = tokio::time::timeout(Duration::from_secs(5), client.recv(&mut buffer))
                    .await
                    .expect("timed out waiting for a DTLS response")
                    .expect("DTLS recv");
                buffer[..length].to_vec()
            }
        };

        let cookie = [0x11, 0x22, 0x33, 0x44];
        let tail = [0x51; 12];
        let response = exchange(classic_binding_request(cookie, tail)).await;
        assert_eq!(response.len(), 40);
        assert_eq!(&response[4..8], &protocol::MAGIC_COOKIE.to_be_bytes());
        assert_eq!(&response[8..20], &tail);
        assert_eq!(
            u16::from_be_bytes([response[0], response[1]]),
            protocol::message_type(0x0001, MessageClass::ErrorResponse)
        );
        assert_eq!(error_attribute_types(&response).0, 500);

        let allocate_type = protocol::message_type(turn::ALLOCATE_METHOD, MessageClass::Request);
        let allocate = classic_frame(allocate_type, cookie, [0x52; 12], &[]);
        let response = exchange(allocate).await;
        assert_eq!(&response[4..8], &protocol::MAGIC_COOKIE.to_be_bytes());
        assert_eq!(&response[8..20], &[0x52; 12]);
        assert_eq!(
            u16::from_be_bytes([response[0], response[1]]),
            protocol::message_type(turn::ALLOCATE_METHOD, MessageClass::ErrorResponse)
        );
        assert_eq!(error_attribute_types(&response).0, 500);

        // Cookieless indication → ignored (send now, read the response to the
        // next modern frame: that modern response is read first only if the
        // indication stayed silent).
        client
            .send(&classic_frame(0x0011, cookie, [0x53; 12], &[]))
            .await
            .expect("DTLS send indication");

        // Normal Cookie Binding request still takes the shared auth path → 401.
        let binding_tid = [0x54; 12];
        let response = exchange(binding_request(binding_tid)).await;
        let (code, types) = error_attribute_types(&response);
        assert_eq!(code, 401);
        assert!(types.contains(&auth::ATTR_PASSWORD_ALGORITHMS));

        // Normal Cookie TURN Allocate still reaches the TURN dispatcher → 401.
        let mut modern_allocate = binding_request([0x55; 12]);
        modern_allocate[0..2].copy_from_slice(&turn::ALLOCATE_METHOD.to_be_bytes());
        let response = exchange(modern_allocate).await;
        let (code, _) = error_attribute_types(&response);
        assert_eq!(code, 401);

        let _ = client.close().await;
        let buckets = stats.buckets(Transport::Udp);
        assert_eq!(buckets.ok, 4, "two 500s + Binding 401 + Allocate 401");
        assert_eq!(buckets.ignored, 1, "cookieless indication is ignored");
        assert_eq!(buckets.error, 0);
        assert_eq!(stats.counters(), (5, 4, 0));
        server.abort();
        let _ = server.await;
        let _ = std::fs::remove_dir_all(dir);
    }

    /// `(code, attributes)` of an error response, decoded once.
    fn error_attribute_types(response: &[u8]) -> (u16, Vec<u16>) {
        let message = protocol::parse(response).expect("error response must parse");
        let code = protocol::attributes(message.body)
            .find(|attribute| attribute.attr_type == protocol::ATTR_ERROR_CODE)
            .map(|attribute| u16::from(attribute.value[2]) * 100 + u16::from(attribute.value[3]))
            .expect("ERROR-CODE");
        let types = protocol::attributes(message.body)
            .map(|attribute| attribute.attr_type)
            .collect();
        (code, types)
    }

    fn nonce_of(response: &[u8]) -> String {
        let message = protocol::parse(response).expect("error response must parse");
        let nonce = protocol::attributes(message.body)
            .find(|attribute| attribute.attr_type == protocol::ATTR_NONCE)
            .expect("NONCE")
            .value;
        std::str::from_utf8(nonce).unwrap().to_string()
    }

    fn integrity_types(response: &[u8]) -> Vec<u16> {
        attribute_types(response)
            .into_iter()
            .filter(|attr| {
                *attr == protocol::ATTR_MESSAGE_INTEGRITY
                    || *attr == protocol::ATTR_MESSAGE_INTEGRITY_SHA256
            })
            .collect()
    }

    /// A Binding request carrying `attributes`, sealed with `algorithm` — the
    /// same construction a real client performs (body → header length that
    /// includes the integrity attribute → MAC).
    fn authenticated_request(
        transaction_id: [u8; 12],
        attributes: &[(u16, &[u8])],
        identity: &auth::Identity,
    ) -> Vec<u8> {
        let mut body = Vec::new();
        for (attr_type, value) in attributes {
            let padding = (4 - value.len() % 4) % 4;
            body.extend_from_slice(&attr_type.to_be_bytes());
            body.extend_from_slice(&(value.len() as u16).to_be_bytes());
            body.extend_from_slice(value);
            body.extend(std::iter::repeat_n(0_u8, padding));
        }
        let mut frame = Vec::with_capacity(HEADER_LEN + body.len());
        frame.extend_from_slice(&protocol::BINDING_REQUEST.to_be_bytes());
        frame.extend_from_slice(&(body.len() as u16).to_be_bytes());
        frame.extend_from_slice(&MAGIC_COOKIE.to_be_bytes());
        frame.extend_from_slice(&transaction_id);
        frame.extend_from_slice(&body);
        auth::seal(frame, identity)
    }

    fn long_term_identity(
        username: &str,
        password: &str,
        algorithm: auth::KeyAlgorithm,
    ) -> auth::Identity {
        auth::Identity {
            username: username.to_string(),
            key: auth::long_term_key(algorithm, username, "example.org", password),
            integrity: algorithm,
        }
    }

    #[test]
    fn auth_off_keeps_the_integrity_cluster_ignored() {
        // RFC 5389 §10.2.2: a client may send the authentication attributes
        // unprompted. Without configured credentials they must change nothing.
        let mut request = binding_request(TEST_TRANSACTION);
        let attributes: &[(u16, &[u8])] = &[
            (protocol::ATTR_USERNAME, b"user"),
            (protocol::ATTR_REALM, b"example.org"),
            (protocol::ATTR_NONCE, b"not a nonce"),
            (protocol::ATTR_MESSAGE_INTEGRITY, &[0xaa; 20]),
        ];
        let mut body = Vec::new();
        for (attr_type, value) in attributes {
            body.extend_from_slice(&attr_type.to_be_bytes());
            body.extend_from_slice(&(value.len() as u16).to_be_bytes());
            body.extend_from_slice(value);
            body.extend(std::iter::repeat_n(0_u8, (4 - value.len() % 4) % 4));
        }
        request[2..4].copy_from_slice(&(body.len() as u16).to_be_bytes());
        request.extend_from_slice(&body);

        let response = success_bytes(
            decide(
                &request,
                "198.51.100.9:5000".parse().unwrap(),
                "127.0.0.1:3478".parse().unwrap(),
                Transport::Udp,
                &ServerContext::default(),
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_binding_success(
            &response,
            TEST_TRANSACTION,
            "198.51.100.9:5000".parse().unwrap(),
        );
    }

    #[test]
    fn long_term_401_carries_realm_nonce_and_algorithms_then_the_answer_is_signed() {
        let context = with_auth(long_term_auth(false));
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        let request = binding_request(TEST_TRANSACTION);

        let challenge = success_bytes(
            decide(
                &request,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        let (code, types) = error_attribute_types(&challenge);
        assert_eq!(code, 401);
        for expected in [
            protocol::ATTR_REALM,
            protocol::ATTR_NONCE,
            auth::ATTR_PASSWORD_ALGORITHMS,
        ] {
            assert!(types.contains(&expected), "401 must carry 0x{expected:04x}");
        }
        // Not an answer about the peer: a challenge carries no mapped address.
        assert!(!types.contains(&ATTR_XOR_MAPPED_ADDRESS));

        // The client retries with USERNAME / REALM / the nonce we just issued
        // and a MAC; the answer is a success sealed with the same key.
        let nonce = nonce_of(&challenge);
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Md5);
        let signed = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
            ],
            &identity,
        );
        let response = success_bytes(
            decide(
                &signed,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_binding_success(&response, TEST_TRANSACTION, peer);
        let message = protocol::parse(&response).unwrap();
        let mac = protocol::attributes(message.body)
            .find(|attribute| attribute.attr_type == protocol::ATTR_MESSAGE_INTEGRITY)
            .expect("a success answer to a signed request is signed");
        assert!(auth::verify_integrity(
            &response,
            &identity.key,
            auth::KeyAlgorithm::Md5
        ));
        assert_eq!(mac.value.len(), 20);
        // The signature is the only difference from the unsigned answer.
        let plain = success_bytes(
            decide(
                &binding_request(TEST_TRANSACTION),
                peer,
                local,
                Transport::Udp,
                &ServerContext::default(),
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_eq!(response.len(), plain.len() + 24);
    }

    #[test]
    fn wrong_password_gets_401() {
        let context = with_auth(long_term_auth(false));
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        let challenge = success_bytes(
            decide(
                &binding_request(TEST_TRANSACTION),
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        let nonce = nonce_of(&challenge);
        let identity = long_term_identity("user", "wrong", auth::KeyAlgorithm::Md5);
        let signed = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
            ],
            &identity,
        );
        let response = success_bytes(
            decide(
                &signed,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_eq!(error_attribute_types(&response).0, 401);
        // Unknown user and a mismatching realm are 401 too, never a 420/400.
        let unknown = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"nobody"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
            ],
            &long_term_identity("nobody", "pass", auth::KeyAlgorithm::Md5),
        );
        let response = success_bytes(
            decide(
                &unknown,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_eq!(error_attribute_types(&response).0, 401);
        let other_realm = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"other.example"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
            ],
            &long_term_identity("user", "pass", auth::KeyAlgorithm::Md5),
        );
        let response = success_bytes(
            decide(
                &other_realm,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_eq!(error_attribute_types(&response).0, 401);
    }

    #[test]
    fn expired_nonce_gets_438_with_a_fresh_nonce() {
        // A lifetime of 0 seconds is rejected by `build_auth`, but the `Auth`
        // itself accepts it: the nonce is then already expired on arrival.
        let context = with_auth(auth::Auth::long_term(
            "example.org".to_string(),
            b"nonce-secret".to_vec(),
            vec![auth::User {
                username: "user".to_string(),
                password: "pass".to_string(),
            }],
            Duration::from_secs(0),
            false,
        ));
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        let nonce = context
            .auth
            .as_ref()
            .unwrap()
            .issue_nonce(peer, SystemTime::now());
        let signed = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
            ],
            &long_term_identity("user", "pass", auth::KeyAlgorithm::Md5),
        );
        let response = success_bytes(
            decide(
                &signed,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        let (code, types) = error_attribute_types(&response);
        assert_eq!(code, 438);
        assert!(types.contains(&protocol::ATTR_NONCE));
        assert!(types.contains(&protocol::ATTR_REALM));
        // RFC 8489 §9.2.4: 438 carries PASSWORD-ALGORITHMS too.
        assert!(types.contains(&auth::ATTR_PASSWORD_ALGORITHMS));
        // A forged (not ours) nonce is a 401: 438 would tell the client to
        // refresh, which is only true for a nonce we signed.
        let forged = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, b"f//499k954d6OL34oL9FSTvy64sA"),
            ],
            &long_term_identity("user", "pass", auth::KeyAlgorithm::Md5),
        );
        let response = success_bytes(
            decide(
                &forged,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_eq!(error_attribute_types(&response).0, 401);
    }

    #[test]
    fn missing_long_term_attributes_are_400_while_wrong_values_are_401() {
        // RFC 5389 §10.2.2 / RFC 8489 §9.2.4 split: an *incomplete* message is a
        // bad request; only a present-but-wrong value is a failed authentication.
        let context = with_auth(long_term_auth(false));
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        let nonce = context
            .auth
            .as_ref()
            .unwrap()
            .issue_nonce(peer, SystemTime::now());
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Md5);
        let code_of = |attributes: &[(u16, &[u8])]| {
            let request = authenticated_request(TEST_TRANSACTION, attributes, &identity);
            let response = success_bytes(
                decide(
                    &request,
                    peer,
                    local,
                    Transport::Udp,
                    &context,
                    TEST_SOFTWARE,
                )
                .unwrap(),
            );
            error_attribute_types(&response).0
        };

        // Missing NONCE: the pair USERNAME + REALM is not enough.
        assert_eq!(
            code_of(&[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
            ]),
            400
        );
        // Missing REALM.
        assert_eq!(
            code_of(&[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
            ]),
            400
        );
        // Missing both USERNAME and USERHASH (an empty identity is not a user).
        assert_eq!(
            code_of(&[
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
            ]),
            400
        );
        // Wrong *value* of the realm: 401, not 400 — every attribute is there.
        assert_eq!(
            code_of(&[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"other.example"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
            ]),
            401
        );
        // Sanity: the complete message authenticates.
        assert_binding_success(
            &success_bytes(
                decide(
                    &authenticated_request(
                        TEST_TRANSACTION,
                        &[
                            (protocol::ATTR_USERNAME, b"user"),
                            (protocol::ATTR_REALM, b"example.org"),
                            (protocol::ATTR_NONCE, nonce.as_bytes()),
                        ],
                        &identity,
                    ),
                    peer,
                    local,
                    Transport::Udp,
                    &context,
                    TEST_SOFTWARE,
                )
                .unwrap(),
            ),
            TEST_TRANSACTION,
            peer,
        );
    }

    #[test]
    fn auth_makes_the_reflection_estimate_cover_the_401() {
        // M1: a 28-byte RESPONSE-PORT probe under ratio 2.0 allows 76 bytes.
        // Without `--realm` the guard predicts the small success and would
        // answer; with authentication on the actual answer to *this*
        // (credential-less) request is the 108-byte 401, so the estimate must
        // be the challenge, not the success.
        let context = ServerContext {
            auth: Some(long_term_auth(false)),
            ..guarded_context(reflect_policy(20, limit::DEFAULT_REFLECT_RATIO))
        };
        let request = minimal_response_port_request(TEST_TRANSACTION, 23480);
        match guarded(
            &request,
            "198.51.100.9:5000",
            "127.0.0.1:3478",
            Transport::Udp,
            &context,
        ) {
            Decision::Respond(bytes) => {
                assert_eq!(
                    error_details(&bytes).0,
                    400,
                    "108 > allowed(28) = 76 → refuse with a 40-byte 400"
                );
                assert_eq!(bytes.len(), 40);
            }
            other => panic!("expected a 400 refusal, got {other:?}"),
        }
        assert_eq!(admission_of(&context).counters().reflect_rejected, 1);
    }

    #[test]
    fn authenticated_420_and_400_are_signed() {
        // RFC 5389 §10.2.2: an authenticated request gets a signed answer even
        // when the answer is an error (420 / 400); only 500 is out of reach.
        let context = with_auth(long_term_auth(false));
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        let nonce = context
            .auth
            .as_ref()
            .unwrap()
            .issue_nonce(peer, SystemTime::now());
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Md5);
        let key = identity.key.clone();

        let answer = |extra: &[(u16, &[u8])]| {
            let mut attributes = vec![
                (protocol::ATTR_USERNAME, b"user".as_slice()),
                (protocol::ATTR_REALM, b"example.org".as_slice()),
                (protocol::ATTR_NONCE, nonce.as_bytes() as &[u8]),
            ];
            attributes.extend_from_slice(extra);
            let request = authenticated_request(TEST_TRANSACTION, &attributes, &identity);
            success_bytes(
                decide(
                    &request,
                    peer,
                    local,
                    Transport::Udp,
                    &context,
                    TEST_SOFTWARE,
                )
                .unwrap(),
            )
        };

        // 420: an unknown comprehension-required attribute, authenticated.
        let response = answer(&[(0x7f01, b"\xde\xad")]);
        assert_eq!(error_attribute_types(&response).0, 420);
        assert!(
            auth::verify_integrity(&response, &key, auth::KeyAlgorithm::Md5),
            "the 420 must be signed with the request's key"
        );

        // 400: RESPONSE-PORT together with PADDING, authenticated. Both
        // attributes must precede MESSAGE-INTEGRITY to stay effective
        // (RFC 5389 §15.4 ignores attributes after the MAC), so sign the frame
        // directly instead of going through the response-oriented `seal`.
        let request = request_with_attributes(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
                (protocol::ATTR_RESPONSE_PORT, b"\x00\x50"),
                (protocol::ATTR_PADDING, b"\x00\x00\x00\x00"),
            ],
        );
        let request = auth::append_integrity(request, &key);
        let response = success_bytes(
            decide(
                &request,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_eq!(error_attribute_types(&response).0, 400);
        assert!(
            auth::verify_integrity(&response, &key, auth::KeyAlgorithm::Md5),
            "the 400 must be signed with the request's key"
        );
    }

    #[test]
    fn sha256_algorithm_and_userhash_authenticate() {
        let context = with_auth(long_term_auth(false));
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        let nonce = context
            .auth
            .as_ref()
            .unwrap()
            .issue_nonce(peer, SystemTime::now());

        // 1) PASSWORD-ALGORITHM=SHA256 + matching PASSWORD-ALGORITHMS +
        //    MESSAGE-INTEGRITY-SHA256.
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Sha256);
        let mut algorithm = Vec::new();
        algorithm.extend_from_slice(&auth::PASSWORD_ALGORITHM_SHA256.to_be_bytes());
        algorithm.extend_from_slice(&0_u16.to_be_bytes());
        let algorithms = [0, 1, 0, 0, 0, 2, 0, 0];
        let signed = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
                (auth::ATTR_PASSWORD_ALGORITHMS, &algorithms),
                (protocol::ATTR_PASSWORD_ALGORITHM, &algorithm),
            ],
            &identity,
        );
        let response = success_bytes(
            decide(
                &signed,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_binding_success(&response, TEST_TRANSACTION, peer);
        assert!(auth::verify_integrity(
            &response,
            &identity.key,
            auth::KeyAlgorithm::Sha256
        ));

        // 2) USERHASH instead of USERNAME (RFC 8489 §14.4) — same key, no
        //    USERNAME on the wire at all. The value is the **whole** 32-byte
        //    digest; this is the case a 16-byte prefix used to get wrong.
        let hash = auth::userhash("user", "example.org");
        assert_eq!(hash.len(), 32);
        let signed = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERHASH, &hash),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
                (auth::ATTR_PASSWORD_ALGORITHMS, &algorithms),
                (protocol::ATTR_PASSWORD_ALGORITHM, &algorithm),
            ],
            &identity,
        );
        let response = success_bytes(
            decide(
                &signed,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_binding_success(&response, TEST_TRANSACTION, peer);

        // 3) A 16-byte USERHASH is *not* USERHASH (RFC 8489 §14.4 fixes it at
        //    32 bytes): 401, and never a truncated-prefix match.
        let short_hash: [u8; 16] = hash[..16].try_into().expect("first 16 bytes");
        let signed = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERHASH, &short_hash),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
                (auth::ATTR_PASSWORD_ALGORITHMS, &algorithms),
                (protocol::ATTR_PASSWORD_ALGORITHM, &algorithm),
            ],
            &identity,
        );
        let response = success_bytes(
            decide(
                &signed,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_eq!(error_attribute_types(&response).0, 401);

        // 4) An unknown (but correctly sized) USERHASH is a 401, not a panic
        //    and not a 420.
        let signed = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERHASH, &[0_u8; 32]),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
                (auth::ATTR_PASSWORD_ALGORITHMS, &algorithms),
                (protocol::ATTR_PASSWORD_ALGORITHM, &algorithm),
            ],
            &identity,
        );
        let response = success_bytes(
            decide(
                &signed,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_eq!(error_attribute_types(&response).0, 401);
    }

    #[test]
    fn require_sha256_rejects_md5_credentials() {
        let context = with_auth(long_term_auth(true));
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        let nonce = context
            .auth
            .as_ref()
            .unwrap()
            .issue_nonce(peer, SystemTime::now());

        let signed = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
            ],
            &long_term_identity("user", "pass", auth::KeyAlgorithm::Md5),
        );
        let response = success_bytes(
            decide(
                &signed,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        let (code, _) = error_attribute_types(&response);
        assert_eq!(code, 401);

        // The 401 advertises SHA256 only, so a client can renegotiate.
        let challenge = success_bytes(
            decide(
                &binding_request(TEST_TRANSACTION),
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        let message = protocol::parse(&challenge).unwrap();
        let algorithms = protocol::attributes(message.body)
            .find(|attribute| attribute.attr_type == auth::ATTR_PASSWORD_ALGORITHMS)
            .expect("PASSWORD-ALGORITHMS")
            .value
            .to_vec();
        assert_eq!(algorithms, vec![0, 2, 0, 0]);

        // Explicit SHA256 negotiation still authenticates under the switch.
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Sha256);
        let mut algorithm = Vec::new();
        algorithm.extend_from_slice(&auth::PASSWORD_ALGORITHM_SHA256.to_be_bytes());
        algorithm.extend_from_slice(&0_u16.to_be_bytes());
        let signed = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
                (auth::ATTR_PASSWORD_ALGORITHMS, &[0, 2, 0, 0]),
                (protocol::ATTR_PASSWORD_ALGORITHM, &algorithm),
            ],
            &identity,
        );
        let response = success_bytes(
            decide(
                &signed,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_binding_success(&response, TEST_TRANSACTION, peer);
        assert!(attribute_types(&response).contains(&protocol::ATTR_MESSAGE_INTEGRITY_SHA256));
        assert!(auth::verify_integrity(
            &response,
            &identity.key,
            auth::KeyAlgorithm::Sha256
        ));
    }

    #[test]
    fn short_term_answers_400_without_credentials_and_401_for_a_bad_password() {
        let context = with_auth(auth::Auth::short_term(vec![auth::User {
            username: "user".to_string(),
            password: "pass".to_string(),
        }]));
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();

        // RFC 5389 §10.1.2: a short-term request without both USERNAME and
        // MESSAGE-INTEGRITY is a *bad request*.
        let response = success_bytes(
            decide(
                &binding_request(TEST_TRANSACTION),
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_eq!(error_attribute_types(&response).0, 400);
        // A bare `--auth-user`-style 401 has no realm/nonce to offer.
        let identity = auth::Identity {
            username: "user".to_string(),
            key: b"wrong".to_vec(),
            integrity: auth::KeyAlgorithm::Md5,
        };
        let signed = authenticated_request(
            TEST_TRANSACTION,
            &[(protocol::ATTR_USERNAME, b"user")],
            &identity,
        );
        let response = success_bytes(
            decide(
                &signed,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        let (code, types) = error_attribute_types(&response);
        assert_eq!(code, 401);
        assert!(!types.contains(&protocol::ATTR_NONCE));

        // The short-term key is the password itself (RFC 5389 §15.4).
        let identity = auth::Identity {
            username: "user".to_string(),
            key: b"pass".to_vec(),
            integrity: auth::KeyAlgorithm::Md5,
        };
        let signed = authenticated_request(
            TEST_TRANSACTION,
            &[(protocol::ATTR_USERNAME, b"user")],
            &identity,
        );
        let response = success_bytes(
            decide(
                &signed,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_binding_success(&response, TEST_TRANSACTION, peer);
    }

    #[test]
    fn short_term_mi_sha256_answers_with_only_mi_sha256() {
        let context = ServerContext {
            respond_fingerprint: true,
            ..with_auth(auth::Auth::short_term(vec![auth::User {
                username: "user".to_string(),
                password: "pass".to_string(),
            }]))
        };
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();

        // RFC 8489 §9.1.3: request with MESSAGE-INTEGRITY-SHA256 → answer with
        // the matching single attribute, no legacy MESSAGE-INTEGRITY and no
        // USERNAME.
        let identity = auth::Identity {
            username: "user".to_string(),
            key: b"pass".to_vec(),
            integrity: auth::KeyAlgorithm::Sha256,
        };
        let signed = authenticated_request(
            TEST_TRANSACTION,
            &[(protocol::ATTR_USERNAME, b"user")],
            &identity,
        );
        let response = success_bytes(guarded(
            &signed,
            &peer.to_string(),
            &local.to_string(),
            Transport::Udp,
            &context,
        ));
        assert_binding_success(&response, TEST_TRANSACTION, peer);
        assert_eq!(
            integrity_types(&response),
            vec![protocol::ATTR_MESSAGE_INTEGRITY_SHA256]
        );
        assert!(auth::verify_integrity(
            &response,
            b"pass",
            auth::KeyAlgorithm::Sha256
        ));
        assert!(
            attribute_types(&response)
                .iter()
                .all(|attr| *attr != protocol::ATTR_USERNAME),
            "responses must not carry USERNAME"
        );
        // `--fingerprint` stays last with MI-SHA256 before it.
        let types = attribute_types(&response);
        assert_eq!(
            &types[types.len() - 2..],
            &[
                protocol::ATTR_MESSAGE_INTEGRITY_SHA256,
                protocol::ATTR_FINGERPRINT
            ]
        );

        // Bad MAC → 401 (unsigned), missing integrity → 400 (unsigned).
        let wrong = auth::Identity {
            username: "user".to_string(),
            key: b"wrong".to_vec(),
            integrity: auth::KeyAlgorithm::Sha256,
        };
        let signed = authenticated_request(
            TEST_TRANSACTION,
            &[(protocol::ATTR_USERNAME, b"user")],
            &wrong,
        );
        let response = success_bytes(
            decide(
                &signed,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_eq!(error_attribute_types(&response).0, 401);
        assert!(integrity_types(&response).is_empty());

        let incomplete =
            request_with_attributes(TEST_TRANSACTION, &[(protocol::ATTR_USERNAME, b"user")]);
        let response = success_bytes(
            decide(
                &incomplete,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_eq!(error_attribute_types(&response).0, 400);
        assert!(integrity_types(&response).is_empty());
    }

    #[test]
    fn cli_auth_file_multi_user_short_term_mi_sha256() {
        let path = std::env::temp_dir().join(format!(
            "rstun-auth-file-{}-{}.txt",
            std::process::id(),
            SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(
            &path,
            "# multi-user short-term\nalice:secret42\nbob:hunter2\n",
        )
        .unwrap();
        let cli = Cli::try_parse_from([
            "rstun",
            "server",
            "--auth-file",
            path.to_str().expect("utf-8 temp path"),
        ])
        .unwrap();
        let Command::Server(args) = cli.command;
        let auth = build_auth(&args)
            .expect("valid auth-file configuration")
            .expect("short-term auth");
        let _ = std::fs::remove_file(&path);

        let context = with_auth(auth);
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        // The second user in the file must authenticate with its own password
        // and a single MESSAGE-INTEGRITY-SHA256 answer.
        let identity = auth::Identity {
            username: "bob".to_string(),
            key: b"hunter2".to_vec(),
            integrity: auth::KeyAlgorithm::Sha256,
        };
        let signed = authenticated_request(
            TEST_TRANSACTION,
            &[(protocol::ATTR_USERNAME, b"bob")],
            &identity,
        );
        let response = success_bytes(
            decide(
                &signed,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_binding_success(&response, TEST_TRANSACTION, peer);
        assert_eq!(
            integrity_types(&response),
            vec![protocol::ATTR_MESSAGE_INTEGRITY_SHA256]
        );
        assert!(auth::verify_integrity(
            &response,
            &identity.key,
            auth::KeyAlgorithm::Sha256
        ));
    }

    #[test]
    fn long_term_explicit_negotiation_bid_down_and_nonce_binding() {
        let context = with_auth(long_term_auth(false));
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let other_port: SocketAddr = "198.51.100.9:5001".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();

        // Challenge: 35-character cookie-prefixed NONCE + PASSWORD-ALGORITHMS.
        let challenge = success_bytes(
            decide(
                &binding_request(TEST_TRANSACTION),
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_eq!(error_attribute_types(&challenge).0, 401);
        let nonce = nonce_of(&challenge);
        assert_eq!(nonce.len(), auth::NONCE_LENGTH);
        assert!(nonce.starts_with("obMatJos2AAAD"));
        let list: Vec<u8> = {
            let message = protocol::parse(&challenge).unwrap();
            let value = protocol::attributes(message.body)
                .find(|attribute| attribute.attr_type == auth::ATTR_PASSWORD_ALGORITHMS)
                .expect("PASSWORD-ALGORITHMS")
                .value;
            value.to_vec()
        };
        assert_eq!(list, vec![0, 1, 0, 0, 0, 2, 0, 0]);
        let sha_alg = [0, 2, 0, 0];
        let md5_alg = [0, 1, 0, 0];
        let md5_identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Md5);
        let sha_identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Sha256);

        // Legacy MD5+MI request (no PASSWORD-*) → 200 signed with MESSAGE-INTEGRITY.
        let legacy = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
            ],
            &md5_identity,
        );
        let response = success_bytes(
            decide(
                &legacy,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_binding_success(&response, TEST_TRANSACTION, peer);
        assert_eq!(
            integrity_types(&response),
            vec![protocol::ATTR_MESSAGE_INTEGRITY]
        );
        assert!(auth::verify_integrity(
            &response,
            &md5_identity.key,
            auth::KeyAlgorithm::Md5
        ));

        // Explicit SHA256 negotiation + MI-SHA256 → 200 signed MI-SHA256 only.
        let explicit_sha = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
                (auth::ATTR_PASSWORD_ALGORITHMS, &list),
                (protocol::ATTR_PASSWORD_ALGORITHM, &sha_alg),
            ],
            &sha_identity,
        );
        let response = success_bytes(
            decide(
                &explicit_sha,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_binding_success(&response, TEST_TRANSACTION, peer);
        assert_eq!(
            integrity_types(&response),
            vec![protocol::ATTR_MESSAGE_INTEGRITY_SHA256]
        );
        assert!(auth::verify_integrity(
            &response,
            &sha_identity.key,
            auth::KeyAlgorithm::Sha256
        ));

        // Explicit MD5 negotiation + legacy MI request: response is still the
        // single MESSAGE-INTEGRITY-SHA256, computed with the MD5-derived key.
        let explicit_md5 = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
                (auth::ATTR_PASSWORD_ALGORITHMS, &list),
                (protocol::ATTR_PASSWORD_ALGORITHM, &md5_alg),
            ],
            &md5_identity,
        );
        let response = success_bytes(
            decide(
                &explicit_md5,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_binding_success(&response, TEST_TRANSACTION, peer);
        assert_eq!(
            integrity_types(&response),
            vec![protocol::ATTR_MESSAGE_INTEGRITY_SHA256]
        );
        assert!(auth::verify_integrity(
            &response,
            &md5_identity.key,
            auth::KeyAlgorithm::Sha256
        ));

        // Bid-down failures: 400 (unsigned), never 401 or a downgraded success.
        let mismatch = [0, 2, 0, 0];
        let unknown = [0, 3, 0, 0];
        let malformed = [0, 2, 0, 1];
        type Case<'a> = (&'a [(u16, &'a [u8])], &'a auth::Identity);
        let cases: [Case<'_>; 5] = [
            (
                &[(protocol::ATTR_PASSWORD_ALGORITHM, &sha_alg)],
                &sha_identity,
            ),
            (&[(auth::ATTR_PASSWORD_ALGORITHMS, &list)], &sha_identity),
            (
                &[
                    (auth::ATTR_PASSWORD_ALGORITHMS, &mismatch),
                    (protocol::ATTR_PASSWORD_ALGORITHM, &sha_alg),
                ],
                &sha_identity,
            ),
            (
                &[
                    (auth::ATTR_PASSWORD_ALGORITHMS, &list),
                    (protocol::ATTR_PASSWORD_ALGORITHM, &unknown),
                ],
                &sha_identity,
            ),
            (
                &[
                    (auth::ATTR_PASSWORD_ALGORITHMS, &list),
                    (protocol::ATTR_PASSWORD_ALGORITHM, &malformed),
                ],
                &sha_identity,
            ),
        ];
        for (extra, identity) in cases {
            let mut attributes = vec![
                (protocol::ATTR_USERNAME, b"user".as_slice()),
                (protocol::ATTR_REALM, b"example.org".as_slice()),
                (protocol::ATTR_NONCE, nonce.as_bytes() as &[u8]),
            ];
            attributes.extend_from_slice(extra);
            let request = authenticated_request(TEST_TRANSACTION, &attributes, identity);
            let response = success_bytes(
                decide(
                    &request,
                    peer,
                    local,
                    Transport::Udp,
                    &context,
                    TEST_SOFTWARE,
                )
                .unwrap(),
            );
            let (code, types) = error_attribute_types(&response);
            assert_eq!(code, 400, "bid-down failure must be 400");
            assert!(integrity_types(&response).is_empty());
            assert!(!types.contains(&protocol::ATTR_NONCE));
        }

        // NONCE binds the source port: another port gets a different nonce and
        // cannot reuse the first one (401).
        let challenge_other_port = success_bytes(
            decide(
                &binding_request(TEST_TRANSACTION),
                other_port,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        let other_nonce = nonce_of(&challenge_other_port);
        assert_ne!(other_nonce, nonce);
        let cross_port = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
                (auth::ATTR_PASSWORD_ALGORITHMS, &list),
                (protocol::ATTR_PASSWORD_ALGORITHM, &sha_alg),
            ],
            &sha_identity,
        );
        let response = success_bytes(
            decide(
                &cross_port,
                other_port,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_eq!(error_attribute_types(&response).0, 401);

        // Ordering: expired nonce + valid MAC → 438 (unsigned); expired nonce
        // + wrong MAC → 401.
        let auth_impl = context.auth.as_ref().unwrap();
        let expired = auth_impl.issue_nonce(peer, SystemTime::now() - Duration::from_secs(7200));
        let expired_valid = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, expired.as_bytes()),
            ],
            &md5_identity,
        );
        let response = success_bytes(
            decide(
                &expired_valid,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        let (code, types) = error_attribute_types(&response);
        assert_eq!(code, 438);
        assert!(integrity_types(&response).is_empty());
        assert!(types.contains(&protocol::ATTR_NONCE));
        assert!(types.contains(&protocol::ATTR_REALM));
        assert!(types.contains(&auth::ATTR_PASSWORD_ALGORITHMS));

        let wrong_identity = long_term_identity("user", "wrong", auth::KeyAlgorithm::Md5);
        let expired_wrong = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, expired.as_bytes()),
            ],
            &wrong_identity,
        );
        let response = success_bytes(
            decide(
                &expired_wrong,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_eq!(error_attribute_types(&response).0, 401);
        assert!(integrity_types(&response).is_empty());
    }

    #[test]
    fn authenticated_420_and_400_use_a_single_integrity_attribute() {
        let context = ServerContext {
            respond_fingerprint: true,
            ..with_auth(long_term_auth(false))
        };
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        let nonce = context
            .auth
            .as_ref()
            .unwrap()
            .issue_nonce(peer, SystemTime::now());
        let list = [0, 1, 0, 0, 0, 2, 0, 0];
        let sha_alg = [0, 2, 0, 0];
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Sha256);

        // 420 authenticated with explicit negotiation → only MI-SHA256.
        let signed = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
                (auth::ATTR_PASSWORD_ALGORITHMS, &list),
                (protocol::ATTR_PASSWORD_ALGORITHM, &sha_alg),
                (0x7f01, b"\xde\xad"),
            ],
            &identity,
        );
        let response = success_bytes(guarded(
            &signed,
            &peer.to_string(),
            &local.to_string(),
            Transport::Udp,
            &context,
        ));
        assert_eq!(error_attribute_types(&response).0, 420);
        assert_eq!(
            integrity_types(&response),
            vec![protocol::ATTR_MESSAGE_INTEGRITY_SHA256]
        );
        assert!(auth::verify_integrity(
            &response,
            &identity.key,
            auth::KeyAlgorithm::Sha256
        ));
        assert_response_fingerprint(&response);

        // 400 (PADDING + RESPONSE-PORT) authenticated with explicit negotiation.
        let frame = request_with_attributes(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
                (auth::ATTR_PASSWORD_ALGORITHMS, &list),
                (protocol::ATTR_PASSWORD_ALGORITHM, &sha_alg),
                (protocol::ATTR_RESPONSE_PORT, b"\x00\x50"),
                (protocol::ATTR_PADDING, b"\x00\x00\x00\x00"),
            ],
        );
        let signed = auth::append_integrity_with(frame, &identity.key, auth::KeyAlgorithm::Sha256);
        let response = success_bytes(guarded(
            &signed,
            &peer.to_string(),
            &local.to_string(),
            Transport::Udp,
            &context,
        ));
        assert_eq!(error_attribute_types(&response).0, 400);
        assert_eq!(
            integrity_types(&response),
            vec![protocol::ATTR_MESSAGE_INTEGRITY_SHA256]
        );
        assert!(auth::verify_integrity(
            &response,
            &identity.key,
            auth::KeyAlgorithm::Sha256
        ));
        assert_response_fingerprint(&response);
    }

    #[test]
    fn alternate_server_wins_over_authentication_only_in_anonymous_mode() {
        let server: SocketAddr = "192.0.2.9:3478".parse().unwrap();
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        // Strict default: 300 requires a valid credential (RFC 5389 §15.6 /
        // RFC 8489 §14.8), so an unauthenticated request gets the 401.
        let strict = ServerContext {
            alternate_server: Some(server),
            ..with_auth(long_term_auth(false))
        };
        let response = success_bytes(
            decide(
                &binding_request(TEST_TRANSACTION),
                peer,
                local,
                Transport::Udp,
                &strict,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_eq!(error_attribute_types(&response).0, 401);

        // Explicit `--alternate-allow-anonymous` keeps the legacy pre-auth,
        // unsigned 300 (a documented RFC deviation).
        let anonymous = ServerContext {
            alternate_server: Some(server),
            alternate_allow_anonymous: true,
            ..with_auth(long_term_auth(false))
        };
        let response = success_bytes(
            decide(
                &binding_request(TEST_TRANSACTION),
                peer,
                local,
                Transport::Udp,
                &anonymous,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_eq!(error_attribute_types(&response).0, 300);
        let message = protocol::parse(&response).unwrap();
        assert!(
            attribute_types(&response)
                .iter()
                .all(|attr| *attr != protocol::ATTR_MESSAGE_INTEGRITY
                    && *attr != protocol::ATTR_MESSAGE_INTEGRITY_SHA256),
            "anonymous 300 is unsigned"
        );
        let alternate = protocol::attributes(message.body)
            .find(|attribute| attribute.attr_type == protocol::ATTR_ALTERNATE_SERVER)
            .expect("ALTERNATE-SERVER");
        assert_eq!(
            protocol::decode_address_value(alternate.value),
            Some(server)
        );
    }

    #[test]
    fn authentication_comes_before_the_420_branch() {
        // An unauthenticated request must not learn which attributes this server
        // knows: the 401 wins over the 420, the 420 still wins once signed.
        let context = with_auth(long_term_auth(false));
        let peer: SocketAddr = "198.51.100.9:5000".parse().unwrap();
        let local: SocketAddr = "127.0.0.1:3478".parse().unwrap();
        let mut request = binding_request(TEST_TRANSACTION);
        request[2..4].copy_from_slice(&4_u16.to_be_bytes());
        request.extend_from_slice(&0x7f01_u16.to_be_bytes());
        request.extend_from_slice(&0_u16.to_be_bytes());
        let response = success_bytes(
            decide(
                &request,
                peer,
                local,
                Transport::Udp,
                &context,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_eq!(error_attribute_types(&response).0, 401);
    }

    #[test]
    fn invalid_authentication_configurations_fail_startup() {
        // Each of these would otherwise be a silent no-op: refuse to start.
        let cases: [(&str, Args); 8] = [
            (
                "--auth-user needs --auth-pass",
                Args {
                    auth_user: Some("user".to_string()),
                    ..Args::default()
                },
            ),
            (
                "--auth-pass needs --auth-user",
                Args {
                    auth_pass: Some("pass".to_string()),
                    ..Args::default()
                },
            ),
            (
                "--realm needs --auth-secret",
                Args {
                    realm: Some("example.org".to_string()),
                    auth_user: Some("user".to_string()),
                    auth_pass: Some("pass".to_string()),
                    ..Args::default()
                },
            ),
            (
                "--auth-secret only makes sense",
                Args {
                    auth_secret: Some("secret".to_string()),
                    auth_user: Some("user".to_string()),
                    auth_pass: Some("pass".to_string()),
                    ..Args::default()
                },
            ),
            (
                "--realm needs at least one user",
                Args {
                    realm: Some("example.org".to_string()),
                    auth_secret: Some("secret".to_string()),
                    ..Args::default()
                },
            ),
            (
                "--nonce-lifetime must be at least 1 second",
                Args {
                    realm: Some("example.org".to_string()),
                    auth_secret: Some("secret".to_string()),
                    auth_user: Some("user".to_string()),
                    auth_pass: Some("pass".to_string()),
                    nonce_lifetime: Some(0),
                    ..Args::default()
                },
            ),
            (
                "--nonce-lifetime needs --realm",
                Args {
                    auth_user: Some("user".to_string()),
                    auth_pass: Some("pass".to_string()),
                    nonce_lifetime: Some(60),
                    ..Args::default()
                },
            ),
            (
                "--auth-require-sha256 needs --realm",
                Args {
                    auth_user: Some("user".to_string()),
                    auth_pass: Some("pass".to_string()),
                    auth_require_sha256: true,
                    ..Args::default()
                },
            ),
        ];
        for (expected, args) in cases {
            let error = build_auth(&args).unwrap_err();
            assert!(error.contains(expected), "{error} != {expected}");
        }
        // And the good configurations build the mechanism they name.
        assert!(build_auth(&Args::default()).unwrap().is_none());
        let short = build_auth(&Args {
            auth_user: Some("user".to_string()),
            auth_pass: Some("pass".to_string()),
            ..Args::default()
        })
        .unwrap()
        .expect("short-term");
        assert_eq!(short.mode(), auth::Mode::ShortTerm);
        let long = build_auth(&Args {
            realm: Some("example.org".to_string()),
            auth_secret: Some("secret".to_string()),
            auth_user: Some("user".to_string()),
            auth_pass: Some("pass".to_string()),
            nonce_lifetime: Some(60),
            auth_require_sha256: true,
            ..Args::default()
        })
        .unwrap()
        .expect("long-term");
        assert_eq!(long.mode(), auth::Mode::LongTerm);
        assert!(long.require_sha256());
    }

    #[tokio::test]
    async fn a_401_flood_is_still_rate_limited() {
        // 401 is the largest answer this server emits for a small request, so it
        // must be the *admission* that bounds it, not the answer's shape: the
        // permit is taken before `decide` ever looks at the credentials.
        let admission = limit::Admission::new(limit::Policy {
            per_ip: Some(limit::Rate::new(1.0, 3.0)),
            ..limit::Policy::default()
        })
        .unwrap();
        let socket = Arc::new(udp_socket("127.0.0.1:0".parse().unwrap()).unwrap());
        let address = socket.local_addr().unwrap();
        let context = Arc::new(ServerContext {
            udp: vec![(address, socket.clone())],
            admission: Some(admission.clone()),
            ..with_auth(long_term_auth(false))
        });
        tokio::spawn(serve_udp(
            socket,
            context,
            Arc::from(TEST_SOFTWARE),
            Arc::new(ServerStats::default()),
        ));
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        for _ in 0..20 {
            client
                .send_to(&binding_request([0x91; 12]), address)
                .await
                .unwrap();
        }
        // Same one-second window as the rate-limit test above: absorbs stalls,
        // keeps the burst bound intact.
        let answered = drain(&client, Duration::from_millis(1000)).await;
        assert!(
            (1..=6).contains(&answered),
            "a 401 flood must be cut down to the burst size, got {answered}"
        );
        assert!(admission.counters().rate_limited_ip > 0);
    }

    #[tokio::test]
    async fn auth_probe_over_udp_gets_401_then_200() {
        // Same path as production: a real datagram through `serve_udp`.
        let socket = Arc::new(udp_socket("127.0.0.1:0".parse().unwrap()).unwrap());
        let address = socket.local_addr().unwrap();
        let transport = Arc::new(ServerContext {
            udp: vec![(address, socket.clone())],
            ..with_auth(long_term_auth(false))
        });
        let stats = Arc::new(ServerStats::default());
        tokio::spawn(serve_udp(
            socket.clone(),
            transport,
            Arc::from(TEST_SOFTWARE),
            stats.clone(),
        ));
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let (challenge, from) =
            udp_exchange(&client, address, &binding_request(TEST_TRANSACTION)).await;
        assert_eq!(from, address);
        let (code, types) = error_attribute_types(&challenge);
        assert_eq!(code, 401);
        assert!(types.contains(&auth::ATTR_PASSWORD_ALGORITHMS));

        let nonce = nonce_of(&challenge);
        let signed = authenticated_request(
            TEST_TRANSACTION,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
            ],
            &long_term_identity("user", "pass", auth::KeyAlgorithm::Md5),
        );
        let (response, _) = udp_exchange(&client, address, &signed).await;
        assert_binding_success(&response, TEST_TRANSACTION, client.local_addr().unwrap());
        assert_eq!(stats.counters(), (2, 2, 0));
    }

    /// End-to-end RFC 5780 federation: two cluster members on `127.0.0.1` and
    /// `127.0.0.2` share the primary and alt ports, mutually point at each
    /// other with `--alt-peer`, and answer all four CHANGE-REQUEST paths from
    /// the real four addresses. Also covers the 500 path when the peer emits.
    #[tokio::test]
    async fn federated_rfc5780_ring_answers_all_paths_and_peer_down_is_500() {
        if std::net::UdpSocket::bind("127.0.0.2:0").is_err() {
            eprintln!("skipping federated RFC 5780 test: 127.0.0.2 is not configured");
            return;
        }
        // Find two adjacent shared UDP ports free on both loopback addresses.
        let mut sockets = None;
        'find: for base in (21000..23000u16).step_by(2) {
            let port = base;
            let alt_port = base + 1;
            let mut bound = Vec::with_capacity(4);
            for (ip, p) in [
                ([127, 0, 0, 1], port),
                ([127, 0, 0, 1], alt_port),
                ([127, 0, 0, 2], port),
                ([127, 0, 0, 2], alt_port),
            ] {
                let address = SocketAddr::from((ip, p));
                match udp_socket(address) {
                    Ok(socket) => bound.push((address, Arc::new(socket))),
                    Err(_) => continue 'find,
                }
            }
            sockets = Some((port, alt_port, bound));
            break;
        }
        let Some((port, alt_port, bound)) = sockets else {
            eprintln!("skipping federated RFC 5780 test: no shared loopback ports");
            return;
        };
        let a_primary = SocketAddr::from(([127, 0, 0, 1], port));
        let a_alt = SocketAddr::from(([127, 0, 0, 1], alt_port));
        let b_primary = SocketAddr::from(([127, 0, 0, 2], port));
        let b_alt = SocketAddr::from(([127, 0, 0, 2], alt_port));
        let mut bound = bound.into_iter();
        let (_, a_primary_socket) = bound.next().unwrap();
        let (_, a_alt_socket) = bound.next().unwrap();
        let (_, b_primary_socket) = bound.next().unwrap();
        let (_, b_alt_socket) = bound.next().unwrap();

        let secret = b"federation-secret";
        let make_config =
            |id: &str, listen: &str, self_ip: [u8; 4], other_ip: [u8; 4], alt_peer: &str| {
                cluster::Config {
                    instance_id: id.to_string(),
                    listen: listen.parse().unwrap(),
                    peers: vec![
                        cluster::Member {
                            id: "a".to_string(),
                            addr: "127.0.0.1:0".parse().unwrap(),
                        },
                        cluster::Member {
                            id: "b".to_string(),
                            addr: "127.0.0.2:0".parse().unwrap(),
                        },
                    ],
                    secret: Some(secret.to_vec()),
                    listen_port: port,
                    tls_port: None,
                    dtls_port: None,
                    tcp_relay_ports: None,
                    tls_listen: Vec::new(),
                    dtls_listen: Vec::new(),
                    alt_peer: Some(alt_peer.to_string()),
                    alt_port: Some(alt_port),
                    listen_ipv4: Ipv4Addr::from(self_ip),
                    alt_other_ipv4: Ipv4Addr::from(other_ip),
                }
            };
        let config_a = make_config("a", "127.0.0.1:0", [127, 0, 0, 1], [127, 0, 0, 2], "b");
        let config_b = make_config("b", "127.0.0.2:0", [127, 0, 0, 2], [127, 0, 0, 1], "a");
        let (node_a, listener_a) = cluster::Cluster::bind(config_a).await.expect("bind a");
        let (node_b, listener_b) = cluster::Cluster::bind(config_b).await.expect("bind b");
        let members = vec![
            cluster::Member {
                id: "a".to_string(),
                addr: node_a.listen(),
            },
            cluster::Member {
                id: "b".to_string(),
                addr: node_b.listen(),
            },
        ];
        node_a.set_peers(members.clone()).unwrap();
        node_b.set_peers(members).unwrap();

        let make_context = |primary_socket: Arc<UdpSocket>,
                            primary_addr: SocketAddr,
                            alt_socket: Arc<UdpSocket>,
                            alt_addr: SocketAddr| {
            Arc::new(ServerContext {
                plan: None,
                federation: OnceLock::new(),
                udp: vec![(primary_addr, primary_socket), (alt_addr, alt_socket)],
                mapped_address: false,
                rfc3489_compat: false,
                hide_software: false,
                respond_fingerprint: false,
                admission: None,
                fingerprint: None,
                alternate_server: None,
                alternate_allow_anonymous: false,
                auth: None,

                allow_anonymous_stun: false,
                no_stun: false,
            })
        };
        let context_a = make_context(
            a_primary_socket.clone(),
            a_primary,
            a_alt_socket.clone(),
            a_alt,
        );
        let context_b = make_context(
            b_primary_socket.clone(),
            b_primary,
            b_alt_socket.clone(),
            b_alt,
        );
        let stats_a = Arc::new(ServerStats::default());
        let stats_b = Arc::new(ServerStats::default());
        let turn_a = Arc::new(turn::Turn::new(turn::Config::default(), "rstun/test"));
        let turn_b = Arc::new(turn::Turn::new(turn::Config::default(), "rstun/test"));
        stats_a.set_turn(turn_a.clone());
        stats_b.set_turn(turn_b.clone());
        turn_a.set_cluster(node_a.clone());
        turn_b.set_cluster(node_b.clone());
        node_a.start(Arc::downgrade(&turn_a), context_a.clone(), listener_a);
        node_b.start(Arc::downgrade(&turn_b), context_b.clone(), listener_b);
        node_a.handshake().await.expect("cluster a HELLO");
        node_b.handshake().await.expect("cluster b HELLO");
        let plan_a = node_a
            .federation_plan()
            .unwrap()
            .expect("a federation plan");
        let plan_b = node_b
            .federation_plan()
            .unwrap()
            .expect("b federation plan");
        assert_eq!(plan_a.successor.id, "b");
        assert_eq!(plan_a.predecessor.id, "b");
        assert_eq!(plan_b.successor.id, "a");
        context_a.set_federation(plan_a);
        context_b.set_federation(plan_b);

        let mut tasks = Vec::new();
        for (socket, context, stats) in [
            (a_primary_socket, context_a.clone(), stats_a.clone()),
            (a_alt_socket, context_a.clone(), stats_a.clone()),
            (b_primary_socket, context_b.clone(), stats_b.clone()),
            (b_alt_socket, context_b.clone(), stats_b.clone()),
        ] {
            tasks.push(tokio::spawn(serve_udp(
                socket,
                context,
                Arc::from(TEST_SOFTWARE),
                stats,
            )));
        }
        // Give the spawned UDP listeners a moment to enter recv.
        tokio::task::yield_now().await;

        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let client_address = client.local_addr().unwrap();
        let exchange = |request: Vec<u8>, target: SocketAddr| {
            let client = &client;
            async move {
                client.send_to(&request, target).await.unwrap();
                let mut buffer = [0_u8; 2048];
                let (length, from) =
                    tokio::time::timeout(Duration::from_secs(3), client.recv_from(&mut buffer))
                        .await
                        .expect("federated RFC 5780 response timed out")
                        .unwrap();
                (buffer[..length].to_vec(), from)
            }
        };
        let assert_response = |response: &[u8],
                               from: SocketAddr,
                               expected_from: SocketAddr,
                               origin: SocketAddr,
                               other: SocketAddr| {
            assert_eq!(from, expected_from);
            let message = protocol::parse(response).expect("response parses");
            assert_eq!(response_addresses(&message), (Some(origin), Some(other)));
            // RFC 5780 §6.1: the federated UDP answer must also carry the
            // legacy MAPPED-ADDRESS next to XOR-MAPPED-ADDRESS.
            let mapped = protocol::attributes(message.body)
                .find(|attribute| attribute.attr_type == protocol::ATTR_MAPPED_ADDRESS)
                .expect("MAPPED-ADDRESS in a federated RFC 5780 answer");
            assert_eq!(
                protocol::decode_address_value(mapped.value),
                Some(client_address)
            );
        };

        for (sequence, flags, expected_from, origin, other) in [
            (0x31, None, a_primary, a_primary, b_alt),
            (0x32, Some(protocol::CHANGE_PORT), a_alt, a_alt, b_primary),
            (0x33, Some(protocol::CHANGE_IP), b_primary, b_primary, a_alt),
            (
                0x34,
                Some(protocol::CHANGE_IP | protocol::CHANGE_PORT),
                b_alt,
                b_alt,
                a_primary,
            ),
        ] {
            let request = match flags {
                Some(flags) => change_request([sequence; 12], flags),
                None => binding_request([sequence; 12]),
            };
            let (response, from) = exchange(request, a_primary).await;
            assert_response(&response, from, expected_from, origin, other);
        }

        // Direct probe of OTHER-ADDRESS (b_alt) answers symmetrically.
        let (response, from) = exchange(binding_request([0x41; 12]), b_alt).await;
        assert_response(&response, from, b_alt, b_alt, a_primary);
        // change-ip on b_alt asks the predecessor (a) to emit from a_alt.
        let (response, from) =
            exchange(change_request([0x42; 12], protocol::CHANGE_IP), b_alt).await;
        assert_response(&response, from, a_alt, a_alt, b_primary);

        // Federation RFC 5780 is UDP-only: a TCP Binding on a federated member
        // answers a plain RFC 5389 Binding — no MAPPED-ADDRESS, RESPONSE-ORIGIN
        // or OTHER-ADDRESS (even though `--tcp` is on the shared sockets).
        assert!(context_a.is_federated());
        let tcp_response = success_bytes(
            decide(
                &binding_request([0x43; 12]),
                client_address,
                a_primary,
                Transport::Tcp,
                &context_a,
                TEST_SOFTWARE,
            )
            .unwrap(),
        );
        assert_binding_success(&tcp_response, [0x43; 12], client_address);
        let tcp_message = protocol::parse(&tcp_response).unwrap();
        let tcp_types: Vec<u16> = protocol::attributes(tcp_message.body)
            .map(|attribute| attribute.attr_type)
            .collect();
        assert!(tcp_types.contains(&protocol::ATTR_XOR_MAPPED_ADDRESS));
        for absent in [
            protocol::ATTR_MAPPED_ADDRESS,
            protocol::ATTR_RESPONSE_ORIGIN,
            protocol::ATTR_OTHER_ADDRESS,
        ] {
            assert!(
                !tcp_types.contains(&absent),
                "federated TCP Binding must not carry 0x{absent:04x}: {tcp_types:?}"
            );
        }

        // The alt socket is STUN-Binding-only: a TURN method falls through to
        // the STUN path (400), never into TURN/cluster handling.
        let allocate = {
            let mut bytes = Vec::with_capacity(HEADER_LEN);
            bytes.extend_from_slice(&0x0003_u16.to_be_bytes());
            bytes.extend_from_slice(&0_u16.to_be_bytes());
            bytes.extend_from_slice(&MAGIC_COOKIE.to_be_bytes());
            bytes.extend_from_slice(&[0x43; 12]);
            bytes
        };
        let (response, from) = exchange(allocate, a_alt).await;
        assert_eq!(from, a_alt);
        assert_eq!(error_attribute_types(&response).0, 400);

        // Peer down: remote-emission paths answer 500 from the entry socket,
        // while local/no-change and change-port keep working.
        node_b.shutdown();
        let (received_before, answered_before, dropped_before) = stats_a.counters();
        let (response, from) =
            exchange(change_request([0x51; 12], protocol::CHANGE_IP), a_primary).await;
        assert_eq!(from, a_primary);
        assert_eq!(error_attribute_types(&response).0, 500);
        let (response, from) = exchange(binding_request([0x52; 12]), a_primary).await;
        assert_response(&response, from, a_primary, a_primary, b_alt);
        let (response, from) =
            exchange(change_request([0x53; 12], protocol::CHANGE_PORT), a_primary).await;
        assert_response(&response, from, a_alt, a_alt, b_primary);
        let (received_after, answered_after, dropped_after) = stats_a.counters();
        assert_eq!(
            received_after - received_before,
            3,
            "all three requests reached the entry listener"
        );
        assert_eq!(
            answered_after - answered_before,
            3,
            "500 and local 200 answers are all delivered, never silently dropped"
        );
        assert_eq!(
            dropped_after - dropped_before,
            0,
            "peer-down answers must not be counted as dropped datagrams"
        );

        for task in tasks {
            task.abort();
        }
        node_a.shutdown();
        node_b.shutdown();
    }

    // ----- coturn operational parity (--allow-anonymous-stun / --no-stun / --no-udp) -----

    fn test_turn() -> Arc<turn::Turn> {
        Arc::new(turn::Turn::new(turn::Config::default(), TEST_SOFTWARE))
    }

    /// A STUN/TURN request with an arbitrary method and attributes, sealed with
    /// `identity` exactly like a real long-term client.
    fn signed_turn_request(
        method: u16,
        transaction_id: [u8; 12],
        attributes: &[(u16, &[u8])],
        identity: &auth::Identity,
    ) -> Vec<u8> {
        let mut body = Vec::new();
        for (attr_type, value) in attributes {
            protocol::push_attribute(&mut body, *attr_type, value);
        }
        let frame = protocol::encode_message(
            protocol::message_type(method, MessageClass::Request),
            &protocol::TransactionId(transaction_id),
            &body,
        );
        auth::seal(frame, identity)
    }

    /// An authenticated TURN Allocate (UDP transport) for `nonce`.
    fn authenticated_allocate(
        transaction_id: [u8; 12],
        nonce: &str,
        identity: &auth::Identity,
    ) -> Vec<u8> {
        let transport = [17_u8, 0, 0, 0];
        let lifetime = 300_u32.to_be_bytes();
        signed_turn_request(
            turn::ALLOCATE_METHOD,
            transaction_id,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, nonce.as_bytes()),
                (turn::ATTR_REQUESTED_TRANSPORT, &transport),
                (turn::ATTR_LIFETIME, lifetime.as_slice()),
            ],
            identity,
        )
    }

    fn allocate_request(transaction_id: [u8; 12]) -> Vec<u8> {
        let mut request = binding_request(transaction_id);
        request[0..2].copy_from_slice(&turn::ALLOCATE_METHOD.to_be_bytes());
        request
    }

    fn free_tcp_port() -> Option<u16> {
        let probe = std::net::TcpListener::bind("127.0.0.1:0").ok()?;
        let port = probe.local_addr().ok()?.port();
        drop(probe);
        Some(port)
    }

    /// A free TCP port that is guaranteed not to equal `excluded`, so two
    /// listeners in the same test cannot collide with each other.
    fn free_tcp_port_excluding(excluded: u16) -> Option<u16> {
        (0..64).find_map(|_| free_tcp_port().filter(|port| *port != excluded))
    }

    async fn free_dual_port_addr() -> Option<SocketAddr> {
        for _ in 0..32 {
            let port = free_udp_port().await?;
            let address = SocketAddr::from(([127, 0, 0, 1], port));
            if let Ok(probe) = std::net::TcpListener::bind(address) {
                drop(probe);
                return Some(address);
            }
        }
        None
    }

    #[test]
    fn mode_switches_default_off_and_parse_from_cli() {
        let defaults = Args::default();
        assert!(!defaults.allow_anonymous_stun);
        assert!(!defaults.no_stun);
        assert!(!defaults.no_udp);

        let cli = Cli::try_parse_from([
            "rstun",
            "server",
            "--allow-anonymous-stun",
            "--no-stun",
            "--no-udp",
        ])
        .unwrap();
        let Command::Server(args) = cli.command;
        assert!(args.allow_anonymous_stun);
        assert!(args.no_stun);
        assert!(args.no_udp);
    }

    #[test]
    fn mode_switch_validation_matrix() {
        assert_eq!(validate_mode_switches(&Args::default()), Ok(()));

        // --allow-anonymous-stun needs --turn.
        let allow_no_turn = Args {
            allow_anonymous_stun: true,
            ..Args::default()
        };
        let error = validate_mode_switches(&allow_no_turn).unwrap_err();
        assert!(
            error.contains("--allow-anonymous-stun needs --turn"),
            "{error}"
        );
        let allow = Args {
            allow_anonymous_stun: true,
            turn: true,
            ..Args::default()
        };
        assert_eq!(validate_mode_switches(&allow), Ok(()));

        let error = validate_mode_switches(&Args {
            allow_anonymous_stun: true,
            no_stun: true,
            turn: true,
            ..Args::default()
        })
        .unwrap_err();
        assert!(
            error.contains("--allow-anonymous-stun") && error.contains("--no-stun"),
            "{error}"
        );

        let error = validate_mode_switches(&Args {
            allow_anonymous_stun: true,
            turn: true,
            alternate_server: vec!["192.0.2.9:3478".parse().unwrap()],
            ..Args::default()
        })
        .unwrap_err();
        assert!(
            error.contains("--alternate-server") && error.contains("--allow-anonymous-stun"),
            "{error}"
        );
        let error = validate_mode_switches(&Args {
            allow_anonymous_stun: true,
            turn: true,
            alternate_allow_anonymous: true,
            ..Args::default()
        })
        .unwrap_err();
        assert!(
            error.contains("--alternate-allow-anonymous")
                && error.contains("--allow-anonymous-stun"),
            "{error}"
        );

        // --no-stun needs --turn and allows TURN-side transports.
        let no_stun_no_turn = Args {
            no_stun: true,
            ..Args::default()
        };
        let error = validate_mode_switches(&no_stun_no_turn).unwrap_err();
        assert!(error.contains("--no-stun needs --turn"), "{error}");
        let base = || Args {
            no_stun: true,
            turn: true,
            ..Args::default()
        };
        assert_eq!(validate_mode_switches(&base()), Ok(()));
        assert_eq!(
            validate_mode_switches(&Args {
                tcp: true,
                turn_tls_listen: vec!["127.0.0.1:5349".parse().unwrap()],
                turn_dtls_listen: vec!["127.0.0.1:5350".parse().unwrap()],
                ..base()
            }),
            Ok(())
        );

        let no_stun_conflicts: Vec<(&str, Args)> = vec![
            (
                "--allow-anonymous-stun",
                Args {
                    allow_anonymous_stun: true,
                    ..base()
                },
            ),
            (
                "--rfc3489-compat",
                Args {
                    rfc3489_compat: true,
                    ..base()
                },
            ),
            (
                "--stun-tls-listen",
                Args {
                    stun_tls_listen: vec!["127.0.0.1:5349".parse().unwrap()],
                    ..base()
                },
            ),
            (
                "--stun-dtls-listen",
                Args {
                    stun_dtls_listen: vec!["127.0.0.1:5350".parse().unwrap()],
                    ..base()
                },
            ),
            (
                "--alternate-server",
                Args {
                    alternate_server: vec!["192.0.2.9:3478".parse().unwrap()],
                    ..base()
                },
            ),
            (
                "--alternate-allow-anonymous",
                Args {
                    alternate_allow_anonymous: true,
                    ..base()
                },
            ),
            (
                "--alt-listen",
                Args {
                    alt_listen: Some("127.0.0.2:3478".parse().unwrap()),
                    ..base()
                },
            ),
            (
                "--alt-peer",
                Args {
                    alt_peer: Some("b".to_string()),
                    ..base()
                },
            ),
            (
                "--alt-port",
                Args {
                    alt_port: Some(3479),
                    ..base()
                },
            ),
            (
                "--mapped-address",
                Args {
                    mapped_address: true,
                    ..base()
                },
            ),
            (
                "--no-software-attribute",
                Args {
                    no_software_attribute: true,
                    ..base()
                },
            ),
            (
                "--check-fingerprint",
                Args {
                    check_fingerprint: true,
                    ..base()
                },
            ),
            (
                "--fingerprint",
                Args {
                    fingerprint: true,
                    ..base()
                },
            ),
            (
                "--reflect-min-request",
                Args {
                    reflect_min_request: Some(20),
                    ..base()
                },
            ),
            (
                "--reflect-ratio",
                Args {
                    reflect_ratio: Some(2.0),
                    ..base()
                },
            ),
        ];
        for (flag, args) in no_stun_conflicts {
            let error = validate_mode_switches(&args).expect_err("conflict must refuse");
            assert!(error.contains(flag), "{flag}: {error}");
            assert!(error.contains("--no-stun"), "{flag}: {error}");
        }

        // --no-udp needs another client listener and refuses UDP-only features.
        let no_udp_alone = Args {
            no_udp: true,
            ..Args::default()
        };
        let error = validate_mode_switches(&no_udp_alone).unwrap_err();
        assert!(
            error.contains("--no-udp leaves no client listener"),
            "{error}"
        );
        assert!(error.contains("--tcp"), "{error}");
        let udp_base = || Args {
            no_udp: true,
            tcp: true,
            ..Args::default()
        };
        assert_eq!(validate_mode_switches(&udp_base()), Ok(()));
        assert_eq!(
            validate_mode_switches(&Args {
                turn: true,
                turn_tls_listen: vec!["127.0.0.1:5349".parse().unwrap()],
                ..no_udp_alone.clone()
            }),
            Ok(())
        );
        assert_eq!(
            validate_mode_switches(&Args {
                turn: true,
                turn_dtls_listen: vec!["127.0.0.1:5350".parse().unwrap()],
                ..no_udp_alone.clone()
            }),
            Ok(())
        );
        assert_eq!(
            validate_mode_switches(&Args {
                stun_tls_listen: vec!["127.0.0.1:5349".parse().unwrap()],
                ..no_udp_alone.clone()
            }),
            Ok(())
        );
        assert_eq!(
            validate_mode_switches(&Args {
                stun_dtls_listen: vec!["127.0.0.1:5350".parse().unwrap()],
                ..no_udp_alone.clone()
            }),
            Ok(())
        );

        let error = validate_mode_switches(&Args {
            rfc3489_compat: true,
            ..udp_base()
        })
        .unwrap_err();
        assert!(error.contains("--rfc3489-compat"), "{error}");
        for (flag, args) in [
            (
                "--alt-listen",
                Args {
                    alt_listen: Some("127.0.0.2:3478".parse().unwrap()),
                    ..udp_base()
                },
            ),
            (
                "--alt-peer",
                Args {
                    alt_peer: Some("b".to_string()),
                    ..udp_base()
                },
            ),
            (
                "--alt-port",
                Args {
                    alt_port: Some(3479),
                    ..udp_base()
                },
            ),
        ] {
            let error = validate_mode_switches(&args).expect_err("conflict must refuse");
            assert!(error.contains(flag), "{flag}: {error}");
            assert!(error.contains("--no-udp"), "{flag}: {error}");
        }
    }

    #[tokio::test]
    async fn mode_switch_validation_runs_before_binding() {
        let occupied = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let address = occupied.local_addr().unwrap();
        let cases: [(Args, &[&str], &[&str]); 4] = [
            (
                Args {
                    listen: vec![address],
                    allow_anonymous_stun: true,
                    ..Args::default()
                },
                &["--allow-anonymous-stun needs --turn"],
                &[],
            ),
            (
                Args {
                    listen: vec![address],
                    no_stun: true,
                    ..Args::default()
                },
                &["--no-stun needs --turn"],
                &[],
            ),
            (
                Args {
                    listen: vec![address],
                    no_udp: true,
                    ..Args::default()
                },
                &["--no-udp leaves no client listener"],
                &[],
            ),
            // `--no-stun --stun-tls-listen` must be reported as an operation
            // mode conflict in every build: a lean build must not turn it into
            // a `tls` feature error, because mode validation runs first.
            (
                Args {
                    listen: vec![address],
                    turn: true,
                    no_stun: true,
                    stun_tls_listen: vec!["127.0.0.1:3479".parse().unwrap()],
                    ..Args::default()
                },
                &["--no-stun is TURN-only", "--stun-tls-listen"],
                &["`tls` feature", "invalid TLS configuration"],
            ),
        ];
        for (args, needles, forbidden) in cases {
            let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
            let subscriber = tracing_subscriber::fmt()
                .with_writer(LogBuffer(captured.clone()))
                .with_ansi(false)
                .with_max_level(tracing::Level::INFO)
                .finish();
            let guard = tracing::subscriber::set_default(subscriber);
            let code = run(args, Vec::new()).await;
            drop(guard);
            assert_eq!(code, ExitCode::FAILURE);
            let logs = String::from_utf8(captured.lock().unwrap().clone()).unwrap();
            assert!(
                logs.contains("invalid operation mode configuration"),
                "{logs}"
            );
            for needle in needles {
                assert!(logs.contains(needle), "{needle}: {logs}");
            }
            for text in forbidden {
                assert!(!logs.contains(text), "unexpected {text}: {logs}");
            }
            assert!(!logs.contains("failed to bind"), "{logs}");
        }
    }

    async fn wait_for_run_logs(args: Args, needles: &[&str]) {
        let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::fmt()
            .with_writer(LogBuffer(captured.clone()))
            .with_ansi(false)
            .with_max_level(tracing::Level::INFO)
            .finish();
        let guard = tracing::subscriber::set_default(subscriber);
        let task = tokio::spawn(run(args, Vec::new()));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let mut ok = false;
        loop {
            let logs = String::from_utf8(captured.lock().unwrap().clone()).unwrap();
            if needles.iter().all(|needle| logs.contains(needle)) {
                ok = true;
                break;
            }
            if task.is_finished() || tokio::time::Instant::now() >= deadline {
                dump_logs(&logs);
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        task.abort();
        let _ = task.await;
        drop(guard);
        assert!(ok, "startup logs did not contain {needles:?}");
    }

    fn dump_logs(logs: &str) {
        eprintln!("{logs}");
    }

    fn turn_run_args(allow_anonymous: bool, no_stun: bool, no_udp: bool) -> Args {
        Args {
            listen: vec!["127.0.0.1:0".parse().unwrap()],
            tcp: true,
            turn: true,
            realm: Some("example.org".into()),
            auth_secret: Some("secret".into()),
            auth_user: Some("user".into()),
            auth_pass: Some("pass".into()),
            rate_limit: Some(100),
            allow_anonymous_stun: allow_anonymous,
            no_stun,
            no_udp,
            ..Args::default()
        }
    }

    #[tokio::test]
    async fn mode_switches_log_the_enabled_modes() {
        wait_for_run_logs(
            turn_run_args(true, false, true),
            &[
                "anonymous STUN Binding allowed (--allow-anonymous-stun)",
                "plain UDP listeners disabled (--no-udp)",
            ],
        )
        .await;
        wait_for_run_logs(
            turn_run_args(false, true, true),
            &[
                "TURN-only mode: STUN Binding ignored (--no-stun)",
                "plain UDP listeners disabled (--no-udp)",
            ],
        )
        .await;
    }

    #[tokio::test]
    async fn bind_udp_enabled_false_only_binds_tcp_and_never_udp() {
        let Some(addr) = free_dual_port_addr().await else {
            return;
        };
        let bound = bind(&[addr], None, None, true, false).expect("TCP-only bind");
        assert!(bound.udp.is_empty(), "no plain UDP listener may be bound");
        assert_eq!(bound.tcp.len(), 1);
        let probe =
            std::net::UdpSocket::bind(addr).expect("UDP port must remain unbound with --no-udp");
        drop(probe);
        drop(bound);

        let empty = bind(&[addr], None, None, false, false).expect("nothing to bind");
        assert!(empty.udp.is_empty());
        assert!(empty.tcp.is_empty());

        let full = bind(&[addr], None, None, false, true).expect("default UDP bind");
        assert_eq!(full.udp.len(), 1);
        assert!(full.tcp.is_empty());
    }

    #[tokio::test]
    async fn no_udp_with_tcp_runs_without_binding_udp_and_healthz_counts_only_tcp() {
        let Some(address) = free_dual_port_addr().await else {
            return;
        };
        let Some(health_port) = free_tcp_port_excluding(address.port()) else {
            return;
        };
        let health: SocketAddr = SocketAddr::from(([127, 0, 0, 1], health_port));
        let args = Args {
            listen: vec![address],
            tcp: true,
            no_udp: true,
            health_listen: Some(health),
            ..Args::default()
        };
        let task = tokio::spawn(run(args, Vec::new()));

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let mut stream = loop {
            match TcpStream::connect(address).await {
                Ok(stream) => break stream,
                Err(_) if tokio::time::Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                Err(error) => panic!("TCP listener never came up: {error}"),
            }
        };
        let tid = [0xa5; 12];
        let response = tokio::time::timeout(
            Duration::from_secs(3),
            tcp_round_trip(&mut stream, &binding_request(tid)),
        )
        .await
        .expect("TCP Binding timed out");
        assert_eq!(
            u16::from_be_bytes([response[0], response[1]]),
            BINDING_SUCCESS_RESPONSE
        );
        assert_eq!(&response[8..20], &tid);

        // The plain UDP port is free: --no-udp skipped binding it.
        let udp_probe =
            std::net::UdpSocket::bind(address).expect("plain UDP must not be bound with --no-udp");
        drop(udp_probe);

        // /healthz counts only the listener that actually started (TCP = 1).
        let reply = loop {
            match TcpStream::connect(health).await {
                Ok(mut health_stream) => {
                    health_stream
                        .write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\n\r\n")
                        .await
                        .unwrap();
                    let mut body = Vec::new();
                    tokio::time::timeout(
                        Duration::from_secs(2),
                        health_stream.read_to_end(&mut body),
                    )
                    .await
                    .expect("healthz timed out")
                    .unwrap();
                    break String::from_utf8_lossy(&body).into_owned();
                }
                Err(_) if tokio::time::Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                Err(error) => panic!("health listener never came up: {error}"),
            }
        };
        assert!(
            reply.contains("\"listeners\":1"),
            "only the TCP listener should be counted: {reply}"
        );

        task.abort();
        let _ = task.await;
    }

    #[tokio::test]
    async fn allow_anonymous_stun_over_udp_answers_unsigned_and_keeps_turn_auth() {
        let socket = Arc::new(udp_socket("127.0.0.1:0".parse().unwrap()).unwrap());
        let address = socket.local_addr().unwrap();
        let context = Arc::new(ServerContext {
            udp: vec![(address, socket.clone())],
            allow_anonymous_stun: true,
            ..with_auth(long_term_auth(false))
        });
        let turn = test_turn();
        let stats = Arc::new(ServerStats::default());
        stats.set_turn(turn);
        tokio::spawn(serve_udp(
            socket,
            context.clone(),
            Arc::from(TEST_SOFTWARE),
            stats.clone(),
        ));
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let client_address = client.local_addr().unwrap();

        let tid = [0xd1; 12];
        let (response, _) = udp_exchange(&client, address, &binding_request(tid)).await;
        assert_binding_success(&response, tid, client_address);
        assert!(attribute_types(&response).contains(&protocol::ATTR_SOFTWARE));
        assert!(
            integrity_types(&response).is_empty(),
            "anonymous Binding must not be signed"
        );

        // Even a Binding carrying forged/invalid credentials stays anonymous.
        let tid = [0xd2; 12];
        let forged = request_with_attributes(
            tid,
            &[
                (protocol::ATTR_USERNAME, b"user"),
                (protocol::ATTR_REALM, b"example.org"),
                (protocol::ATTR_NONCE, b"not-a-real-nonce"),
                (protocol::ATTR_MESSAGE_INTEGRITY, &[0xaa; 20]),
            ],
        );
        let (response, _) = udp_exchange(&client, address, &forged).await;
        assert_binding_success(&response, tid, client_address);
        assert!(integrity_types(&response).is_empty());
        assert_eq!(
            context.auth.as_ref().unwrap().counters().snapshot(),
            (0, 0, 0, 0),
            "anonymous Binding must not touch auth counters"
        );

        // TURN Allocate still takes the long-term auth path and succeeds with
        // valid credentials.
        let challenge_tid = [0xd3; 12];
        let (challenge, _) = udp_exchange(&client, address, &allocate_request(challenge_tid)).await;
        let (code, types) = error_attribute_types(&challenge);
        assert_eq!(code, 401);
        assert!(types.contains(&auth::ATTR_PASSWORD_ALGORITHMS));
        let nonce = nonce_of(&challenge);
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Md5);
        let success_tid = [0xd4; 12];
        let signed = authenticated_allocate(success_tid, &nonce, &identity);
        let (success, _) = udp_exchange(&client, address, &signed).await;
        assert_eq!(
            protocol::message_class(u16::from_be_bytes([success[0], success[1]])),
            MessageClass::SuccessResponse
        );
        assert_eq!(
            protocol::message_method(u16::from_be_bytes([success[0], success[1]])),
            turn::ALLOCATE_METHOD
        );
        assert_eq!(&success[8..20], &success_tid);

        let buckets = stats.buckets(Transport::Udp);
        assert_eq!(buckets.ok, 4);
        assert_eq!(buckets.ignored, 0);
        assert_eq!(buckets.error, 0);
        assert_eq!(stats.counters(), (4, 4, 0));
    }

    #[test]
    fn allow_anonymous_stun_reflection_estimate_ignores_the_401_challenge() {
        let context = ServerContext {
            auth: Some(long_term_auth(false)),
            allow_anonymous_stun: true,
            ..guarded_context(reflect_policy(20, limit::DEFAULT_REFLECT_RATIO))
        };
        let request = minimal_response_port_request(TEST_TRANSACTION, 23480);
        let bytes = success_bytes(guarded(
            &request,
            "198.51.100.9:5000",
            "127.0.0.1:3478",
            Transport::Udp,
            &context,
        ));
        assert_eq!(
            u16::from_be_bytes([bytes[0], bytes[1]]),
            BINDING_SUCCESS_RESPONSE,
            "anonymous mode estimates the success answer, not a 108-byte 401"
        );
        assert!(integrity_types(&bytes).is_empty());
        assert_eq!(admission_of(&context).counters().reflect_rejected, 0);
    }

    #[tokio::test]
    async fn no_stun_ignores_binding_over_udp_and_keeps_turn_working() {
        let socket = Arc::new(udp_socket("127.0.0.1:0".parse().unwrap()).unwrap());
        let address = socket.local_addr().unwrap();
        let context = Arc::new(ServerContext {
            udp: vec![(address, socket.clone())],
            no_stun: true,
            ..with_auth(long_term_auth(false))
        });
        let turn = test_turn();
        let stats = Arc::new(ServerStats::default());
        stats.set_turn(turn);
        tokio::spawn(serve_udp(
            socket,
            context,
            Arc::from(TEST_SOFTWARE),
            stats.clone(),
        ));
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let mut buffer = [0_u8; 2048];

        client
            .send_to(&binding_request([0xe1; 12]), address)
            .await
            .unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(250), client.recv_from(&mut buffer))
                .await
                .is_err(),
            "Binding must get no response under --no-stun"
        );

        // Malformed frames still take the error path.
        client
            .send_to(&[0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00], address)
            .await
            .unwrap();

        let (challenge, _) = udp_exchange(&client, address, &allocate_request([0xe2; 12])).await;
        let (code, _) = error_attribute_types(&challenge);
        assert_eq!(code, 401);
        let nonce = nonce_of(&challenge);
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Md5);
        let signed = authenticated_allocate([0xe3; 12], &nonce, &identity);
        let (success, _) = udp_exchange(&client, address, &signed).await;
        assert_eq!(
            protocol::message_class(u16::from_be_bytes([success[0], success[1]])),
            MessageClass::SuccessResponse
        );

        let buckets = stats.buckets(Transport::Udp);
        assert_eq!(buckets.ignored, 1, "the Binding request is ignored");
        assert_eq!(buckets.error, 1, "malformed frame stays an error");
        assert_eq!(buckets.ok, 2);
        assert_eq!(stats.counters(), (4, 2, 1));
    }

    #[tokio::test]
    async fn no_stun_binding_still_obeys_admission_limits() {
        let socket = Arc::new(udp_socket("127.0.0.1:0".parse().unwrap()).unwrap());
        let address = socket.local_addr().unwrap();
        // Deterministic per-IP cap: one token total, negligible refill.
        let admission = limit::Admission::new(limit::Policy {
            per_ip: Some(limit::Rate::new(0.001, 1.0)),
            ..limit::Policy::default()
        })
        .expect("policy must build");
        let context = Arc::new(ServerContext {
            udp: vec![(address, socket.clone())],
            no_stun: true,
            admission: Some(admission.clone()),
            ..with_auth(long_term_auth(false))
        });
        let stats = Arc::new(ServerStats::default());
        stats.set_turn(test_turn());
        tokio::spawn(serve_udp(
            socket,
            context,
            Arc::from(TEST_SOFTWARE),
            stats.clone(),
        ));
        let client = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let mut buffer = [0_u8; 2048];

        // Within the limit: admitted, then ignored by --no-stun (no response).
        client
            .send_to(&binding_request([0xf1; 12]), address)
            .await
            .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            if stats.buckets(Transport::Udp).ignored == 1 {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the admitted Binding was never ignored: {:?}",
                stats.buckets(Transport::Udp)
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(200), client.recv_from(&mut buffer))
                .await
                .is_err(),
            "ignored Binding must get no response"
        );
        let buckets = stats.buckets(Transport::Udp);
        assert_eq!(buckets.ignored, 1);
        assert_eq!(buckets.dropped, 0);
        assert_eq!(buckets.ok, 0);
        assert_eq!(buckets.error, 0);
        assert_eq!(admission.counters().rate_limited_ip, 0);
        assert_eq!(stats.counters(), (1, 0, 0));

        // Over the limit: the abuse guard refuses before --no-stun is reached,
        // so it is counted as dropped (with no response either).
        client
            .send_to(&binding_request([0xf2; 12]), address)
            .await
            .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            if stats.buckets(Transport::Udp).dropped == 1 {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the rate-limited Binding was never dropped: {:?}",
                stats.buckets(Transport::Udp)
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(200), client.recv_from(&mut buffer))
                .await
                .is_err(),
            "rate-limited Binding must get no response"
        );
        let buckets = stats.buckets(Transport::Udp);
        assert_eq!(buckets.ignored, 1, "only the admitted Binding is ignored");
        assert_eq!(buckets.dropped, 1);
        assert_eq!(buckets.ok, 0);
        assert_eq!(buckets.error, 0);
        assert_eq!(admission.counters().rate_limited_ip, 1);
        assert_eq!(stats.counters(), (2, 0, 1));
    }

    #[tokio::test]
    async fn no_stun_ignores_binding_over_tcp_and_keeps_connection_for_turn() {
        let listener = tcp_listener("127.0.0.1:0".parse().unwrap()).unwrap();
        let local = listener.local_addr().unwrap();
        let context = Arc::new(ServerContext {
            no_stun: true,
            ..with_auth(long_term_auth(false))
        });
        let turn = test_turn();
        let stats = Arc::new(ServerStats::default());
        stats.set_turn(turn);
        tokio::spawn(serve_tcp(
            listener,
            context,
            Arc::from(TEST_SOFTWARE),
            stats.clone(),
        ));
        let mut stream = TcpStream::connect(local).await.unwrap();
        let mut buffer = [0_u8; 64];
        stream
            .write_all(&binding_request([0xe4; 12]))
            .await
            .unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(250), stream.read(&mut buffer))
                .await
                .is_err(),
            "Binding must get no response under --no-stun"
        );

        let challenge = tcp_round_trip(&mut stream, &allocate_request([0xe5; 12])).await;
        let (code, _) = error_attribute_types(&challenge);
        assert_eq!(code, 401);
        let nonce = nonce_of(&challenge);
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Md5);
        let signed = authenticated_allocate([0xe6; 12], &nonce, &identity);
        let success = tcp_round_trip(&mut stream, &signed).await;
        assert_eq!(
            protocol::message_class(u16::from_be_bytes([success[0], success[1]])),
            MessageClass::SuccessResponse
        );

        let buckets = stats.buckets(Transport::Tcp);
        assert_eq!(buckets.ignored, 1);
        assert_eq!(buckets.ok, 2);
        assert_eq!(stats.counters(), (3, 2, 0));
    }

    #[cfg(feature = "tls")]
    async fn start_turn_tls_server_for_test(
        loaded: LoadedMaterial,
        context: Arc<ServerContext>,
        turn: Arc<turn::Turn>,
    ) -> (SocketAddr, Arc<ServerStats>, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let local = listener.local_addr().unwrap();
        let slot: MaterialSlot = Arc::new(std::sync::RwLock::new(loaded.material));
        let stats = Arc::new(ServerStats::default());
        stats.set_turn(turn);
        let software: Arc<str> = Arc::from(TEST_SOFTWARE);
        let server_stats = stats.clone();
        let server = tokio::spawn(async move {
            let _ = serve_turn_tls(listener, slot, context, software, stats).await;
        });
        (local, server_stats, server)
    }

    #[cfg(feature = "dtls")]
    async fn start_turn_dtls_server_for_test(
        loaded: LoadedMaterial,
        context: Arc<ServerContext>,
        turn: Arc<turn::Turn>,
    ) -> (SocketAddr, Arc<ServerStats>, tokio::task::JoinHandle<()>) {
        let material_slot: MaterialSlot = Arc::new(std::sync::RwLock::new(loaded.material));
        let mut listen_config = webrtc_util::conn::conn_udp_listener::ListenConfig {
            accept_filter: Some(Box::new(|packet: &[u8]| {
                let looks_like_handshake = packet.len() >= 13 && packet[0] == 22;
                Box::pin(async move { looks_like_handshake })
            })),
            ..Default::default()
        };
        let listener = listen_config
            .listen("127.0.0.1:0")
            .await
            .expect("TURN DTLS listener bind");
        let server_address = webrtc_util::conn::Listener::addr(&listener)
            .await
            .expect("TURN DTLS listener addr");
        let stats = Arc::new(ServerStats::default());
        stats.set_turn(turn);
        let software: Arc<str> = Arc::from(TEST_SOFTWARE);
        let server_stats = stats.clone();
        let server = tokio::spawn(async move {
            let _ = serve_turn_dtls(listener, material_slot, context, software, stats).await;
        });
        (server_address, server_stats, server)
    }

    #[cfg(feature = "tls")]
    #[tokio::test]
    async fn allow_anonymous_stun_over_tls_answers_unsigned_and_keeps_turn_auth() {
        let (dir, loaded) = ecdsa_test_material("allow-anon-tls", false);
        let context = Arc::new(ServerContext {
            allow_anonymous_stun: true,
            ..with_auth(long_term_auth(false))
        });
        let (local, rest, server) =
            start_turn_tls_server_for_test(loaded, context.clone(), test_turn()).await;
        assert_eq!(rest.buckets(Transport::Tcp).ok, 0);

        let mut tls = tls_connect(local, &[b"stun.turn"])
            .await
            .expect("TLS connect");
        let client_address = tls.get_ref().0.local_addr().unwrap();
        let tid = [0xd5; 12];
        tls.write_all(&binding_request(tid)).await.unwrap();
        let response = read_stream_frame(&mut tls).await;
        assert_binding_success(&response, tid, client_address);
        assert!(
            integrity_types(&response).is_empty(),
            "anonymous Binding over TLS must be unsigned"
        );
        assert_eq!(
            context.auth.as_ref().unwrap().counters().snapshot(),
            (0, 0, 0, 0)
        );

        tls.write_all(&allocate_request([0xd6; 12])).await.unwrap();
        let challenge = read_stream_frame(&mut tls).await;
        let (code, _) = error_attribute_types(&challenge);
        assert_eq!(code, 401);
        let nonce = nonce_of(&challenge);
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Md5);
        tls.write_all(&authenticated_allocate([0xd7; 12], &nonce, &identity))
            .await
            .unwrap();
        let success = read_stream_frame(&mut tls).await;
        assert_eq!(
            protocol::message_class(u16::from_be_bytes([success[0], success[1]])),
            MessageClass::SuccessResponse
        );

        let _ = tls.shutdown().await;
        server.abort();
        let _ = server.await;
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(feature = "dtls")]
    #[tokio::test]
    async fn allow_anonymous_stun_over_dtls_answers_unsigned_and_keeps_turn_auth() {
        let (dir, loaded) = ecdsa_test_material("allow-anon-dtls", true);
        let context = Arc::new(ServerContext {
            allow_anonymous_stun: true,
            ..with_auth(long_term_auth(false))
        });
        let (local, _stats, server) =
            start_turn_dtls_server_for_test(loaded, context.clone(), test_turn()).await;
        let (client, client_address) = connect_dtls_stun_client(local).await;

        let tid = [0xd8; 12];
        let response = dtls_exchange(&client, &binding_request(tid)).await;
        assert_binding_success(&response, tid, client_address);
        assert!(
            integrity_types(&response).is_empty(),
            "anonymous Binding over DTLS must be unsigned"
        );
        assert_eq!(
            context.auth.as_ref().unwrap().counters().snapshot(),
            (0, 0, 0, 0)
        );

        let challenge = dtls_exchange(&client, &allocate_request([0xd9; 12])).await;
        let (code, _) = error_attribute_types(&challenge);
        assert_eq!(code, 401);
        let nonce = nonce_of(&challenge);
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Md5);
        let success = dtls_exchange(
            &client,
            &authenticated_allocate([0xda; 12], &nonce, &identity),
        )
        .await;
        assert_eq!(
            protocol::message_class(u16::from_be_bytes([success[0], success[1]])),
            MessageClass::SuccessResponse
        );

        let _ = client.close().await;
        server.abort();
        let _ = server.await;
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(feature = "tls")]
    #[tokio::test]
    async fn no_stun_ignores_binding_over_tls_and_keeps_connection_for_turn() {
        let (dir, loaded) = ecdsa_test_material("no-stun-tls", false);
        let context = Arc::new(ServerContext {
            no_stun: true,
            ..with_auth(long_term_auth(false))
        });
        let (local, stats, server) =
            start_turn_tls_server_for_test(loaded, context, test_turn()).await;

        let mut tls = tls_connect(local, &[b"stun.turn"])
            .await
            .expect("TLS connect");
        tls.write_all(&binding_request([0xe7; 12])).await.unwrap();
        let mut buffer = [0_u8; 64];
        assert!(
            tokio::time::timeout(Duration::from_millis(250), tls.read(&mut buffer))
                .await
                .is_err(),
            "Binding must get no response under --no-stun"
        );

        tls.write_all(&allocate_request([0xe8; 12])).await.unwrap();
        let challenge = read_stream_frame(&mut tls).await;
        let (code, _) = error_attribute_types(&challenge);
        assert_eq!(code, 401);
        let nonce = nonce_of(&challenge);
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Md5);
        tls.write_all(&authenticated_allocate([0xe9; 12], &nonce, &identity))
            .await
            .unwrap();
        let success = read_stream_frame(&mut tls).await;
        assert_eq!(
            protocol::message_class(u16::from_be_bytes([success[0], success[1]])),
            MessageClass::SuccessResponse
        );

        let buckets = stats.buckets(Transport::Tcp);
        assert_eq!(buckets.ignored, 1);
        assert_eq!(buckets.ok, 2);
        let _ = tls.shutdown().await;
        server.abort();
        let _ = server.await;
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(feature = "dtls")]
    #[tokio::test]
    async fn no_stun_ignores_binding_over_dtls_but_keeps_cookieless_turn_500() {
        let (dir, loaded) = ecdsa_test_material("no-stun-dtls", true);
        let context = Arc::new(ServerContext {
            no_stun: true,
            ..with_auth(long_term_auth(false))
        });
        let (local, stats, server) =
            start_turn_dtls_server_for_test(loaded, context, test_turn()).await;
        let (client, _client_address) = connect_dtls_stun_client(local).await;
        let mut buffer = [0_u8; 2048];

        // Cookieless Binding request: silent (no 500).
        let cookie = [0x11, 0x22, 0x33, 0x44];
        client
            .send(&classic_binding_request(cookie, [0x61; 12]))
            .await
            .expect("DTLS send cookieless Binding");
        assert!(
            tokio::time::timeout(Duration::from_millis(250), client.recv(&mut buffer))
                .await
                .is_err(),
            "cookieless Binding must not get a 500 under --no-stun"
        );

        // Cookieless TURN Allocate still gets the RFC 8489 §11 500.
        let allocate_type = protocol::message_type(turn::ALLOCATE_METHOD, MessageClass::Request);
        let allocate = classic_frame(allocate_type, cookie, [0x62; 12], &[]);
        client
            .send(&allocate)
            .await
            .expect("DTLS send cookieless Allocate");
        let length = tokio::time::timeout(Duration::from_secs(5), client.recv(&mut buffer))
            .await
            .expect("timed out waiting for 500")
            .expect("DTLS recv");
        let response = buffer[..length].to_vec();
        assert_eq!(response.len(), 40);
        assert_eq!(&response[8..20], &[0x62; 12]);
        assert_eq!(error_attribute_types(&response).0, 500);
        assert_eq!(
            u16::from_be_bytes([response[0], response[1]]),
            protocol::message_type(turn::ALLOCATE_METHOD, MessageClass::ErrorResponse)
        );

        // Modern Binding request: silent too, and the connection survives.
        client
            .send(&binding_request([0x63; 12]))
            .await
            .expect("DTLS send Binding");
        assert!(
            tokio::time::timeout(Duration::from_millis(250), client.recv(&mut buffer))
                .await
                .is_err(),
            "Binding must get no response under --no-stun"
        );

        // A modern TURN Allocate still reaches the auth path → 401; signed → 200.
        let challenge = dtls_exchange(&client, &allocate_request([0x64; 12])).await;
        let (code, _) = error_attribute_types(&challenge);
        assert_eq!(code, 401);
        let nonce = nonce_of(&challenge);
        let identity = long_term_identity("user", "pass", auth::KeyAlgorithm::Md5);
        let success = dtls_exchange(
            &client,
            &authenticated_allocate([0x65; 12], &nonce, &identity),
        )
        .await;
        assert_eq!(
            protocol::message_class(u16::from_be_bytes([success[0], success[1]])),
            MessageClass::SuccessResponse
        );

        let buckets = stats.buckets(Transport::Udp);
        assert_eq!(buckets.ignored, 2, "both Binding requests are ignored");
        assert_eq!(
            buckets.ok, 3,
            "cookieless 500 + Allocate 401 + Allocate 200"
        );
        assert_eq!(buckets.error, 0);
        assert_eq!(stats.counters(), (5, 3, 0));

        let _ = client.close().await;
        server.abort();
        let _ = server.await;
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(feature = "tls")]
    #[tokio::test]
    async fn no_udp_runs_with_only_a_secure_listener_and_leaves_plain_sockets_free() {
        let (dir, _loaded) = ecdsa_test_material("no-udp-secure-only", false);
        let cert = dir.join("cert.pem");
        let key = dir.join("key.pem");
        let Some(plain_address) = free_dual_port_addr().await else {
            return;
        };
        let Some(tls_port) = free_tcp_port_excluding(plain_address.port()) else {
            return;
        };
        let tls_address: SocketAddr = SocketAddr::from(([127, 0, 0, 1], tls_port));
        let args = Args {
            listen: vec![plain_address],
            no_udp: true,
            turn: true,
            realm: Some("example.org".into()),
            auth_secret: Some("secret".into()),
            auth_user: Some("user".into()),
            auth_pass: Some("pass".into()),
            turn_tls_listen: vec![tls_address],
            tls_cert: Some(cert),
            tls_key: Some(key),
            ..Args::default()
        };
        let task = tokio::spawn(run(args, Vec::new()));

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let mut tls = loop {
            match tls_connect(tls_address, &[b"stun.turn"]).await {
                Ok(tls) => break tls,
                Err(_) if tokio::time::Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                Err(error) => panic!("TURN TLS listener never came up: {error}"),
            }
        };
        tls.write_all(&binding_request([0xab; 12])).await.unwrap();
        let challenge = read_stream_frame(&mut tls).await;
        assert_eq!(error_attribute_types(&challenge).0, 401);

        // Neither plain UDP nor plain TCP was bound on the --listen address.
        let udp_probe = std::net::UdpSocket::bind(plain_address)
            .expect("plain UDP must stay unbound with --no-udp");
        drop(udp_probe);
        let tcp_probe = std::net::TcpListener::bind(plain_address)
            .expect("plain TCP must stay unbound without --tcp");

        task.abort();
        let _ = task.await;
        drop(tcp_probe);
        let _ = tls.shutdown().await;
        let _ = std::fs::remove_dir_all(dir);
    }
}
#[cfg(test)]
mod cluster_config_tests {
    use super::*;

    fn base() -> Args {
        Args {
            turn: true,
            listen: vec!["127.0.0.1:3478".parse().unwrap()],
            cluster_listen: Some("127.0.0.1:34970".parse().unwrap()),
            cluster_peer: vec!["a@127.0.0.1:34970".to_string()],
            cluster_instance_id: Some("a".to_string()),
            ..Args::default()
        }
    }

    #[test]
    fn cluster_requires_one_listen_port_and_disjoint_tcp_ranges() {
        let config = build_cluster(&base()).expect("valid").expect("enabled");
        assert_eq!(config.listen_port, 3478);
        assert_eq!(config.tls_port, None);
        assert_eq!(config.tcp_relay_ports, None);

        // Two --listen addresses with different ports would hash one client to
        // two owners: refused with an actionable message.
        let mut args = base();
        args.listen.push("127.0.0.2:3479".parse().unwrap());
        let error = build_cluster(&args).expect_err("port mismatch");
        assert!(error.contains("one --listen"), "{error}");

        // RFC 6062 in a cluster needs its own explicit TCP range.
        let mut args = base();
        args.turn_tcp_relay = true;
        let error = build_cluster(&args).expect_err("missing tcp range");
        assert!(error.contains("--tcp-relay-ports"), "{error}");

        // ... which must not overlap the UDP relay range.
        let mut args = base();
        args.turn_tcp_relay = true;
        args.relay_ports = Some("50000-50100".to_string());
        args.tcp_relay_ports = Some("50050-50150".to_string());
        let error = build_cluster(&args).expect_err("overlap");
        assert!(error.contains("overlaps"), "{error}");

        let mut args = base();
        args.turn_tcp_relay = true;
        args.relay_ports = Some("50000-50099".to_string());
        args.tcp_relay_ports = Some("50100-50199".to_string());
        let config = build_cluster(&args).expect("valid").expect("enabled");
        assert_eq!(config.tcp_relay_ports, Some((50100, 50199)));
    }

    fn federation_base() -> Args {
        Args {
            turn: true,
            listen: vec!["127.0.0.1:3478".parse().unwrap()],
            cluster_listen: Some("127.0.0.1:34970".parse().unwrap()),
            cluster_peer: vec![
                "a@127.0.0.1:34970".to_string(),
                "b@127.0.0.2:34970".to_string(),
            ],
            cluster_instance_id: Some("a".to_string()),
            cluster_secret: Some("federation-secret".to_string()),
            alt_peer: Some("b".to_string()),
            alt_port: Some(3479),
            ..Args::default()
        }
    }

    #[test]
    fn federation_config_requires_alt_port_peer_and_secret() {
        let config = build_cluster(&federation_base())
            .expect("valid federation")
            .expect("enabled");
        assert_eq!(config.alt_peer.as_deref(), Some("b"));
        assert_eq!(config.alt_port, Some(3479));
        assert_eq!(config.listen_ipv4, Ipv4Addr::new(127, 0, 0, 1));
        assert_eq!(config.alt_other_ipv4, Ipv4Addr::new(127, 0, 0, 2));
        assert_eq!(
            config.federation_socket(),
            Some("127.0.0.1:3479".parse().unwrap())
        );

        let mut args = federation_base();
        args.alt_port = None;
        let error = build_cluster(&args).expect_err("alt-port required");
        assert!(error.contains("--alt-port"), "{error}");

        let mut args = federation_base();
        args.alt_peer = Some("a".to_string());
        let error = build_cluster(&args).expect_err("self target");
        assert!(error.contains("points at this instance"), "{error}");

        let mut args = federation_base();
        args.alt_peer = Some("c".to_string());
        let error = build_cluster(&args).expect_err("unknown target");
        assert!(error.contains("not in --cluster-peer"), "{error}");

        let mut args = federation_base();
        args.cluster_secret = None;
        let error = build_cluster(&args).expect_err("secret required");
        assert!(error.contains("--cluster-secret"), "{error}");

        let mut args = federation_base();
        args.cluster_secret = Some(String::new());
        let error = build_cluster(&args).expect_err("empty secret refused");
        assert!(error.contains("--cluster-secret"), "{error}");

        let mut args = federation_base();
        args.alt_port = Some(3478);
        let error = build_cluster(&args).expect_err("same as listen port");
        assert!(error.contains("must differ"), "{error}");

        let mut args = federation_base();
        args.alt_port = Some(34970);
        let error = build_cluster(&args).expect_err("same as cluster port");
        assert!(error.contains("--cluster-listen"), "{error}");

        let mut args = federation_base();
        args.listen = vec!["0.0.0.0:3478".parse().unwrap()];
        let error = build_cluster(&args).expect_err("wildcard listen");
        assert!(error.contains("concrete IPv4 --listen"), "{error}");
        assert!(error.contains("exactly one"), "{error}");
    }

    #[test]
    fn federation_picks_the_only_concrete_ipv4_and_rejects_ambiguous_primaries() {
        // A wildcard listed first must not mask a later concrete IPv4.
        let mut args = federation_base();
        args.listen = vec![
            "0.0.0.0:3478".parse().unwrap(),
            "127.0.0.1:3478".parse().unwrap(),
        ];
        let config = build_cluster(&args)
            .expect("wildcard + one concrete IPv4 is valid")
            .expect("enabled");
        assert_eq!(config.listen_ipv4, Ipv4Addr::new(127, 0, 0, 1));

        // Two concrete IPv4 addresses make the federated primary ambiguous.
        let mut args = federation_base();
        args.listen = vec![
            "127.0.0.1:3478".parse().unwrap(),
            "127.0.0.2:3478".parse().unwrap(),
        ];
        let error = build_cluster(&args).expect_err("multiple concrete IPv4");
        assert!(error.contains("exactly one concrete IPv4"), "{error}");
        assert!(error.contains("found 2"), "{error}");

        // Non-federation cluster multi-listen behavior is unchanged.
        let mut args = base();
        args.listen = vec![
            "0.0.0.0:3478".parse().unwrap(),
            "127.0.0.1:3478".parse().unwrap(),
        ];
        let config = build_cluster(&args)
            .expect("non-federation multi-listen")
            .expect("enabled");
        assert_eq!(config.listen_ipv4, Ipv4Addr::UNSPECIFIED);
    }

    #[test]
    fn cluster_rfc5780_forms_are_mutually_exclusive() {
        let mut args = federation_base();
        args.alt_peer = None;
        args.alt_port = None;
        args.alt_listen = Some("127.0.0.2:3478".parse().unwrap());
        let error = build_cluster(&args).expect_err("alt-listen in cluster");
        assert!(
            error.contains("cannot be used with --cluster-listen"),
            "{error}"
        );

        let mut args = federation_base();
        args.alt_peer = None;
        let error = build_cluster(&args).expect_err("standalone alt-port in cluster");
        assert!(error.contains("needs --alt-peer"), "{error}");

        let mut args = federation_base();
        args.alt_listen = Some("127.0.0.2:3478".parse().unwrap());
        let error = build_cluster(&args).expect_err("alt-peer + alt-listen");
        assert!(
            error.contains("cannot be combined with --alt-listen"),
            "{error}"
        );

        let mut args = federation_base();
        args.cluster_listen = None;
        let error = build_cluster(&args).expect_err("alt-peer without cluster");
        assert!(error.contains("need --cluster-listen"), "{error}");
    }

    #[test]
    fn resolve_listen_keeps_single_instance_alt_forms_and_rejects_cluster_combinations() {
        // Single instance --alt-listen still works exactly as before.
        let args = Args {
            listen: vec!["203.0.113.5:3478".parse().unwrap()],
            alt_listen: Some("203.0.113.50:3478".parse().unwrap()),
            alt_port: Some(3479),
            ..Args::default()
        };
        let (_, plan) = resolve_listen(&args).unwrap();
        assert_eq!(plan.expect("single-instance plan").other_port, 3479);

        // --alt-peer is not a local four-socket plan: resolve_listen returns no plan.
        let args = Args {
            listen: vec!["127.0.0.1:3478".parse().unwrap()],
            cluster_listen: Some("127.0.0.1:34970".parse().unwrap()),
            alt_peer: Some("b".to_string()),
            alt_port: Some(3479),
            ..Args::default()
        };
        let (_, plan) = resolve_listen(&args).unwrap();
        assert!(plan.is_none());

        // Cluster + local second IP is refused with an actionable pointer.
        let args = Args {
            listen: vec!["127.0.0.1:3478".parse().unwrap()],
            cluster_listen: Some("127.0.0.1:34970".parse().unwrap()),
            alt_listen: Some("127.0.0.2:3478".parse().unwrap()),
            ..Args::default()
        };
        let error = resolve_listen(&args).unwrap_err();
        assert!(error.contains("--alt-peer"), "{error}");

        let args = Args {
            listen: vec!["127.0.0.1:3478".parse().unwrap()],
            cluster_listen: Some("127.0.0.1:34970".parse().unwrap()),
            alt_port: Some(3479),
            ..Args::default()
        };
        let error = resolve_listen(&args).unwrap_err();
        assert!(error.contains("--alt-peer"), "{error}");

        let args = Args {
            alt_port: Some(3479),
            ..Args::default()
        };
        let error = resolve_listen(&args).unwrap_err();
        assert!(error.contains("--alt-listen or --alt-peer"), "{error}");
    }
}
