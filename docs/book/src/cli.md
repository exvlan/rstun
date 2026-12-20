# 命令行（CLI）

两级命令：`rstun server [flags]` 起服务，裸 `rstun` 打印帮助。本页两个 help 片段由
`bash script/ci/check-docs.sh` 与真实二进制逐 token 比对（忽略折行），改 flag 必须同步改这里。

## `rstun --help`

<!-- check-docs: help=main -->
```console
$ rstun --help
Standalone STUN/TURN server (RFC 5389 Binding; RFC 5780 with --alt-listen; RFC 8656 relay over
UDP/TCP, turns: (TLS) and DTLS with --turn; standalone STUN over TLS/DTLS)

Usage: rstun <COMMAND>

Commands:
  server  Serve STUN Binding over UDP (and TCP with --tcp), standalone STUN over TLS/DTLS
          (--stun-tls-listen/--stun-dtls-listen); TURN relay with --turn (UDP/TCP, turns: with the
          `tls` feature, DTLS with the `dtls` feature)
  help    Print this message or the help of the given subcommand(s)

Options:
  -h, --help     Print help
  -V, --version  Print version
```

## `rstun server --help`

<!-- check-docs: help=server -->
```console
$ rstun server --help
Serve STUN Binding over UDP (and TCP with --tcp), standalone STUN over TLS/DTLS
(--stun-tls-listen/--stun-dtls-listen); TURN relay with --turn (UDP/TCP, turns: with the `tls`
feature, DTLS with the `dtls` feature)

Usage: rstun server [OPTIONS]

Options:
      --listen <ADDR>
          address to bind over UDP (and TCP with --tcp), repeatable; defaults to 0.0.0.0:3478. With
          --alt-listen the first IPv4 address here is the RFC 5780 primary; every other address (and
          all --listen-v6) only serves plain Binding

      --listen-v6 <ADDR>
          IPv6 address to bind, repeatable; bound v6-only so it can coexist with --listen. Never
          part of RFC 5780: these sockets only serve plain Binding

      --alt-listen <ADDR>
          second public IP (RFC 5780 "other address"); enables CHANGE-REQUEST, RESPONSE-ORIGIN and
          OTHER-ADDRESS. Only the IP is used: the port comes from --alt-port. Primary = the first
          IPv4 --listen address; other addresses (including --listen-v6) stay plain Binding

      --alt-port <PORT>
          RFC 5780 "other port"; defaults to the --listen port + 1 with --alt-listen. With
          --alt-peer it is mandatory and must be the same on every participating member. Used as the
          source port of a `CHANGE-REQUEST` answer and as half of `OTHER-ADDRESS`. (`RESPONSE-PORT`
          names a *destination* port and never refers to this.)

      --alt-peer <ID>
          RFC 5780 federation in a cluster: the member id whose listen IP is this instance's "other
          address". Needs --cluster-listen, an explicit --alt-port and a non-empty --cluster-secret;
          cannot be combined with --alt-listen

      --tcp
          also answer STUN Binding over TCP on every listen address

      --mapped-address
          also emit the legacy MAPPED-ADDRESS (0x0001) next to XOR-MAPPED-ADDRESS, for RFC 3489-era
          clients; off by default (response bytes stay unchanged). This only adds an attribute to a
          modern response; it does not accept RFC 3489 clients without a magic cookie (see
          --rfc3489-compat)

      --rfc3489-compat
          accept RFC 3489 classic (no magic cookie) Binding requests over plain UDP; off by default.
          Answers only MAPPED-ADDRESS, copying the request's 4-byte cookie field and 16-byte
          transaction id. Unauthenticated basic STUN only: cannot be combined with authentication,
          --turn or --alternate-server. UDP only (never TCP/TLS/DTLS)

      --allow-anonymous-stun
          allow unauthenticated Binding even with credentials/TURN (coturn's default with
          --secure-stun off); opt-in, unsigned 200. Needs --turn; TURN methods still require
          long-term credentials. Cannot combine with --no-stun or --alternate-server /
          --alternate-allow-anonymous

      --no-stun
          TURN-only: ignore STUN Binding requests (no response) on every TURN listener, including
          DTLS; TURN methods unchanged. Needs --turn and cannot combine with STUN-only
          listeners/options

      --no-udp
          do not bind plain UDP listeners (STUN/TURN UDP); TCP and explicit TLS/DTLS listeners are
          unchanged. Needs at least one other client listener; cannot combine with --rfc3489-compat
          or RFC 5780 --alt-* flags

      --no-software-attribute
          omit SOFTWARE from STUN Binding success responses (coturn --no-software-attribute); off by
          default (response bytes stay unchanged). TURN responses still carry SOFTWARE

      --check-fingerprint
          validate FINGERPRINT (RFC 5389 §15.5) when a request carries one: it must be the last
          attribute and its CRC must match. Off by default, so a request without FINGERPRINT is
          answered exactly as before

      --fingerprint-action <ACTION>
          what a FINGERPRINT with a wrong CRC gets: `answer` = 400 Bad Request (the default), `drop`
          = no response. `drop` needs --check-fingerprint

          Possible values:
          - answer: `400 Bad Request` (RFC 5389 §15.5 makes a bad fingerprint a bad message)
          - drop:   No response at all — for deployments that do not want to answer probes with a
            broken fingerprint (still counted, see `ServerStats`)
          
          [default: answer]

      --fingerprint
          append FINGERPRINT (RFC 5389 §15.5) as the last attribute of STUN Binding responses
          (success and error paths); off by default (response bytes stay unchanged). Independent of
          --check-fingerprint, which validates requests. 500 Server Error and TURN responses are not
          changed

      --alternate-server <ADDR>
          answer authenticated Binding requests with `300 Try Alternate` + ALTERNATE-SERVER (RFC
          5389 §15.6 / §15.11, RFC 8489 §14.8) after successful authentication, signed with the
          request's integrity key; repeatable, only the first address is used. Requires
          authentication (or --alternate-allow-anonymous); redirect wins over RFC 5780 and 420

      --alternate-allow-anonymous
          allow anonymous 300 Try Alternate before authentication (still needs --alternate-server).
          This keeps the pre-compliance unsigned redirect and deviates from RFC 5389 §15.6 / RFC
          8489 §14.8 (which require credentials and a signed response); off by default

      --verbose
          log every Binding request with its source and mapped address

      --rate-limit [<REQ/S>]
          per-source-IP token bucket (req/s), UDP and TCP; bare flag = 200. Sources named by --allow
          skip this bucket; off by default

      --rate-burst <N>
          burst size of the --rate-limit bucket; defaults to 2x its rate

      --rate-limit-port [<REQ/S>]
          per source IP+port token bucket (req/s); bare flag = 20

      --global-rate <REQ/S>
          server-wide token bucket (req/s): the last line before the sockets

      --max-inflight <N>
          cap on work held at once: one slot per UDP datagram (until answered) and per TCP
          connection (until closed). Over the cap, datagrams are dropped and connections refused

      --reflect-min-request <BYTES>
          refuse RESPONSE-PORT / CHANGE-REQUEST requests shorter than BYTES (default 20 = the STUN
          header; a 28-byte RFC 5780 probe must pass). Raising it trades RFC 5780 compatibility for
          a stricter floor

      --reflect-ratio <RATIO>
          refuse RESPONSE-PORT / CHANGE-REQUEST requests whose answer would exceed `max(request x
          RATIO, request + 48)` (default 2.0; the 48 bytes are the fixed XOR + MAPPED + RFC 5780
          address attributes, SOFTWARE is omitted for small probes). Enables the guard

      --allow <CIDR>
          CIDR whose sources bypass the per-source rate limits and the reflection guard, repeatable

      --deny <CIDR>
          CIDR whose sources are refused outright, repeatable; wins ties with --allow

      --auth-user <USER>
          short-term credential user name (RFC 5389 §10.1); needs --auth-pass. Short-term only
          applies without --realm: the key is the password itself

      --auth-pass <PASS>
          password of --auth-user (short-term) or of the single long-term user

      --auth-file <PATH>
          file with one `user:password` per line ('#' comments and blank lines ignored); repeatable
          users for long-term, or several short-term users

      --realm <REALM>
          long-term credential realm (RFC 5389 §10.2); turns on the 401/438 flow. Needs
          --auth-secret and at least one user

      --auth-secret <SECRET>
          secret that signs the stateless NONCE (any string; the same value on every instance makes
          nonces interchangeable). Required with --realm

      --nonce-lifetime <SECONDS>
          NONCE lifetime in seconds (default 3600); only meaningful with --realm

      --auth-require-sha256
          long-term only: refuse legacy MD5 credentials (401 unless the client uses SHA256); an
          explicit PASSWORD-ALGORITHM=MD5 is not advertised and gets 400, while explicit SHA256
          negotiation is accepted. Needs --realm

      --health-listen <ADDR>
          serve `GET /healthz` (readiness) and `GET /metrics` (Prometheus text) on this TCP address,
          e.g. 127.0.0.1:9100. Off by default: without it no HTTP listener, no extra task and no
          change to the STUN paths

      --health-max-connections <N>
          cap on concurrent connections to the ops endpoint (default 64). A connection over the cap
          gets an immediate 503 and is closed, never queued — queueing would keep the fd the flood
          is trying to exhaust. Only meaningful with --health-listen

      --drain-timeout <SECONDS>
          how long a SIGTERM may take to drain in-flight work before exiting anyway (seconds,
          default 5; 0 = stop immediately). The exit code stays 0

      --turn
          enable the TURN (RFC 8656) relay on the STUN sockets (UDP/TCP client transports;
          turns:/DTLS need the tls/dtls build features). Requires long-term credentials: --realm,
          --auth-secret and at least one user

      --relay-ports <LO-HI>
          TURN relay port range, inclusive (`LO-HI`, default 49152-65535). Choose a range outside
          `net.ipv4.ip_local_port_range`

      --max-allocations-per-user <N>
          TURN: cap on concurrent allocations per authenticated user (default 8)

      --max-allocations-per-ip <N>
          TURN: cap on concurrent allocations per client IP (default 16)

      --permission-limit <N>
          TURN: cap on permissions per allocation (default 10)

      --allocation-lifetime <SECONDS>
          TURN: allocation lifetime in seconds (default 600, max 3600). Also caps whatever LIFETIME
          a client asks for

      --turn-tls-listen <ADDR>
          TURN over TLS (`turns:`) listen address, repeatable. Needs --tls-cert, --tls-key and a
          build with the `tls` feature (cargo build --features tls,dtls); TLS and plaintext never
          share a port (no ALPN sniffing)

      --turn-dtls-listen <ADDR>
          TURN over DTLS (1.2) listen address, repeatable. Needs --tls-cert, --tls-key (ECDSA P-256
          or Ed25519: what webrtc-dtls supports) and a build with the `dtls` feature

      --stun-tls-listen <ADDR>
          Standalone STUN over TLS (STUN Binding only, no --turn or credentials needed) listen
          address, repeatable. Needs --tls-cert, --tls-key and a build with the `tls` feature (cargo
          build --features tls,dtls); advertises ALPN `stun.nat-discovery`

      --stun-dtls-listen <ADDR>
          Standalone STUN over DTLS (1.2, STUN Binding only, no --turn or credentials needed) listen
          address, repeatable. Needs --tls-cert, --tls-key (ECDSA P-256 or Ed25519) and a build with
          the `dtls` feature

      --tls-cert <PATH>
          PEM certificate chain for --turn-tls-listen / --turn-dtls-listen / --stun-tls-listen /
          --stun-dtls-listen

      --tls-key <PATH>
          PEM private key for --turn-tls-listen / --turn-dtls-listen / --stun-tls-listen /
          --stun-dtls-listen (unencrypted PKCS#8, e.g. `openssl genpkey`)

      --tls-cert-poll <SECONDS>
          Certificate rotation poll interval in seconds (default 30; 0 = no polling, SIGHUP only).
          Needs a secure listener: --turn-tls-listen / --turn-dtls-listen / --stun-tls-listen /
          --stun-dtls-listen. Windows has no SIGHUP, so 0 is refused there

      --rest-secret <SECRET>
          TURN REST API shared secret (coturn `use-auth-secret`): username = `<expiry>:<label>`,
          password = base64(HMAC-SHA1(secret, username)). Needs --realm and --auth-secret; wins over
          stored users

      --turn-bandwidth <BYTES/S>
          TURN: per-allocation bandwidth cap in bytes/second, each direction (default 1 MiB/s; 0 =
          unlimited). Over the cap packets are dropped

      --turn-tcp-relay
          TURN: also serve RFC 6062 **TCP allocations** (`REQUESTED-TRANSPORT=6`): outbound
          `Connect` + `ConnectionBind`, plus the inbound half — a peer dialling the relay address is
          accepted, checked against the permission table and announced with a `ConnectionAttempt` on
          the control connection. Off by default: without it a TCP Allocate is still `442` and the
          byte-frozen path is untouched

      --tcp-relay-ports <LO-HI>
          TURN RFC 6062 **TCP** relay port range (`LO-HI`, default: same as --relay-ports). In a
          cluster this is required and must be disjoint from --relay-ports and from the other
          members' ranges (each instance owns a segment; the TCP listener uses SO_REUSEPORT, so an
          overlap would let two instances accept the same peer)

      --cluster-listen <ADDR>
          multi-instance TURN: bind the internal control/data channel here (TCP, plus UDP on the
          same port). Every instance must agree on the member list. Needs --turn; without it nothing
          changes

      --cluster-peer <ID@ADDR>
          multi-instance TURN member, repeatable: `id@addr` naming that instance's --cluster-listen
          address. List the whole cluster on every instance

      --cluster-secret <SECRET>
          multi-instance TURN: HMAC-SHA256 secret shared by every member. Required when
          --cluster-listen / --cluster-peer use a public address

      --cluster-instance-id <ID>
          multi-instance TURN: this instance's id (default: the --cluster-listen address). Must
          match the id other members list for it

  -h, --help
          Print help (see a summary with '-h')
```

- 裸 `rstun`（无子命令）**打印帮助并以退出码 2 结束**：不给参数属于用法错误，
  不能悄悄起一个 `0.0.0.0:3478` 通配监听。
- `rstun --version` 打印 `rstun <version>`（版本串规则见 [README · 构建与运行](https://github.com/exvlan/rstun/blob/main/README.md#构建与运行) 与 `RSTUN_BUILD_VERSION`）。
  `--version` 只在**二进制级**：`rstun server --version` 会报错（子命令不自带版本号，
  避免出现两个版本串；CI 与镜像自检一律用 `rstun --version`）。
- 新开关列表：`--fingerprint`（`decide_guarded` 决策路径响应末位追加 `FINGERPRINT`，含
  Binding 200/300/400/401/420/438 与反射 400，以及不支持方法时该 method 自己的 400；`500` 固定
  40 字节不追加，TURN 响应不变）与 `--no-software-attribute`（省略 STUN Binding 成功响应的
  `SOFTWARE`，TURN 成功响应仍带）；两者默认关闭，响应字节与旧版逐字节一致。
  `--fingerprint` 的反射防护估算包含 +8 字节（见[抗滥用](rate-limit.md)）。
- **RFC 3489 经典客户端兼容** `--rfc3489-compat`（默认关闭；env `RSTUN_RFC3489_COMPAT`）：
  开启后仅在**普通明文 UDP 监听**上接受无 magic cookie 的结构合法 RFC 3489 Binding 请求，
  经典成功响应把请求 `bytes[4..8]` 原样复制到响应同位置并回显 `bytes[8..20]`，且**只带
  `MAPPED-ADDRESS`**（不输出 `XOR-MAPPED-ADDRESS`/`SOFTWARE`/`FINGERPRINT`/RFC 5780 属性，
  `--mapped-address`/`--fingerprint`/`--no-software-attribute` 只作用于现代路径）。经典未知必需
  属性回经典 `420` + `UNKNOWN-ATTRIBUTES`，非 Binding 回经典 `<method> Error Response 400`，
  indication/response 静默丢弃。它只提供**未认证基础 STUN**：与任何鉴权配置、`--turn` 或
  `--alternate-server`（含 `--alternate-allow-anonymous`）组合会**启动失败**；TCP/TLS/DTLS 上
  无 cookie 请求不按 RFC 3489 处理（见[协议行为](protocol.md)）。`--mapped-address` 本身只是让
  现代响应多带旧属性，**不接受** RFC 3489 客户端。
- 新开关同样可用环境变量配置：`--alternate-allow-anonymous` ⇔
  `RSTUN_ALTERNATE_ALLOW_ANONYMOUS`、`--fingerprint` ⇔ `RSTUN_FINGERPRINT`、
  `--no-software-attribute` ⇔ `RSTUN_NO_SOFTWARE_ATTRIBUTE`、
  `--rfc3489-compat` ⇔ `RSTUN_RFC3489_COMPAT`。`--alternate-server` 默认严格模式
  要求已配置任一鉴权方式（长期 `--realm` + `--auth-secret` + 用户，或短期
  `--auth-user`/`--auth-pass`），匿名回退需显式 `--alternate-allow-anonymous`
  （见 [协议行为](protocol.md) 与 [鉴权](auth.md)）。
- **运维模式开关**（三者默认关闭，开启时启动日志各有明确 info 行；环境变量
  `RSTUN_ALLOW_ANONYMOUS_STUN` / `RSTUN_NO_STUN` / `RSTUN_NO_UDP`，遵循既有
  `1/true/yes/on`、空值视为未设置、CLI 优先规则；全部互斥/依赖校验先于任何绑定）：
  - `--allow-anonymous-stun`：配了凭据/`--turn` 时仍把全部传输上的 STUN Binding 当匿名请求处理
    （直接 200 未签名，不查凭据、不计 auth 计数，带伪造/错误凭据属性也按匿名，不返回 401/438）；
    TURN 方法（Allocate/Refresh/CreatePermission/ChannelBind/Connect/ConnectionBind）与
    ChannelData 仍强制长期凭据。要求 `--turn`；拒绝与 `--no-stun`、`--alternate-server` /
    `--alternate-allow-anonymous` 共存。反射防护按实际匿名成功响应估算（不按不会发出的 401）。
  - `--no-stun`：TURN-only。所有入口（明文 UDP/TCP、TURN TLS/DTLS）上的现代 Binding 请求无响应
    并计 `ignored`；TURN DTLS 上无 cookie Binding 不再回 500（无 cookie TURN 方法仍按 RFC 8489
    §11 回 500）；stream 连接保持打开，后续 TURN 帧照常处理。要求 `--turn`；拒绝
    `--allow-anonymous-stun`、`--rfc3489-compat`、`--stun-tls-listen`、`--stun-dtls-listen`、
    `--alternate-server`/`--alternate-allow-anonymous`、RFC 5780 `--alt-listen`/`--alt-peer`/
    `--alt-port` 以及 STUN-only 响应/反射选项（`--mapped-address`、`--no-software-attribute`、
    `--check-fingerprint`、`--fingerprint`、`--reflect-min-request`、`--reflect-ratio`）。
    允许 `--tcp`、TURN TLS/DTLS 监听、TURN 配额/REST/集群、限速/在途/`--allow`/`--deny`。
  - `--no-udp`：不绑定普通明文 UDP 监听（`--listen`/`--listen-v6` 的 UDP 侧与默认
    `0.0.0.0:3478` 的 UDP）；TURN 中继内部 UDP socket 与显式 `--turn-dtls-listen` /
    `--stun-dtls-listen` 的 DTLS 监听不受影响。必须至少保留一个其他客户端入口（`--tcp` 或任一
    TURN/STUN TLS/DTLS 监听）；拒绝 `--rfc3489-compat` 与 RFC 5780 `--alt-listen`/`--alt-peer`/
    `--alt-port`。`/healthz` 的 listener 计数与 `/metrics` 只反映实际启动的监听。
  - coturn 对照：rstun 默认“配了凭据即保护 Binding”等价 coturn 常开 `--secure-stun`，匿名形态用
    `--allow-anonymous-stun`（opt-in）显式选择；`--no-stun` 与 `--no-udp` 语义与 coturn 同名开关
    一致。coturn 的 `--no-tcp` / `--no-tls` / `--no-dtls` 在 rstun 对应“不传 opt-in 监听 flag”，
    `--stun-only` 对应“不传 `--turn`”，因此 rstun 不设这些 no-op flag。
- **独立 STUN over TLS/DTLS**：`--stun-tls-listen <ADDR>`（可重复）与
  `--stun-dtls-listen <ADDR>`（可重复）分别启动 STUN-over-TLS（TCP 流分帧）与
  STUN-over-DTLS（1.2，一 datagram 一条消息）监听；**不需要 `--turn`，也不需要配置鉴权**
  （匿名 Binding 可用，配置了凭据时走同一鉴权/401/438/bid-down 路径）。二者分别需要 `tls` /
  `dtls` 构建 feature，lean 构建给出任一 flag 会拒绝启动并提示 `` `tls` ``/`` `dtls` `` feature 与
  `--features tls,dtls`；DTLS 材料规则只在本次启动配置了任一 DTLS 监听时应用
  （TLS-only 仍接受 RSA）。环境变量映射：`RSTUN_STUN_TLS_LISTEN` / `RSTUN_STUN_DTLS_LISTEN`
  （逗号分隔、命令行优先、空值视为未设置、非法值启动失败）。
  四类安全监听（`--turn-tls-listen` / `--turn-dtls-listen` / `--stun-tls-listen` /
  `--stun-dtls-listen`）共享 `--tls-cert` + `--tls-key` 成对材料与
  `--tls-cert-poll`（无任一安全监听时给这些 flag 仍启动失败；`SIGHUP` + 轮询热加载对新监听同样生效，
  新连接用新材料、已建立会话保持旧材料）。TLS 监听按 RFC 7443 通告 ALPN：独立 STUN TLS 为
  `stun.nat-discovery`，TURN TLS 为 `stun.turn`；客户端不提供 ALPN 时仍兼容握手，仅提供不匹配 ALPN
  则握手失败。DTLS 监听（独立 STUN 与 TURN）因 `webrtc-dtls 0.12` 不支持 ALPN 扩展协商而保持
  专用端口、不协商 ALPN（见 [TURN](turn.md) 与 [FAQ](faq.md)）。
  `--stun-tls-listen` / `--stun-dtls-listen` 不参与 TURN 集群端口集合/ownership 校验。
- **鉴权属性长度边界**：`--realm` 必须非空且少于 128 字符；`--auth-user` / `--auth-file` 的
  用户名必须少于 509 UTF-8 字节（违反启动失败，不静默截断）；运行期认证属性值超限/非 UTF-8 按
  值错误 `401`（见[鉴权](auth.md)）。
- **DTLS 无 cookie 请求**（RFC 8489 §11）：独立 STUN DTLS 与 TURN DTLS 在已建立会话内收到无
  magic cookie 的结构合法 STUN **请求**回标准 `500 Server Error`（带 magic cookie 与请求后
  12 字节 transaction id、method 取自请求），无 cookie indication 静默丢弃；`--rfc3489-compat`
  绝不作用于 DTLS（见[协议行为](protocol.md)）。
