# 设计：独立 STUN over TLS/DTLS listener 与 ALPN

## 1. 范围与默认兼容

- 新增显式 flags，默认（无新 flag）禁用：无新监听、无任务、无指标、无 env 生效；既有默认
  UDP/TCP STUN、`--turn` TURN UDP/TCP/`turns:`/DTLS、P1/P2/RFC8489 语义与测试保持。
- 新 flags 仅在对应 feature 下可运行，但 flag 定义始终出现在 `--help`（与现有 TURN TLS/DTLS
  flags 一致；lean 构建拒绝启动并说明 feature 名）。
- 不复用 TURN 的 `stats.turn()` gating：当前 `serve_turn_tls`/`serve_turn_dtls` 在
  `stats.turn()==None` 时直接返回；独立 STUN 监听必须有独立入口/循环，不能依赖 `--turn`。

## 2. CLI / 校验 / env

### 2.1 新 flags

`Args` 增加：

- `--stun-tls-listen <ADDR>` → `stun_tls_listen: Vec<SocketAddr>`（重复）
- `--stun-dtls-listen <ADDR>` → `stun_dtls_listen: Vec<SocketAddr>`（重复）

帮助文案明确：独立 STUN over TLS/DTLS（无需 `--turn`/鉴权）、需要 `--tls-cert`/`--tls-key`、
需要 `tls`/`dtls` feature；TLS 默认 ALPN `stun.nat-discovery`（DTLS 不协商 ALPN 的说明放文档）。

### 2.2 校验拆分（`build_turn` + 新共享校验）

当前 `build_turn` 同时校验 TURN flags、TLS 材料 flags 与 `--turn` 依赖。拆分：

- `build_turn` 的 `any_turn_flag` 保留 TURN 专属 flags（含 `--turn-tls-listen`、
  `--turn-dtls-listen`）与 `--turn` 必需/长期凭据校验；**不再**把 `--tls-cert`/`--tls-key`/
  `--tls-cert-poll` 当作“需要 `--turn`”，避免独立 STUN 监听被拒。
- 新共享校验函数（如 `validate_secure_listeners(args) -> Result<SecureScopes, String>`）：
  - 计算 `has_turn_secure = turn_tls/turn_dtls 非空`、`has_stun_secure = stun_tls/stun_dtls 非空`、
    `has_secure = 任一`。
  - feature gate：`#[cfg(not(feature="tls"))]` 任一 TLS/STUN TLS/材料/poll 使用 → 错误列出
    `tls` feature；`#[cfg(not(feature="dtls"))]` 任一 DTLS（turn 或 stun）使用 → 错误列出
    `dtls` feature；错误文案包含 `--features tls,dtls`。测试在 lean CI 覆盖 `--stun-tls-listen`
    与 `--stun-dtls-listen` 负例。
  - 任一安全监听存在 → 必须 cert+key 配对（缺一/全缺给出含相关 flag 的明确错误）；任何
    cert/key 存在但 `!has_secure` → 报错需四类监听之一。
  - `--tls-cert-poll` 属 secure-material 组：任何安全监听存在时可使用；无任何安全监听时给
    error（文案列四类监听）；间隔/Windows `0` 拒绝规则不变（`cert_poll_interval` 的
    `has_secure_listener` 传 `has_secure`）。
  - `--turn-tls-listen`/`--turn-dtls-listen` 仍只在 `--turn` 下合法（由 `any_turn_flag`）；
    `--stun-*` 监听卡不进入 TURN `any_turn_flag`，无 `--turn` 也可用。
  - 注意旧测试断言错误文案：更新到新文案并保持 Lean/TLS/DTLS feature 测试覆盖。
- `Args` 仍 `Default`；`build_turn` 测试需补 `stun_*` 不影响 turn 判断、`stun_*` 无 `--turn`
  可过校验的用例（通过共享校验/配置构造，不仅字符串断言）。
- `ops.rs`：`ENV_FLAGS` 增加 `("stun_tls_listen", EnvKind::List)`、
  `("stun_dtls_listen", EnvKind::List)`，`overlay` 解构/赋值加入对应字段，并加 env 映射、
  CLI 优先、空值/非法值测试。

### 2.3 启动顺序与安全材料

- `load_secure_material` 的 `needs_dtls` 改为 `!args.turn_dtls_listen.is_empty() ||
  !args.stun_dtls_listen.is_empty()`；TLS-only 且无任何 DTLS 监听仍接受 RSA。
- `run` 中 `secure` 构造条件从“仅 turn TLS/DTLS 非空”改为 `has_secure`；`cert_poll_interval`
  与 reloader 启动条件同步使用 `has_secure`。
- 材料加载/校验在绑定任何监听前完成（保持“坏材料/坏路径不降级明文”）；启动日志新增
  STUN TLS/DTLS listener 信息（含 ALPN 标识），保留既有 TURN 日志。

## 3. 共享材料与 ALPN

### 3.1 SharedMaterial 角色配置

RFC 7443 / IANA ALPN 标识：
- `stun.turn`：TURN usage over (D)TLS。
- `stun.nat-discovery`：STUN NAT discovery usage over (D)TLS。

当前 `SharedMaterial { tls: Arc<ServerConfig>, dtls: Option<Config> }` 只一份 TLS 配置。改为：

```
struct SharedMaterial {
    tls_turn: Arc<rustls::ServerConfig>, // alpn_protocols = [b"stun.turn"]
    tls_stun: Arc<rustls::ServerConfig>, // alpn_protocols = [b"stun.nat-discovery"]
    #[cfg(feature = "dtls")]
    dtls: Option<webrtc_dtls::config::Config>, // webrtc-dtls 0.12 无 ALPN API，不配置
}
```

- `load_secure_material` 用同一 cert/key 构建两份 `ServerConfig`（`with_single_cert` 后分别设置
  `alpn_protocols`）；两份配置与 DTLS 配置整体放入同一个 `Arc<SharedMaterial>`，一次 swap；
  热加载失败仍保留旧整体材料。
- rustls 行为（已核对源码）：server 配置非空 `alpn_protocols` 时：
  - 客户端提供 ALPN 列表且包含匹配协议 → 选中该协议；
  - 客户端未提供 ALPN 扩展 → 不协商（`None`），握手继续（兼容 openssl/旧客户端）；
  - 客户端提供列表但不含匹配 → 握手失败 `NoApplicationProtocol`（不会误选）。
- TURN TLS listener 改用 `current_material(&slot).tls_turn`；独立 STUN TLS listener 使用
  `tls_stun`。DTLS 配置不变（webrtc-dtls 无 ALPN 字段，已核对 0.12 源码；不新增依赖）。
- 需要更新所有直接读 `SharedMaterial.tls` 的地方（`serve_turn_tls`、测试断言等），旧测试
  无 ALPN 客户端仍成功；新增测试验证 ALPN 选择/拒绝/无 ALPN 兼容。
- 证书 reloader/metrics 共享 `MaterialSlot`：STUN 与 TURN TLS/DTLS 同时生效。

### 3.2 观测指标作用域

现有 `SecureStats` 挂 `rstun_turn_tls_reload_total{result=ok|failed}` 与
`rstun_turn_tls_cert_expires_seconds`（仅 secure slot 存在时输出）。为独立 STUN 安全监听增加：

- `rstun_stun_tls_reload_total{result=ok|failed}`（counter）
- `rstun_stun_tls_cert_expires_seconds`（gauge，同 notAfter 计算，负=过期、-1=不可读）

两族共享同一 `SecureStats` 计数/到期值（一次 reload/到期值同步可见）：

- `SecureStats` 或 `ServerStats` 记录作用域（`turn_scope` / `stun_scope`，启动时设置）；
  `ops.rs` 仅当对应作用域为 true 输出对应族；两者都配置时两族都输出同样计数。
- TURN 安全监听（任一 `--turn-tls-listen`/`--turn-dtls-listen`）→ `rstun_turn_tls_*`；
  STUN 安全监听（任一 `--stun-tls-listen`/`--stun-dtls-listen`）→ `rstun_stun_tls_*`。
- 既有默认无 secure 监听时不输出任何证书指标；退出日志仍打印同一组 counts（可保留单行
  `certificate counters`）。更新 `ops.rs` 测试、README 指标表、`docs/book/src/turn.md`、
  `docs/book/src/protocol.md` 与 ops spec；不新增握手失败指标（保持标签固定；TURN 握手失败仍
  只进 turn 退出日志，STUN TLS/DTLS 握手失败仅 debug 日志）。

## 4. 监听入口与连接循环

### 4.1 独立 STUN TLS 监听

- 启动：`#[cfg(feature="tls")]` 当 `args.stun_tls_listen` 非空时，逐一 `tcp_listener(addr)`
  绑定（绑定失败启动失败，不启动半套监听）；spawn listener task 进入 health/listeners 计数；
  日志 `rstun: STUN TLS listener ready` / stopped（含 local）。
- `serve_stun_tls(listener, material, context, software, stats)`：
  - 不检查 `stats.turn()`；接受连接 → `context.acquire_inflight()`（超限 drop，计入
    `Transport::Tcp` dropped）→ 用 `current_material(&slot).tls_stun` 构建 `TlsAcceptor`
    → per-connection `SECURE_HANDSHAKE_TIMEOUT` 5s，`in_flight = stats.enter()`；握手成功调用
    STUN-only stream loop，失败/超时 debug 日志（不调用 turn failure counter，因为可能无 Turn）；
  - TLS 流循环复用/抽取现有 `serve_tcp_connection` 的无 TURN 分支为泛型
    `serve_stun_stream<S: AsyncRead+AsyncWrite>(stream, peer, local, context, software, stats,
    permit)`：按 RFC 5389/8489 4-byte 前缀 + header 长度分帧、`read_exact_with_timeout`、
    `stats.count_received/answered/error/ignored/dropped(Transport::Tcp)`、每帧
    `context.check_rates(peer)`（拒绝关连接）、`decide_guarded(..., Transport::Tcp, ...)`、
    `Decision::Respond` 队列/顺序写回（保持现有 500 编码失败路径与 RespondFrom 兜底）、
    `Ignore`/malformed 关闭连接；不得进入 TURN ChannelData/ConnectionBind 解析（starts fixed
    STUN header; TURN methods naturally 400）。抽离后 plain TCP (`--turn` 关闭) 走同一 helper，
    保持现有行为/测试逐字节不变；有 `--turn` 的 plain TCP 仍走 `serve_tcp_turn`。
  - 连接 drain：订阅 drain、停止读新帧、连接结束时释放 permit/in_flight（沿用现有模式）。

### 4.2 独立 STUN DTLS 监听

- 启动：`#[cfg(feature="dtls")]` 当 `args.stun_dtls_listen` 非空时，复用现有
  `webrtc_util::conn::conn_udp_listener::ListenConfig` + 握手记录 accept filter（非 handshake
  记录不分配 session），逐个 bind；失败启动失败；spawn listener task；日志 STUN DTLS ready/stopped。
- `serve_stun_dtls(listener, material, context, software, stats)`：
  - 不要求 `stats.turn()`；accept → `context.acquire_inflight()`（超限 `conn.close()` 计数
    `Transport::Udp` dropped）→ 取 `current_material(&slot).dtls` clone（缺失错误关闭）→
    5s 握手 `DTLSConn::new` → `serve_stun_dtls_connection`；失败/超时 debug 日志。
- `serve_stun_dtls_connection(conn, peer, local, context, software, stats, permit)`：
  - 读 datagram（缓冲 `UDP_RECV_BUFFER`），drain 退出、EOF/错误关闭；
  - 每 datagram `context.check_rates(peer)` 拒绝则 `count_dropped(Udp)` 继续；
    `stats.count_received(Udp)`；
  - 无 TURN dispatcher：直接 `decide_guarded(datagram, peer, local, Transport::Udp, &context,
    &software, &stats)`（复用既有 TURN DTLS Binding 回退路径语义；文档写明 RFC 5780 UDP-only
    属性不在独立 DTLS 监听扩展，`PADDING` 等通用规则不变）；
  - `Decision::Respond` → `response_is_encodable` 检查后 `conn.send(&bytes)`（失败计数/日志），
    记录 answered/dropped；`RespondFrom` 仅按现有 DTLS 回退在连接上发送/或忽略 UDP 路由（与现有
    `serve_turn_dtls_connection` 一致；不向 `context.udp` socket 发送）；`Ignore` 计数；
    `Bind/BoundRemote` 记 error 日志（不应出现）；解析错误 debug 计数；
  - 退出时 `conn.close()`、释放 permit。

### 4.3 既有 TURN 安全监听

- `serve_turn_tls` 改用 `tls_turn` 配置（ALPN `stun.turn`），日志/指标保持；`serve_turn_dtls`
  不变（无 ALPN 能力）；`--turn` 启动校验/长期凭据要求不变；现有 Binding over TLS/DTLS 测试
  保持通过且 TURN TLS 客户端无 ALPN 仍握手成功。
- `load_secure_material` 两份 TLS `ServerConfig` 的构造失败信息沿用现有文案并指出 cert/key；
  热加载 `needs_dtls` 由任一 DTLS 监听（turn 或 stun）决定。

## 5. 安全/边界

- TLS/DTLS 监听都必须证书材料有效；无证书/坏材料/半对 → 启动失败（绝不降级明文）。
- 独立 STUN TLS 仅支持 TLS-over-TCP 流分帧；DTLS 仅 DTLS 1.2 datagram；均不嗅探明文/同端口复用。
- TURN 集群 ownership/HELLO 端口集合不包含独立 STUN 监听（`--stun-*` 不加入 `turn::Config`
  tls_listen/dtls_listen / `cluster::Config`）；`--cluster-*` 可与独立 STUN 监听共存但不把它们
  纳入 TURN 集群端口校验/归属，文档写明。`--alt-port` 冲突校验无需把 STUN 安全监听纳入
  RFC 5780 plan；若端口与现有监听冲突由 bind 失败启动失败。
- ALPN 只用于 TLS 角色标识，不改变 STUN 消息处理；无 ALPN 兼容既有客户端；不匹配 ALPN 明确失败。
- 不新增运行期依赖；DTLS ALPN 上游限制写入 docs/FAQ/README/spec，后续依赖升级时可补。

## 6. 测试策略

- 配置/校验/ops 单测：
  - `build_turn`/共享校验：`--stun-tls-listen`/`--stun-dtls-listen` 无 `--turn` 通过；lean
    feature 负例两个新 flag 错误含 feature 名与 `--features tls,dtls`；half cert/key、无安全
    监听给 cert/key/poll、turn TLS/DTLS 无 `--turn` 仍拒绝；cert poll 四类监听任一生效；
    DTLS 规则仅任一 DTLS 监听（含 stun）时生效（RSA+TLS-only 可启动，RSA+stun-dtls 拒绝）。
  - ops env `RSTUN_STUN_TLS_LISTEN`/`RSTUN_STUN_DTLS_LISTEN` 映射/CLI 优先/空值/非法值。
  - 指标作用域：secure 仅 STUN 时只出 `rstun_stun_tls_*`，仅 TURN 时只出 `rstun_turn_tls_*`，
    两者都有都出；默认无 secure 无证书指标；`/healthz` listener 计数含新监听。
- 真实连接测试（`src/main.rs` tests，沿用 P2 的 TLS/DTLS 真实客户端模式、`127.0.0.1:0`、
  明确 timeout ≥2s、无固定短 sleep）：
  - TLS STUN：启动 `serve_stun_tls`（默认无 `--turn`、无鉴权），客户端 tokio-rustls：
    无 ALPN 握手成功 + Binding 200 + XOR-MAPPED-ADDRESS；带 ALPN `stun.nat-discovery` 协商成功
    并检查 `alpn_protocol()`；仅带 `stun.turn`/未知 ALPN 握手失败；带长期鉴权（401→签名 200）、
    `--fingerprint`/`--no-software-attribute` 组合通过 TLS 生效；TURN `Allocate` 在该 STUN TLS
    监听上按不支持方法 400（无 TURN 时）。
  - TLS TURN：`serve_turn_tls` 客户端带 `stun.turn` 协商成功、仅带 `stun.nat-discovery` 失败、
    无 ALPN 仍成功；既有 TURN TLS Binding 回退测试保持。
  - DTLS STUN：启动 `serve_stun_dtls`（无 `--turn`），真实 webrtc-dtls 客户端匿名 Binding 200
    + XOR-MAPPED-ADDRESS；可选带长期/短期凭据 401/200；握手超时/inflight 拒绝路径单测；
    文档说明不协商 ALPN。`--turn` 未开启时 TURN 请求 400。
  - 流循环复用测试：plain TCP 无 TURN 行为不变（既有 TCP 测试）；多帧/半包/畸形头关闭/限速
    拒绝等在 helper 测试覆盖（可复用现有 TCP 测试）。
- 热加载/材料：现有 load/reload 测试适配 `SharedMaterial` 新字段；新增断言 STUN TLS 从
  `tls_stun` 读取、轮换后新连接使用新证书（可通过 `Arc::ptr_eq` / 证书替换测试或真实握手），
  失败保留旧材料；仅 STUN 安全监听时 reloader 启动。
- 回归：`cargo fmt --check`、`cargo clippy --all-targets --all-features -- -D warnings`、
  `cargo test`、`cargo test --all-features`、`check-docs.sh --no-build`、`git diff --check`；
  interop probe/auth、abuse、TURN lab `--tls`/`--dtls` 回归；测试计数同步 README。

## 7. 文档与规格

- `docs/book/src/cli.md`：help 片段与新二进制逐 token 一致；新 flags/env/cert/poll 说明。
- `docs/book/src/protocol.md`、`auth.md`、`rate-limit.md`、`turn.md`、`faq.md`：独立 STUN TLS/DTLS
  用法、ALPN 标识与行为、DTLS 无 ALPN 边界、证书/材料/热载、仅 Binding、无 TURN 集群 ownership、
  与 TURN TLS/DTLS 区别、防火墙端口建议、指标族。
- `README.md`：摘要/feature/full 说明/quickstart/指标表/测试计数；`docs/interop-matrix.md` 更新
  测试证据/计数（若探针/测试名变化）。
- `.trellis/spec/backend/{turn,ops,auth,protocol-errors,quality-gates,index}.md`：新 listener 契约、
  ALPN 行为、材料规则、指标作用域、env/flags、测试断言清单；如有独立 spec 须新建则同步 README
  索引。
- 检查 `script/ci/check-docs.sh`：新增 metrics 名称/flag 必须被文档扫描覆盖，不绕过门禁。

## 8. 风险与回滚

- 主要风险：`serve_tcp_connection` 抽取泛型时破坏 plain TCP/TURN 路径；`SharedMaterial` 改字段
  影响热载/测试；ALPN 配置影响既有 TURN TLS 互操作（无 ALPN 必须保持成功）；指标作用域
  增加测试/wiki 同步成本。
- 回滚按文件清单：`src/main.rs`、`src/ops.rs`、`src/turn.rs`（如涉及）、docs/spec/script 等显式
  `git restore -- <files>`，禁止工作区级破坏操作；功能 flags 独立，可单独禁用/回退新监听分支。
