# Research: coturn STUN 侧能力对照与 rstun 缺口盘点

- **Query**: 以 coturn 官方实现的 STUN 侧能力为对照，盘点当前 rstun 已支持 / 部分支持 / 刻意不做 / 真实缺口 / 待验证项；TURN/多租户等非 STUN 能力只做边界标注。
- **Scope**: mixed（coturn 官方资料 + 本仓代码/文档/测试只读核对）
- **Date**: 2026-12-20
- **coturn 基准版本**：
  - **master 源码快照**：commit `d7b717e96cacdda9a187702619c2935ba73228c7`（GitHub API `commits/master`，committer date `2026-12-20T00:39:10Z`），访问日期 2026-12-20；读取官方 `README.md`、`README.turnserver`、`examples/etc/turnserver.conf`（raw.githubusercontent.com）。
  - **本机官方发行包**：Debian `coturn 4.6.1-2`（`dpkg -l`），读取 `/usr/share/doc/coturn/README.turnserver.gz`、`/etc/turnserver.conf`（与 `/usr/share/doc/coturn/examples/etc/turnserver.conf`）、`man turnserver`，并做了少量本机 `turnserver 4.6.1` 运行时探测（端口 34791–34798，临时文件在 `/tmp/opencode`，已停止进程）。
  - 注意：master 文档与 4.6.1 在若干默认值/选项上不同（例如 `--software-attribute`、`--rfc5780`、`--no-rfc5780`、`--unauthorized-ratelimit`、`--stateless-nonce*`、`--include-reason-string`、`--udp/tcp-alternate-server`）。下文每行都标注来源版本，不把 master 行为当成 4.6.1 行为。
- **rstun 基准**：当前工作树（2026-12-20），`Cargo.toml` 版本为 `26.410.111`；构建产物 `target/debug/rstun --version` 记录为 `rstun 26.410.110`（构建时版本串滞后，本轮探针未重新编译，源码行为与当前树一致）；`git status --short` 在写作前为空。

---

## 1. 摘要（先看）

### 最值得补的 STUN 项（相对 coturn 对照）

1. **FINGERPRINT 响应侧输出（P2 可选，coturn 对等；非 RFC MUST 缺口）**
   - coturn 有 `-f/--fingerprint`：开启后会在消息里加 `FINGERPRINT`（4.6.1 实测：即使请求不带 FINGERPRINT，Binding 响应也带 `0x8028`；请求带 FINGERPRINT 时文档称本会话总是加）。
   - rstun 只有 `--check-fingerprint`（校验**请求**），`protocol::binding_success_response` 的响应组装里没有 `FINGERPRINT` 分支（`src/protocol.rs:594-643`），也没有任何“发送 FINGERPRINT”的开关（CLI 只有 `--check-fingerprint` / `--fingerprint-action`）。
   - 结论：请求校验已支持、响应输出未实现。RFC 5389 §8/§15.5 与 RFC 8489 §7/§14.7 将该机制定为 **optional/MAY**（是否使用由 usage 决定），因此这是 coturn 对等/互操作候选（P2 可选），不是 RFC 合规缺口。

2. **`SOFTWARE` 属性可关闭 / 版本隐藏（P2）**
   - coturn 4.6.1：`--no-software-attribute` 生产模式隐藏版本；默认会发 `SOFTWARE=Coturn-4.6.1 'Gorst'`（实测 + `docs/interop-matrix.md:90`）。
   - coturn master：新增 `--software-attribute`，**默认关闭**（`--no-software-attribute` 标 DEPRECATED）。
   - rstun：默认每个 Binding 成功响应都带 `SOFTWARE: rstun/<version>`（`README.md:58-60`、`docs/book/src/protocol.md:13`），只在“开启反射防护 + 小体积重定向探针”时省略（`src/main.rs:2341-2359`、`2551`），没有全局关闭或隐藏版本的 flag。
   - 结论：**真实缺口**；改动面小，同时降低指纹暴露与放大面，符合本仓已有“反射防护省略 SOFTWARE”的思路。

3. **STUN over TLS/DTLS 的独立能力与 ALPN（P2/P3，取决于定位）**
   - coturn：TLS/DTLS 监听是 STUN/TURN 共用端点（4.6.1 默认 5349；master DTLS 需 `--dtls`），文档支持自动识别 TLS/DTLS 流量；master 支持 ALPN `stun.turn` / `stun.nat-discovery`（`README.turnserver:1001-1008`）；4.6.1 `--no-tlsv1*` 等 TLS 版本策略。
   - rstun：TLS/DTLS 监听（`--turn-tls-listen` / `--turn-dtls-listen`）**只在 `--turn` + full 构建 + 长期凭据下存在**（`src/main.rs:1275-1371`、`1937-2010`）；这些连接上的 Binding 请求会经 `Turn::handle_stream` 落到 `decide_guarded` 被应答（源码路径 `src/main.rs:3880-3900`、`4760-4779`），但：
     - 不能独立部署“STUN-only over TLS/DTLS”（没有 TURN 就没有 TLS/DTLS 监听）；
     - 明确不做 ALPN/嗅探，TLS 与明文分端口（`docs/book/src/turn.md:61-63`、`docs/book/src/cli.md:191`）；
     - 未找到专门覆盖 “Binding over TLS/DTLS” 的测试（`src/turn/tests.rs` 只覆盖 TURN/STUN 分帧辅助与 TURN 状态机），因此运行时行为按**源码路径确认、测试待补/待验证**计。
   - 结论：**部分支持**；若产品仍定位“小规模 STUN/TURN”且 TURN 已带 TLS/DTLS，则该耦合未必是缺口；若要作为独立 STUN 服务对外提供加密 STUN，则是可评估缺口。

4. **`secure-stun` / 匿名 STUN 与认证 TURN 解耦（P2/P3 运维对等项）**
   - coturn：默认允许匿名 STUN Binding；`--secure-stun` 才要求 Binding 认证（4.6.1 手册 / master `README.turnserver:269-270`）。4.6.1 实测：`--lt-cred-mech --realm ... --user ...` 但**不加** `--secure-stun` 时匿名 Binding 仍 `200`；加 `--secure-stun` 后匿名 Binding 得 `401`。
   - rstun：只要配置了任何凭据（`context.auth = Some`），**所有 Binding 请求**都要求认证（`src/main.rs:2438-2475`）；而 `--turn` 强制长期凭据（`src/main.rs:1359-1371`），所以开 TURN 就会同时锁住 STUN Binding，没有“匿名 STUN + 认证 TURN”的独立开关（`docs/book/src/auth.md:6-8`）。
   - 结论：rstun 等价于“认证开启时 `secure-stun` 恒开”，但缺少反向可调性。附带发现：`docs/book/src/faq.md:17` 与 `auth.md:70` 写“开 `--realm` 后无凭据 ICE 会 401（与 coturn 一致）”，对 coturn 4.6.1 只在 `--secure-stun` 下成立，属于**文档口径需修正/待复核**，不是代码缺陷。

5. **`--no-stun`（TURN-only）与传输开关（P3）**
   - coturn 有 `-S/--stun-only`（只做 STUN，忽略 TURN）与 `--no-stun`（只做 TURN，忽略 STUN；实测 4.6.1 对 Binding 无响应）。master 的 ALPN 也会按 `--stun-only` / `--no-stun` 关闭对应服务。
   - rstun 默认（无 `--turn`）即 STUN-only，等价于 `--stun-only`；但没有 TURN-only 模式（`--turn` 下 Binding 仍被应答，只是受认证保护）。另外 UDP 监听总是开启，只有 `--tcp` 可加开 TCP，没有 `--no-udp`/TCP-only 形态。
   - 结论：低频运维缺口，不是 STUN 标准缺口。

### 不建议补 / 明确非目标 / 不应算作 STUN 缺口

- **TURN 专属配额/对等端策略**：`user-quota` / `total-quota` / `max-bps`、`allowed-peer-ip` / `denied-peer-ip`、`allow-loopback-peers` / `no-multicast-peers` 等属于 TURN 中继/peer 策略，不能算 STUN 缺口；rstun 的 TURN peer 安全策略在 `src/turn.rs:3197-3315` 已内建（拒绝 unspecified/multicast/loopback，回环监听例外），但无对应可配置 flag——只在做 TURN 配置对等时才评估。
- **OAuth / RFC 7635、`--server-name`**：coturn 支持 OAuth；rstun 无 OAuth（只有静态用户 + REST secret），属于已声明的“无数据库/多租户”范围外的产品能力，不建议纳入本 STUN 盘点的“缺口”。
- **RFC 3489 经典 STUN（无 magic cookie）**：coturn 有已废弃的 `--rfc3489-compatibility`；rstun 解析器直接拒绝 bad magic cookie（`src/protocol.rs:294-338` 的 `ParseError::BadCookie`），RFC 8489 也已移除。**刻意不做**。
- **多租户/数据库/配置文件/ACME/OCSP/Web-Admin/CLI/daemon/pidfile/日志轮转/HAProxy PROXY protocol**：coturn 的运维/产品面能力；`README.md:17-31` 明确“不做 ACME/OCSP、租户/数据库/配置文件”，rstun 只走 stdout/stderr + 可选 `/healthz`/`/metrics`（`docs/book/src/protocol.md:50-51`、`README.md:205-285`）。**非目标**。
- **`--mobility`（MICE）**：coturn 仅有一行选项说明，未在官方文档展开；rstun 完全没有 mobility 属性/状态。放“待验证/低优先”，不建议在无明确客户端需求时做。
- **抗反射/限速**：rstun 的 `--rate-limit`/`--rate-limit-port`/`--global-rate`/`--max-inflight`/`--reflect-min-request`/`--reflect-ratio`/`--allow`/`--deny`（`docs/book/src/rate-limit.md:20-32,70-137`）比 coturn 文档中可见的 STUN 侧防护更系统（coturn master 只有 401 专用 `--unauthorized-ratelimit` 等）；此项**不是缺口**，反而是 rstun 的强项（但默认全部关闭，与 coturn 默认策略类似）。

### Top 结论一句话

**没有 P0 级 STUN 正确性缺口**；默认 UDP/TCP Binding、RFC 5780、短期/长期/REST 认证、错误码、420、反射防护、运维面均有实现与测试。
相对 coturn 最明确的 P2 可选对等项是 **FINGERPRINT 响应输出**与 **SOFTWARE 可关闭**；TLS/DTLS-STUN、secure-stun 解耦、TURN-only 属于中低优先级的定位/运维对等项。
**注意**：本文件只评 coturn 能力对照；RFC MUST 级的 STUN 缺口（300 Try Alternate 鉴权/签名/同址族、RFC 5780 的 MAPPED-ADDRESS / CHANGE-REQUEST 420 / TCP OTHER-ADDRESS 三处、MI 后属性忽略）见 RFC 侧报告（`rfc-stun-gap-analysis.md`），不要因本文件“已支持”而漏掉。

---

## 2. coturn STUN 能力对照表

> 状态口径：`已支持` / `部分支持` / `未实现（刻意不做/非目标）` / `未实现（缺口）` / `待验证`。
> “优先级”仅相对本仓“小规模 STUN/TURN、单二进制、默认最小”定位，供后续开任务决策，不是改动承诺。
> **本表只评 coturn 能力对照**：RFC 5389/8489/5780 的 MUST 级缺口（300 Try Alternate、RFC 5780 三处、MI 后属性忽略等）以 RFC 侧报告为准，本文的「已支持/无缺口」仅指与 coturn 能力面对齐程度。

### 2.1 监听、传输与地址策略

| 能力 / 配置 | coturn 行为（版本/来源） | rstun 状态与证据 | 范围 / 建议优先级 |
| --- | --- | --- | --- |
| UDP STUN 监听（默认端口 3478） | 默认启用 UDP 监听；`--listening-port` 默认 3478；`--listening-ip` 为空时监听所有 IPv4 系统地址；`--no-udp` 可关（4.6.1 `turnserver.conf`/`README.turnserver:...`、master `turnserver.conf:14-18,56-75`；4.6.1 `README.turnserver` `--no-udp`） | **已支持**：`--listen` 默认 `0.0.0.0:3478`、可重复；`--listen-v6` 可重复且 v6-only（`src/main.rs:170-179`，`docs/book/src/cli.md:37-45`，`docs/book/src/protocol.md:32-39`）。测试：`udp_binding_request_gets_its_own_address_back`（`src/main.rs:5145`）。 | 范围内；无需补 |
| STUN over TCP | TCP 与 UDP 共用 listening port，默认启用；`--no-tcp` 可关；TCP 按 STUN 头长度分帧（4.6.1/master `turnserver.conf:14-18`） | **已支持**（opt-in）：`--tcp` 在每个 `--listen` 上同时答 TCP（`src/main.rs:202-204`、`2019-2026`）；TCP 按头部分帧、忽略 `CHANGE-REQUEST`/`RESPONSE-PORT`（`docs/book/src/protocol.md:32-35`）；测试：`tcp_binding_request_gets_its_own_address_back`（`src/main.rs:5202`）、`tcp_ignores_change_request_and_answers_on_the_same_connection`（`5952`）。 | 范围内；无需补（但见下一行开关缺失） |
| UDP/TCP/TLS/DTLS 传输启停开关（`--no-udp`、`--no-tcp`、`--no-tls`、`--no-dtls` / master `--dtls`） | 4.6.1 man：`--no-udp`、`--no-tcp`、`--no-tls`、`--no-dtls`；master：`--dtls` 默认关闭 DTLS，其他 `--no-*` 仍存在（`README.turnserver` flags 段） | **部分支持 / 缺口（运维）**：rstun 的 UDP 永远开启，只能 `--tcp` 加开 TCP；TLS/DTLS 只能加开且强制依赖 `--turn`（`src/main.rs:1275-1371`、`1937-2010`）。无法做 UDP-only 关闭 / TCP-only / TLS-only STUN。 | 范围边缘；P3（可选运维开关） |
| STUN over TLS / DTLS（含独立监听与 ALPN） | 4.6.1：`--tls-listening-port` 默认 5349、TLS/DTLS 会话也连到 plain 端口并由服务器自动识别（文档 `turnserver.conf:14-28`）；master：`--dtls` 开启 DTLS（默认不启）；ALPN 支持 `stun.turn` / `stun.nat-discovery`（`README.turnserver:1001-1008`，并要求 OpenSSL 3.0+）；4.6.1 TLS 最低 1.2 | **部分支持 / 待验证（测试面）**：`--turn-tls-listen` / `--turn-dtls-listen` 只随 `--turn`、full 构建、长期凭据存在（`src/main.rs:1275-1371`、`1937-2010`）；TLS/DTLS 连接上的非 TURN 帧经 `serve_turn_stream`/`serve_turn_dtls_connection` 落到 `decide_guarded` 答 Binding（`src/main.rs:3880-3900`、`4760-4779`）。但不支持独立 STUN-TLS、不做 ALPN/同端口嗅探（`docs/book/src/turn.md:61-63`，`docs/book/src/cli.md:191`“TLS and plaintext never share a port (no ALPN sniffing)”）；未见专门 Binding-over-TLS/DTLS 测试。 | 范围边缘；P2（若需加密 STUN 独立部署）/ P3（若坚持 TURN 附带） |
| 多监听 IP / 双栈 / IPv6 | `--listening-ip` 可重复；`::` 表示所有 IPv6；可同时 `0.0.0.0`+`::`；`--aux-server` 辅助端点（几乎全功能但无 RFC 5780/ALTERNATE-SERVER）（4.6.1/master `turnserver.conf:56-96`） | **已支持（设计不同）**：`--listen` 可重复 + `--listen-v6` v6-only 可共存（`docs/book/src/nat-discovery.md:31-35`，`docs/book/src/protocol.md:39`）；额外地址只做普通 Binding，不参与 RFC 5780；没有 `--aux-server` 概念（多监听已覆盖普通 Binding，TURN 仍跑在所有 `--listen` 上）。测试：`plain_v4_listen_answers_plain_binding_only`（`src/main.rs:5701`）、`wildcard_v6_listen_stays_plain_when_rfc5780_is_on`（`5748`）、`ipv6_listener_does_not_steal_the_ipv4_port`（`5303`）。 | 范围内；无缺口（架构差异） |

### 2.2 RFC 5780 / 兼容行为

| 能力 / 配置 | coturn 行为（版本/来源） | rstun 状态与证据 | 范围 / 建议优先级 |
| --- | --- | --- | --- |
| RFC 5780 开关（`--rfc5780` / `--no-rfc5780`） | 4.6.1 man：原本同一地址族多于一个监听地址时默认启用；`--no-rfc5780` 关闭（原因：响应增加属性、提高放大可能，强烈建议关闭）。master：默认关闭；`--rfc5780` 显式启用，`--no-rfc5780` 已 DEPRECATED 且为默认（master `README.turnserver:736-743`，`turnserver.conf:962-974`；4.6.1 `README.turnserver` 约 619-626 行） | **已支持（opt-in）**：只有 `--alt-listen`（单实例）或 `--alt-peer`（集群联邦）启用四地址/RFC5780；多 `--listen`/`--listen-v6` 不会自动启用（`docs/book/src/nat-discovery.md:25-35`，`src/rfc5780.rs:55-118`，`docs/book/src/protocol.md:15-18`）。测试：`rfc5780_answers_with_origin_and_other_address`（`src/main.rs:5321`）、`rfc5780_change_port...`（`5343`）、`rfc5780_change_ip...`（`5369`）、`rfc5780_change_both...`（`5394`）、`primary_socket_serves_all_three_change_request_combinations`（`5585`）、`change_request_flips_exactly_the_requested_axes`（`src/rfc5780.rs:378`）。 | 范围内；无缺口；默认行为与 coturn master 一致（都默认不放大） |
| `--alt-listening-port` / `--alt-tls-listening-port` | 4.6.1/master `turnserver.conf:32-46`：默认 `listening-port + 1` / TLS 端口 +1；RFC5780 只在 UDP 上支持 | **已支持（单实例等价）**：`--alt-port` 默认 `--listen` 端口 +1；四 socket 含两 IP × 两端口；TCP 只在两 IP 主端口（`src/rfc5780.rs:127-152`，`docs/book/src/nat-discovery.md:28-30`，`docs/book/src/protocol.md:33-35`）。测试：`default_alt_port_is_the_listen_port_plus_one`（`src/rfc5780.rs:518`）、`the_four_sockets_are_the_two_ips_on_the_two_ports`（`323`）。不支持 TLS alt 端口（与不支持独立 STUN-TLS 一致）。 | 范围内；无缺口（TLS alt 属上一行能力） |
| `--response-origin-only-with-rfc5780` | 4.6.1 man 列出：仅当 RFC5780 启用时才在 Binding 响应发 `RESPONSE-ORIGIN`（4.6.1 实测默认单 IP 时也会发 `RESPONSE-ORIGIN`，故该选项用于抑制它） | **已支持（等价行为）**：rstun 只在 `--alt-listen` 的四个 plan socket 上带 `RESPONSE-ORIGIN`/`OTHER-ADDRESS`；普通监听地址不带（`docs/book/src/protocol.md:15-18`，`src/main.rs` `response_route` 2610 附近；测试 `plain_v4_listen_answers_plain_binding_only`、`rfc5780_answers_with_origin_and_other_address`）。 | 范围内；无缺口；但默认省略相比 coturn 4.6.1 默认**更保守**（少一个属性/更小放大面） |
| `--stun-backward-compatibility` / `--no-stun-backward-compatibility` / `MAPPED-ADDRESS` | 4.6.1 man：`--no-stun-backward-compatibility` 禁用旧 STUN Binding 处理并禁用响应中的 `MAPPED-ADDRESS`；master：`--stun-backward-compatibility` 添加已弃用的 `MAPPED-ADDRESS`（默认关闭，配置 `turnserver.conf:976-983`） | **已支持（opt-in）**：`--mapped-address` 才在 `XOR-MAPPED-ADDRESS` 后追加 `MAPPED-ADDRESS`，默认关闭（`src/main.rs:206-209`，`docs/book/src/protocol.md:14,98`）；测试：`mapped_address_is_opt_in_and_appended_after_xor`（`src/protocol.rs:1235`）、`mapped_address_is_off_by_default_and_wired_through_the_flag`（`src/main.rs:6220`）。默认与现代 coturn master 一致（不发旧属性）；4.6.1 默认发 MAPPED-ADDRESS（实测），属版本默认差异。 | 范围内；无缺口（有意与现代默认对齐） |
| RFC 3489 兼容（`--rfc3489-compatibility`） | master：DEPRECATED 的“classic STUN”无 magic cookie 处理，计划下一主版本移除；4.6.1 未列（4.6.1 的 `--no-stun-backward-compatibility` 管旧行为） | **未实现（刻意不做/非目标）**：解析器把无 magic cookie 消息判 `ParseError::BadCookie` 并丢弃（`src/protocol.rs:294-338`；`docs/book/src/protocol.md:30` “magic cookie 错 … 丢弃并计数”）；`--mapped-address` 只覆盖旧客户端读 `MAPPED-ADDRESS` 的需求。 | 非目标；不建议（RFC 8489 已移除） |
| RFC 5780 `PADDING` 响应长度 | 官方文档未逐条描述响应侧长度策略（**待验证**，未在本地用 coturn 实测 PADDING 响应大小） | **已支持但有意偏离**：rstun 回显请求 PADDING 长度且永不放大，而非按出接口 MTU 补齐（RFC5780 §6 SHOULD），有明确取舍说明（`docs/book/src/nat-discovery.md:94-100`，`docs/book/src/protocol.md:22`）；测试 `padding_is_echoed_without_amplifying`（`src/protocol.rs:1273`）、`udp_padding_is_echoed_back_with_the_same_length`（`src/main.rs:6278`）。 | 已登记的刻意偏离；RFC 侧研究判定合规性；不算 coturn 缺口（coturn 对应行为待验证） |

### 2.3 认证、nonce 与凭证来源

| 能力 / 配置 | coturn 行为（版本/来源） | rstun 状态与证据 | 范围 / 建议优先级 |
| --- | --- | --- | --- |
| 长期凭据（`lt-cred-mech`、`realm`、用户） | `-a/--lt-cred-mech` 开启长期凭据；`-r/--realm` 默认 realm；`--no-auth` 匿名模式（默认无凭据机制，允许匿名）。（4.6.1 man `README.turnserver` flags/options；master `turnserver.conf:245-255,483-492`） | **已支持**：`--realm` + `--auth-secret` + `--auth-user/--auth-pass` 或 `--auth-file`（`src/main.rs:1190-1266`，`docs/book/src/auth.md:18-55`）；401 + REALM + NONCE + PASSWORD-ALGORITHMS → 438 流程；`verify` 在 `src/auth.rs:390-515`。测试：`long_term_401_carries_realm_nonce_and_algorithms_then_the_answer_is_signed`（`src/main.rs:8828`）、`expired_nonce_gets_438_with_a_fresh_nonce`（`8992`）、`sha256_algorithm_and_userhash_authenticate`（`9240`）、`require_sha256_rejects_md5_credentials`（`9364`）；RFC 5769 向量 `auth::tests::rfc5769_long_term_vector_verifies`（`src/auth.rs:1255`）。 | 范围内；已支持（且额外支持 RFC 8489 SHA256/USERHASH） |
| 短期凭据（RFC 5389 §10.1） | coturn 官方文档中未见短期凭据配置选项（只有 `lt-cred-mech` / `no-auth`）——**coturn 侧无对应能力（待验证/不需要对照）** | **已支持（rstun 独有扩展）**：`--auth-user`+`--auth-pass` 且无 `--realm` 时为短期凭据（key=password，只校验 `MESSAGE-INTEGRITY`）（`docs/book/src/auth.md:10-16`，`src/auth.rs` `Auth::short_term`）；测试 `short_term_answers_400_without_credentials_and_401_for_a_bad_password`（`src/main.rs:9443`）。 | 范围内；无缺口（rstun 更全） |
| `--secure-stun`（单独要求 Binding 认证） | 4.6.1 man：`--secure-stun` 要求 STUN Binding 认证；默认允许匿名 Binding。实测 4.6.1：`--lt-cred-mech --realm --user` 不加 `--secure-stun` → 匿名 Binding 200；加 `--secure-stun` → 401（100 字节含 ERROR-CODE/NONCE/REALM/SOFTWARE）。master `README.turnserver:269-270`、`turnserver.conf:848-851` | **部分支持（等价但无独立开关）**：rstun 只要 `context.auth=Some` 就对所有 Binding 做认证（`src/main.rs:2438-2475`）；配置凭据即等价 `secure-stun` 常开，且没有“只保护 TURN、STUN 匿名”的开关（`docs/book/src/auth.md:6-8`；`docs/book/src/faq.md:15-18`）；`--turn` 强制长期凭据 → STUN Binding 同步受保护（`src/main.rs:1359-1371`）。 | 范围边缘；P2/P3（可选解耦开关）；附带文档口径修正：`faq.md:17`/`auth.md:70` 的“与 coturn 一致”需注明 coturn 需 `--secure-stun` |
| TURN REST 临时凭据（`use-auth-secret` / `static-auth-secret`） | 4.6.1/master：`--use-auth-secret` + `--static-auth-secret`，username=`timestamp:userid`，password=`base64(hmac(secret, usercombo))`；依赖 `lt-cred-mech`；与静态用户机制互斥（4.6.1 文档；`docs/book/src/turn.md:256-259` 记录与 coturn 对跑） | **已支持**：`--rest-secret` 需 `--realm`+`--auth-secret`；`--rest-secret` 需 `--turn`（`src/main.rs:1235-1240`、`1299-1301`、`build_turn` 校验）；REST 校验在 `auth::Auth::verify_rest`（`src/auth.rs:541-579`），且对 Binding 路径同样生效（`verify()` 在 `src/auth.rs:448-501` 优先走 REST）；与静态用户可并存（REST 优先，文档记作有意差异）。测试：`auth::tests::rest_password_matches_coturn_use_auth_secret`（`src/auth.rs:1367`）、`rest_credentials_verify_expire_and_do_not_need_a_stored_user`（`1431`）、`rest_credentials_take_priority_over_a_stored_user_with_the_same_name`（`1478`）、`rest_secret_stays_off_the_stored_user_path`（`1521`）。 | 范围内；无缺口（注意：仅启用 TURN 时才可配 REST；无“无 TURN 的 STUN REST-only”部署，属产品约束） |
| OAuth / RFC 7635 与 `--server-name` | `--oauth` 支持 RFC 7635 OAuth；`--server-name` 是 OAuth 用的 server name，默认 realm（4.6.1 master `README.turnserver:217,553`；`turnserver.conf:370`） | **未实现（刻意不做/非目标）**：无 OAuth、无 `--server-name`；鉴权来源只有静态用户/文件 + REST secret（`README.md:17-31` 范围声明；`docs/book/src/auth.md:1-8`；`src/main.rs` CLI 无 OAuth flag）。 | 非目标；不建议（无数据库/多租户定位） |
| `--stale-nonce[=value]` / nonce 有效期 | 4.6.1/master：`--stale-nonce[=<value>]`，默认 600s（开启该选项时），`0` = 永不过期；过期回 438 + 新 nonce（4.6.1 man；`turnserver.conf:565-575`） | **已支持（参数/默认不同）**：`--nonce-lifetime <SECONDS>` 默认 3600（`auth::DEFAULT_NONCE_LIFETIME`，`src/auth.rs:60`；`src/main.rs:1204-1208`）；`0` 被拒绝（`main.rs:1205`）；nonce 无状态 `base64url(expiry(5B)\|HMAC-SHA256(secret, expiry\|client_ip)[..11])`，过期严格判断（`src/auth.rs:734-780`）；过期回 438（`src/auth.rs:686-705`）；测试 `nonce_round_trip_is_bound_to_expiry_and_client`（`1277`）、`nonce_rejects_tampering_and_garbage`（`1317`）。 | 范围内；功能已支持，仅缺“无限期 nonce”；P3 可选（不建议为 0 特例改语义） |
| `stateless-nonce` / `stateless-nonce-secret`（master 新选项） | master `turnserver.conf:269-295`：401/438 挑战 nonce 作为带时间戳 + HMAC(client address) 的无状态 cookie（默认启用，24 字符；`=false` 恢复旧有状态随机 nonce）；`stateless-nonce-secret` 让多实例共享密钥、重启不失效 | **已支持（设计同向）**：rstun nonce 本来就是无状态 HMAC(secret, expiry\|client_ip)，共享 `--auth-secret` 跨实例互认、重启不失效（`docs/book/src/auth.md:41-48`，`src/auth.rs:734-780`）。差异：rstun nonce 22 字符、不绑源端口、不含 RFC 8489 nonce cookie/security-feature 位（已登记为有意缺失 `docs/book/src/protocol.md:159-163`）。无独立磁盘/开关。 | 范围内；能力已具备（无缺口；RFC 8489 细节留给 RFC 侧） |
| `--unauthorized-ratelimit` / `--unauthorized-ratelimit-rps`（master 新选项） | master `turnserver.conf:258-267`：针对 UDP 401 响应的每源 IP 限速（默认 10/s；**默认关闭该保护**）；文档说明用于缓解 UDP 反射/放大的 401 挑战 | **部分支持（用通用限速覆盖）**：rstun 的每源 IP/每源 IP+端口/全局令牌桶在鉴权之前执行，401/438 也受约束（`docs/book/src/rate-limit.md:43-55`；`docs/book/src/auth.md:58-66`）；另外反射防护估算 401 大小（测试 `auth_makes_the_reflection_estimate_cover_the_401`，`src/main.rs:9152`；`auth_probe_over_udp_gets_401_then_200` `9704`）。但需要显式开启 `--rate-limit`，没有 401 专用独立限速器/默认 10/s。 | 范围内；无实质缺口（rstun 需手动开启限速，启动时会 warn：`src/main.rs:2100-2108`） |

### 2.4 协议属性/兼容开关

| 能力 / 配置 | coturn 行为（版本/来源） | rstun 状态与证据 | 范围 / 建议优先级 |
| --- | --- | --- | --- |
| `FINGERPRINT`（`-f/--fingerprint`） | 4.6.1 man：`-f/--fingerprint` “Use fingerprints in the TURN messages. If an incoming request contains a fingerprint, then TURN server will always add fingerprints to the messages in this session, regardless of the per-server setting.” 4.6.1 实测：加 `--fingerprint` 后普通 Binding 响应也带 `0x8028`（即使请求不带 FINGERPRINT）；不加时响应不带。master 同（`README.turnserver:184-186`） | **部分支持（请求校验已支持；响应输出未实现，RFC 可选 / coturn 对等，非 RFC MUST 缺口）**：rstun 只在 `--check-fingerprint` 开启时**校验请求**（`src/protocol.rs:763-826`，`src/main.rs:2627-2716`；测试 `fingerprint_verdict_covers_absent_valid_mismatch_and_position` `src/protocol.rs:1638`、`fingerprint_five_states_over_udp` `src/main.rs:7514`、`fingerprint_check_is_off_and_the_action_needs_it` `src/main.rs:7481`）。响应构造 `binding_success_response`（`src/protocol.rs:594-643`）与错误响应均不输出 FINGERPRINT，CLI 也无发送开关（`docs/book/src/cli.md:75-83` 仅校验/动作）。 | coturn 对等/互操作候选；**P2 可选**（RFC 5389 §8/§15.5、RFC 8489 §7/§14.7 为 optional/MAY，非 MUST 缺口） |
| `SOFTWARE` 抑制（`--no-software-attribute` / master `--software-attribute`） | 4.6.1：`--no-software-attribute` 隐藏版本；默认响应带 `SOFTWARE=Coturn-4.6.1 'Gorst'`（实测；`docs/interop-matrix.md:90`）。master：`--no-software-attribute` DEPRECATED；新 `--software-attribute` 默认关闭（`README.turnserver:179-182`） | **未实现（缺口）**：rstun 默认每个 Binding 成功响应带 `SOFTWARE: rstun/<version>`（`README.md:58-60`，`docs/book/src/protocol.md:13`；`src/main.rs:1763` 构造版本串、`2551` 使用），仅在反射防护开启 + 小重定向探针时省略 `SOFTWARE`（`src/main.rs:2341-2359`；测试 `software_is_dropped_only_for_small_redirect_probes` `src/main.rs:6774`）。无隐藏/关闭版本 flag。 | 范围内；**P2（建议补）**（隐私/放大面对等，改动小；注意默认保持字节冻结需 opt-in） |
| `--alternate-server` / 300 Try Alternate | 4.6.1 man / master `README.turnserver:603-645`：在 **ALLOCATE** 请求上回 300 + ALTERNATE-SERVER；多个地址轮询（等权/可用重复模拟加权）；`tls/udp/tcp-alternate-server` 分传输覆盖；4.6.1 实测：配置 `--alternate-server` 时 Binding 请求仍返回正常 200（不重定向 Binding） | **部分支持（语义不同）**：rstun `--alternate-server <ip:port>` 对**每个 Binding 请求**回 300 + ALTERNATE-SERVER（`src/main.rs:2410-2426`，`docs/book/src/protocol.md:27,66,119-128`）；只取第一个地址（`src/main.rs:1178-1180,1773-1780`）；仅 `ip:port` 形式（不支持 domain，已登记）；不作用于 TURN `Allocate`（TURN 由 `Turn` 状态机处理；`src/turn.rs:1403-1580`，无 alternate 逻辑）。测试 `alternate_server_answers_every_binding_with_300`（`src/main.rs:7593`）、`alternate_server_keeps_400_for_other_methods_and_takes_the_first_address`（`7632`）、`alternate_server_answer_is_what_the_reflection_guard_estimates`（`7671`）。 | 范围内对 STUN 300 已支持（coturn 语义为 ALLOCATE 重定向）；**P3** 才考虑多目标轮询/分传输/domain/TURN Allocate 对等（属扩展，不是基础缺口）。**注意**：300 的鉴权前发送/未签名/不校同址族是 RFC 侧 P1 合规缺口，见 RFC 侧报告 |
| `--mobility`（MICE） | 4.6.1 man / master `README.turnserver:287`：一行说明 “Mobility with ICE (MICE) specs support”，未展开具体行为/属性（**细节待验证**） | **未实现（缺口，低优先）**：源码/文档中无 mobility 相关属性或状态（`grep mobility` 仅文档/依赖无实现）；无 MOBILITY-TICKET 处理。 | 范围边缘；P3/待验证（无明确客户端需求前不建议） |
| `--include-reason-string` | master `README.turnserver:189-192`、`turnserver.conf:1018-1024`：默认只发标准 reason phrase，开启后带详细错误描述（可能泄露内部信息） | **已支持默认行为 / 无开启开关**：rstun 固定使用标准短语（`Bad Request` / `Server Error` / `Unauthorized` 等，见 `src/auth.rs`、`src/protocol.rs`）；没有详细 reason 选项。 | 非必要；P3（保持默认更安全） |
| `--log-binding` / Binding 日志 | 4.6.1 man：`--log-binding` 在 verbose 下记录 STUN Binding 请求，默认关闭以避免 DoS 放大日志量 | **已支持（用 `--verbose`）**：rstun `--verbose` 记录每个 Binding 请求（source/mapped 等，`src/main.rs:228-230`、`docs/book/src/protocol.md:50` 日志默认 info）；无单独 `--log-binding` 开关，默认 info 不逐条打 Binding。 | 范围内；无缺口（开关粒度差异低优） |
| `--stun-only` / `--no-stun` | 4.6.1 man / master `README.turnserver:272-276`：`-S/--stun-only` 只处理 STUN、忽略 TURN；`--no-stun` 只处理 TURN、忽略 STUN（实测 4.6.1 `--no-stun` 对 Binding 无响应）。master ALPN 也随这两个开关拒绝对应 `stun.*`（`README.turnserver:1001-1008`） | **`--stun-only` 等价已支持（默认）**：rstun 默认不传 `--turn` 即 STUN-only；**`--no-stun` 未实现（缺口）**：开 `--turn` 后 Binding 仍被应答（受认证约束），无 TURN-only 开关（`src/main.rs:2381-2560` 的 Binding 路径与 `src/turn.rs` TURN 路径并列）；ALPN 本就不支持，无对应开关。 | 范围边缘；P3（低频运维对等） |
| `--respond-http-unsupported` | master `turnserver.conf:1013-1016`：在仅支持 STUN/TURN 的 TCP 端口返回 HTTP 400；4.6.1 未列（待验证） | **未实现（非目标/运维调试）**：rstun TCP 端口只解析 STUN 帧（`src/main.rs:3331-3420`），无 HTTP 探测响应。 | 非目标；不建议（不是 STUN 能力） |

### 2.5 安全 / 防滥用 / 运维（只列 STUN 相关）

| 能力 / 配置 | coturn 行为（版本/来源） | rstun 状态与证据 | 范围 / 建议优先级 |
| --- | --- | --- | --- |
| STUN 侧限速 / 反射防护 | coturn 文档未见通用每源 Binding 令牌桶（**待验证**）；有 `--unauthorized-ratelimit`（master，401 专用，默认关闭）、`--no-rfc5780`/`--no-software-attribute` 降 gain factor、`--log-binding` 默认关（防日志 DoS）；TURN 侧才有 `user-quota`/`total-quota`/`max-bps`（4.6.1 man；master `turnserver.conf:258-291,501-530,962-983`） | **已支持（更完整、默认关）**：`--rate-limit`/`--rate-limit-port`/`--global-rate`/`--max-inflight`/`--reflect-min-request`/`--reflect-ratio`/`--allow`/`--deny`（`docs/book/src/rate-limit.md:20-32,43-55,70-137`；实现 `src/limit.rs` + `src/main.rs:2627-2860`）。测试：`rate_limit_drops_the_flooding_source_and_spares_another`（`src/main.rs:7228`）、`reflect_defaults_let_a_real_rfc5780_probe_through`（`6687`）、`the_guard_actually_rejects_a_padded_redirect_probe`（`6859`）、`reflection_guard_drops_when_even_a_400_would_amplify`（`6985`）、`padding_plus_response_port_refusal_goes_through_the_guard`（`7009`）、`allow`/`deny` 相关 `src/limit.rs:849-943,1082-1257`；lab `script/lab/rstun-abuse.sh` 10 组（`script/lab/README.md:65-80`）。 | 范围内；**不是缺口**（反而是相对 coturn STUN 侧的强项；默认关闭与 coturn 类似） |
| loopback / multicast peer、`allowed/denied-peer-ip`、`allow-loopback-peers` | 4.6.1/master：`--allow-loopback-peers`（允许 127/8 与 ::1，默认拒绝；旧 `--no-loopback-peers` 已替换）、`--no-multicast-peers`（拒绝 224.0.0.0+ 与 FFXX:*）、`--allowed-peer-ip`/`--denied-peer-ip` 对中继 peer 的允许/拒绝（4.6.1 `README.turnserver` / master `turnserver.conf:785-810,595-600`） | **TURN 能力边界 / 非 STUN 缺口**：这些是 TURN 中继 peer 策略，不是 STUN Binding 客户端准入。rstun 在 TURN 侧硬编码拒绝 unspecified/multicast/本机监听/回环（回环监听时例外），无上述配置 flag：`src/turn.rs:3197-3315`（`check_peers`、`is_own_endpoint`），`docs/book/src/turn.md:35`；测试 `family_and_loopback_peers_are_refused`（`src/turn/tests.rs:864`）、`wildcard_listener_rejects_loopback_peers`（`2095`）。rstun 的 `--allow`/`--deny` CIDR 是 STUN 请求**源地址**准入（`docs/book/src/rate-limit.md:31-32`），与 coturn 的 **peer** 白黑名单不是同一维度，不能直接算“缺 peer 配置”。 | 非 STUN 范围；只在后续 TURN 配置对等任务考虑（P3/边界标注） |
| 健康检查 / metrics | coturn 4.6.1 man：`--prometheus`（默认关，监听 9641，`/metrics` 与 `/` 健康）、`--prometheus-port`、`--prometheus-username-labels`；另有 Telnet CLI/Web-admin/pidfile/日志文件/syslog/daemon 等 | **已支持（STUN/运维观测具备）**：`--health-listen <ADDR>` 提供 `GET /healthz`（200/503 JSON）与 `GET /metrics`（Prometheus 文本，`rstun_requests_total{transport,result}`、`rstun_auth_total{result}`、`rstun_rate_limited_total` 等），默认关闭；`README.md:205-285`、`docs/book/src/cli.md:152-163`；测试 `src/ops.rs:1568-1742`（`metrics_text_carries_help_type_and_fixed_label_sets`、`serves_healthz_and_metrics_over_tcp` 等）。无 Telnet CLI/Web-admin/pidfile/日志文件/daemon/syslog（rstun 只 stdout/stderr，见 `docs/book/src/protocol.md:50-51`）。coturn Prometheus 具体指标集/标签未逐项审计（**待验证**，不影响 STUN 结论）。 | 运维类；**非 STUN 缺口**。若做运维对等再评估其余 coturn 产品能力（非目标） |

---

## 3. 真实缺口 vs 刻意不做/非目标 vs 待验证

### 3.1 coturn 对等/运维差额（非 RFC 缺口）

> 本节列 coturn 有、rstun 无或不完全一致的能力，但除 SOFTWARE（RFC SHOULD 小项）外均为 coturn 对等/运维定位项，**不是 RFC STUN 协议缺口**；RFC MUST 级缺口见 `rfc-stun-gap-analysis.md`。

| 项 | 判定 | 证据（rstun / coturn） | 建议优先级 |
| --- | --- | --- | --- |
| FINGERPRINT 响应输出 | 未实现（coturn 对等；RFC optional/MAY，非 RFC 缺口） | rstun 只校验请求（`src/protocol.rs:763-826`，`src/main.rs:2627-2716`），响应构造无 FINGERPRINT（`src/protocol.rs:594-643`）；coturn `-f/--fingerprint` 4.6.1 实测响应带 `0x8028`（请求无 FP 也带），master `README.turnserver:184-186` | P2 可选（coturn 对等/互操作；RFC 5389 §8/§15.5、RFC 8489 §7/§14.7 为 optional/MAY） |
| SOFTWARE 隐藏/关闭 | 未实现（RFC SHOULD 小项 / coturn 对等） | rstun 始终附加（`src/main.rs:1763,2341-2359,2551`；`docs/book/src/protocol.md:13`）；coturn 4.6.1 `--no-software-attribute`（`README.turnserver`），master `--software-attribute` 默认关闭（`README.turnserver:179-182`） | P2（隐私/放大面；opt-in 保持默认冻结） |
| STUN-only over TLS/DTLS 独立部署 + ALPN | 部分支持（coturn 对等；缺口视定位） | rstun TLS/DTLS 仅 TURN full+creds 附带、无 ALPN/嗅探（`src/main.rs:1275-1371,1937-2010`；`docs/book/src/turn.md:61-63`；Binding 落 `src/main.rs:3892,4771`）；coturn TLS/DTLS 共用端点 + ALPN（master `README.turnserver:1001-1008`，4.6.1 `turnserver.conf:14-28`） | P2/P3（取决于是否要独立加密 STUN；若保持 TURN 附带可暂不做，但建议补测试确认当前路径） |
| `secure-stun` 解耦 / 匿名 STUN + 认证 TURN | 部分支持（运维对等） | rstun `auth=Some` 即全 Binding 认证（`src/main.rs:2438-2475`），`--turn` 强制长期凭据（`src/main.rs:1359-1371`）；coturn 默认匿名 + `--secure-stun` opt-in（4.6.1 实测 + `README.turnserver:269-270`） | P2/P3（可选开关；同时修正 `auth.md:70`/`faq.md:17` 的 coturn 对照口径） |
| `--no-stun`（TURN-only） | 未实现（运维对等） | rstun 无该 flag，`--turn` 下 Binding 仍响应（`src/main.rs:2381-2560`）；coturn `--no-stun` 实测 4.6.1 Binding 无响应，master `README.turnserver:275-276` | P3（低频运维） |
| 传输启停开关（`--no-udp`/UDP-only 关闭/TCP-only） | 部分支持（运维对等） | rstun UDP 恒开、TCP `--tcp` 加开（`src/main.rs:170-204,2011-2026`）；coturn 4.6.1/master 有 `--no-udp`/`--no-tcp`（4.6.1 man） | P3（运维） |
| `--alternate-server` 多目标轮询 / 分传输 / TURN ALLOCATE 语义 / domain | 部分支持（扩展对等，非基础缺口） | rstun 只取第一、只作用于 Binding、仅 `ip:port`（`src/main.rs:1178-1180,2410-2426`；`docs/book/src/protocol.md:119-128`）；coturn 4.6.1/master 文档为 ALLOCATE 上 300、轮询多目标、`tls/udp/tcp-alternate-server`（`README.turnserver:603-645`），实测 4.6.1 Binding 不重定向 | P3（扩展对等；不阻塞当前 STUN 300 能力） |
| `--mobility`（MICE） | 未实现（低优先/待验证） | rstun 无实现；coturn 仅一行描述（master `README.turnserver:287`） | P3/待验证（等待明确需求与标准细节） |

### 3.2 刻意不做 / 非目标（不得报成 STUN 缺口）

| 项 | 依据 |
| --- | --- |
| 多租户、数据库/Redis/SQLite/用户后端、`turnadmin`、动态 realm、`--no-dynamic-realms` | `README.md:17-31` 明确“不做 ACME/OCSP、租户/数据库/配置文件”；`docs/book/src/turn.md:240-251`；coturn 4.6.1/master 有大量 DB/后端选项。 |
| ACME / OCSP stapling / 证书自动签发 | `README.md:31`、`docs/book/src/protocol.md:148-151`（有意不做；只提供证书热加载）。 |
| OAuth / RFC 7635、`--server-name`、`--oauth-legacy-mac-key` | 本仓鉴权只有静态用户/文件 + REST secret（`docs/book/src/auth.md`；`README.md:17-31`）；无 OAuth 依赖/配置。属非目标。 |
| RFC 3489 经典 STUN（无 magic cookie）/ `--rfc3489-compatibility` | RFC 8489 已移除；rstun 解析器直接拒绝 `BadCookie`（`src/protocol.rs:294-338`）；`--mapped-address` 已覆盖旧客户端常见需求。 |
| Web-Admin / Telnet CLI / daemon / pidfile / 日志文件轮转 / syslog / HAProxy PROXY protocol / `--respond-http-unsupported` | 运维/产品能力，不是 STUN 协议；rstun 定位单二进制 + stdout/stderr + 可选 `/healthz`/`/metrics`（`docs/book/src/protocol.md:50-51`，`README.md:205-285`）。 |
| TURN 侧：allocate/relay 配额（`user-quota`/`total-quota`/`max-bps`）、peer 白黑名单/loopback/multicast peer 配置、TURN REST 与静态用户互斥 | 属 TURN/中继范围；本仓 TURN 已有自己的配额与 peer 安全策略（`docs/book/src/turn.md:29-44`、`src/turn.rs:3197-3315`）；按任务要求只做边界标注。 |
| coturn 的 `PADDING` 按 MTU 补齐策略（若与 rstun 回显不同） | rstun 已明确登记为“有意偏离 SHOULD”（`docs/book/src/nat-discovery.md:94-100`），不是遗漏；coturn 对应行为未实测，标待验证。 |

### 3.3 待验证 / 证据不足清单

1. **Binding over TLS/DTLS 的端到端行为未被专门测试覆盖**：源码路径确认 `decide_guarded` 在 `serve_turn_stream`（`src/main.rs:3892`）和 DTLS 循环（`src/main.rs:4771`）被调用，但现有测试未直接断言 TLS/DTLS 上的 Binding 响应（`src/turn/tests.rs` 只覆盖 TURN 状态机/流分帧辅助）。若要把该项从“源码确认”升级为“已支持”，需补 TLS/DTLS Binding 测试或 lab 探测。
2. **coturn master 未在本地运行**：master 选项（`--software-attribute` 默认关、`--rfc5780` 默认关、`--no-rfc5780` deprecated、`--unauthorized-ratelimit`、`--stateless-nonce*`、`--include-reason-string`、`--udp/tcp-alternate-server`、`--respond-http-unsupported`）仅按官方 master 文档 `d7b717e` 记录，未用 master 二进制验证；本机运行时证据全部来自 `coturn 4.6.1-2`。
3. **coturn `--mobility` 的具体线上行为/属性未验证**：官方资料仅一行描述，无细节；rstun 侧无对应实现已确认（grep 无 mobility 代码）。
4. **coturn TLS/DTLS 上的 STUN Binding 运行时未实测**：仅依据官方文档（4.6.1/master）记录 TLS/DTLS 端点与 ALPN；未在本机为 `turnserver 4.6.1` 配置证书起 TLS/DTLS 做 Binding 探测。
5. **coturn `PADDING` 响应长度策略未实测**：官方 README/man 未逐条说明响应侧是否按 MTU 补齐；rstun 的“回显长度”已知且有意登记。
6. **coturn Prometheus 指标集与标签未逐项比对**：仅确认 `--prometheus` 存在（4.6.1 man，端口 9641 `/metrics`、`/` 健康）；不影响 STUN 侧结论。
7. **rstun 文档与 coturn 的对照口径**：`docs/book/src/faq.md:17`、`docs/book/src/auth.md:70` 写“开 `--realm` 后无凭据 ICE 会 401（与 coturn 一致）”；实测 coturn 4.6.1 需要 `--secure-stun` 才会这样（不加时匿名 Binding 200）。这是文档精度问题，不是 rstun 代码错误；建议 RFC 侧/后续文档任务修正措辞（本研究不改文件）。
8. **rstun 默认响应 vs coturn 4.6.1 默认响应**：实测 4.6.1 默认带 `MAPPED-ADDRESS` 和 `RESPONSE-ORIGIN`（加 `SOFTWARE`），而 master 文档显示默认已改为 `stun-backward-compatibility` 关 / `--rfc5780` 关（`RESPONSE-ORIGIN` 是否仍默认由 `response-origin-only-with-rfc5780` 控制，master 文档未列该选项，**待验证**）。rstun 默认是最小响应（`XOR-MAPPED-ADDRESS` + `SOFTWARE`，无 MAPPED/RESPONSE-ORIGIN），与 master 方向一致但与 4.6.1 默认字节不同；不构成缺口，但做互操作对照时应固定 coturn 版本/配置。

---

## 4. 与 RFC 侧研究的边界说明

本文件只做 **coturn STUN 侧能力/配置对照**，不重复 RFC 条款级审计：

- **不展开**：RFC 5389/8489 的逐属性编码、属性顺序规则、错误码语义、短期/长期认证公式、`MESSAGE-INTEGRITY-SHA256` / `PASSWORD-ALGORITHM(S)` / `USERHASH` / nonce cookie / security-feature 位的逐条合规分析；RFC 5780 的逐节（§5/§6/§7.x/§10）行为与安全考量；`PADDING` 响应长度 SHOULD 的合规裁决。这些归同任务 RFC 侧研究文档（`research/` 下 RFC 5389/8489 + RFC 5780 文档）。
- **本文件负责**：coturn 官方资料存在哪些 STUN 侧选项/行为（带版本/URL）、rstun 当前实现/文档/测试对它的支持状态（file:line / 测试名 / 命令）、哪些是 coturn 额外运维/产品能力（不算 STUN 缺口）、哪些是真实缺口与优先级。
- **交叉点**（RFC 侧可直接引用本文件证据，本文件不代替 RFC 判定）：
  - FINGERPRINT：coturn 有响应输出能力（本文件 §2.4），rstun 仅请求校验（`src/protocol.rs:763-826`）；RFC 5389 §8/§15.5、RFC 8489 §7/§14.7 已确认该机制为 optional/MAY，故定性为 coturn 对等 P2 可选，非 RFC MUST 缺口。
  - SOFTWARE：coturn 可隐藏（本文件 §2.4），rstun 始终带来（`src/protocol.rs:594-643`）；RFC 5389 对 SOFTWARE 的 SHOULD/可配置性由 RFC 侧判定。
  - RFC 5780 默认开启/关闭与 `RESPONSE-ORIGIN` 行为：本文件记录 coturn 4.6.1 vs master 差异；rstun 的 opt-in 与默认省略见 `docs/book/src/nat-discovery.md` / `docs/book/src/protocol.md`，RFC 合规性由 RFC 侧判定。
  - nonce 无状态/绑定范围：本文件只记录 coturn master `stateless-nonce` 与 rstun 设计相近（`src/auth.rs:734-780`）；RFC 8489 §9.2/§18.1 的具体缺失（已登记 `docs/book/src/protocol.md:159-163`）由 RFC 侧审计。

---

## 5. 来源清单与可复核证据

### 5.1 coturn 官方资料

| 来源 | 版本/日期 | 用途 |
| --- | --- | --- |
| `https://api.github.com/repos/coturn/coturn/commits/master` | commit `d7b717e96cacdda9a187702619c2935ba73228c7`，committer date `2026-12-20T00:39:10Z`（访问 2026-12-20） | 固定 master 快照 |
| `https://raw.githubusercontent.com/coturn/coturn/master/README.md` | master @ `d7b717e`；本地保存 `/tmp/opencode/coturn-README.md`（178 行） | 项目概览 |
| `https://raw.githubusercontent.com/coturn/coturn/master/README.turnserver` | master @ `d7b717e`；本地 `/tmp/opencode/coturn-README.turnserver`（1165 行） | master 选项手册（行号引用：`--software-attribute` 179-182、`--fingerprint` 184-186、`--include-reason-string` 189-192、`--secure-stun` 269-270、`--stun-only`/`--no-stun` 272-276、`--mobility` 287、`--alternate-server` 603-645、`--rfc5780`/`--no-rfc5780` 736-743、`--stun-backward-compatibility` 745-756、ALPN 1001-1008） |
| `https://raw.githubusercontent.com/coturn/coturn/master/examples/etc/turnserver.conf` | master @ `d7b717e`；本地 `/tmp/opencode/coturn-turnserver.conf`（1025 行） | master 配置项说明（监听 `1-110`、TLS/DTLS/`alt-listening-port` 14-46、认证/`use-auth-secret` 245-380、`stale-nonce` 565-575、`alternate-server` 700-767、`stun-only`/`no-software-attribute`/`no-stun`/loopback/multicast/secure-stun/mobility 769-855、`rfc5780`/`stun-backward-compatibility`/`rfc3489-compatibility` 962-996、`unauthorized-ratelimit` 258-267、`stateless-nonce` 269-295、`include-reason-string`/`respond-http-unsupported` 1000-1025） |
| 本机 `coturn 4.6.1-2` 官方包 | `dpkg -l` 显示 `coturn 4.6.1-2 amd64`；`/usr/share/doc/coturn/README.turnserver.gz`（`zcat` 读取）；`/usr/share/doc/coturn/examples/etc/turnserver.conf`；`man turnserver`（`/usr/share/man/man1/turnserver.1.gz`） | 4.6.1 发布版选项/默认值（`--no-software-attribute`、`--no-rfc5780`、`--response-origin-only-with-rfc5780`、`--no-stun-backward-compatibility`、`--secure-stun`、`--stun-only`、`--no-stun`、`--stale-nonce`、`--fingerprint`、`--mobility`、`--allow-loopback-peers`、`--no-multicast-peers`、`--alternate-server`、`--prometheus`、`--no-udp/--no-tcp/--no-tls/--no-dtls` 等） |

### 5.2 本机 coturn 4.6.1 运行时探测（只读临时进程，端口 34791–34798）

探针（`/tmp/opencode/stun_probe.py`）发送 20 字节 Binding Request（可选带正确 CRC 的 FINGERPRINT `0x8028`），打印响应类型/属性；`turnserver -n --log-file=stdout --no-cli --no-tls --no-dtls --listening-port=<port> --listening-ip=127.0.0.1 ...` 启动。

| 配置 | 观测结果 |
| --- | --- |
| 默认（无额外 flag） | `0x0101`，属性：`XOR-MAPPED-ADDRESS`、`MAPPED-ADDRESS`（0x0001）、`RESPONSE-ORIGIN`（0x802b）、`SOFTWARE=Coturn-4.6.1 'Gorst'` |
| `--fingerprint` + 请求带 FINGERPRINT | `0x0101`，额外 `FINGERPRINT`（0x8028，4 字节） |
| `--fingerprint` + 请求**不带** FINGERPRINT | 仍返回 `FINGERPRINT`（0x8028），说明 4.6.1 响应侧会主动加 |
| `--no-software-attribute` | `0x0101`，无 `SOFTWARE`（56 字节） |
| `--lt-cred-mech --realm=example.org --user=u:p`（**不加** `--secure-stun`） | 匿名 Binding 仍 `0x0101`（80 字节，匿名允许） |
| 同上 + `--secure-stun` | 匿名 Binding 得 `0x0111` + `ERROR-CODE 401 Unauthorized` + `NONCE` + `REALM` + `SOFTWARE`（100 字节） |
| `--alternate-server=192.0.2.9:3478` | Binding 仍 `0x0101`（不重定向 Binding；文档说 300 用在 ALLOCATE） |
| `--no-stun` | Binding 请求超时（无响应） |

> 说明：这些是 4.6.1 运行时证据；master 默认/新选项未在本地运行验证（见 §3.3）。

### 5.3 本仓文件 / 行号证据

- `README.md:17-31`（范围声明与“不做”）、`README.md:58-60`（默认响应摘要）、`README.md:205-285`（运维面 `/healthz` `/metrics`）、`README.md:530+`（测试口径）
- `docs/book/src/protocol.md:13-38`（请求→响应表）、`55-60`（RFC 子集）、`62-75`（错误码矩阵）、`77-99`（420 已知属性）、`100-140`（fingerprint/alternate/500）、`141-170`（未实现（有意））
- `docs/book/src/auth.md:3-8`（默认关闭/配置凭据即保护 Binding）、`10-16`（短期）、`18-55`（长期/401/438/nonce/SHA256/USERHASH）、`58-74`（放大面/影响；含 70 行 coturn 对照口径）
- `docs/book/src/nat-discovery.md:18-42`（`--alt-listen`/`--alt-port`/多地址）、`44-92`（四 socket/CHANGE-REQUEST/RESPONSE-PORT/PADDING）、`94-100`（PADDING 有意偏离）、`119-207`（联邦/部署）
- `docs/book/src/rate-limit.md:20-32`（参数默认）、`43-55`（判定顺序）、`70-137`（反射防护）、`165-181`（误伤排查/局限）
- `docs/book/src/turn.md:1-44`（TURN 契约/鉴权/配额/TLS/DTLS/REST/防回环）、`61-63`（TLS/DTLS 独立端口、无 ALPN/嗅探）、`236-259`（与 coturn 差异）
- `docs/book/src/faq.md:15-18`（开 realm 后 ICE 401 的“coturn 同”口径）
- `docs/book/src/cli.md:37-60`（监听/alt 参数）、`62-120`（`--tcp`/`--mapped-address`/`--check-fingerprint`/`--alternate-server`/限速/反射）、`126-163`（鉴权/健康端点）、`166-206`（`--turn`/`--turn-tls-listen`/`--turn-dtls-listen`/`--tls-*`）
- `contrib/README.md:1-25`（运维端点默认、host 网络/健康检查前提）、`30-35`（Helm/清单概览）、`80-140`（多实例/联邦约束）
- `script/lab/README.md:5-28`（lab 夹具与脚本表）、`65-80`（抗滥用 10 组）、`180`（RFC5780 回包源判据）
- `docs/interop-matrix.md:1-30`（4.6.1 互操作背景）、`90`（C2：coturn 4.6.1 `SOFTWARE=Coturn-4.6.1 'Gorst'`）

### 5.4 本仓源码与测试证据

| 主题 | 源码位置 | 测试 / 命令 |
| --- | --- | --- |
| CLI / 监听 / 传输 / 开关 | `src/main.rs:160-230`（`Args`：listen/v6/alt/tcp/mapped/fingerprint/alternate/verbose/rate…）、`src/main.rs:1275-1371`（`build_turn`：TLS/DTLS/rest 依赖 turn 与长期凭据）、`src/main.rs:1937-2026`（绑定 TLS/DTLS/UDP/TCP 监听） | `target/debug/rstun --version` → `rstun 26.410.110`（构建时版本串滞后；`Cargo.toml` 为 `26.410.111`，源码行为一致）；`cargo test --bin rstun plain_response_bytes_are_frozen --quiet` → `1 passed; 0 failed; 339 filtered out` |
| Binding 决策/顺序 | `src/main.rs:2381-2560`（`decide`：方法检查、`--alternate-server`、认证、420、PADDING/RESPONSE-PORT、响应组装）、`src/main.rs:2627-2716`（`decide_guarded`：fingerprint → reflect → decide）、`src/main.rs:2738-2860`（反射防护） | `udp_binding_request_gets_its_own_address_back` (`5145`)、`tcp_binding_request_gets_its_own_address_back` (`5202`)、`non_binding_request_gets_bad_request` (`5252`)、`indication_is_ignored` (`5285`)、`unknown_comprehension_required_attribute_gets_a_420` (`6114`)、`unknown_attributes_only_apply_to_binding_requests` (`6144`)、`ice_and_auth_attributes_still_get_a_binding_response` (`6183`) |
| FINGERPRINT | `src/protocol.rs:131-153,594-643,734-826`（校验实现/值公式；响应构造无 FP）、`src/main.rs:211-220,2667-2716` | `protocol::tests::fingerprint_verdict_covers_absent_valid_mismatch_and_position` (`src/protocol.rs:1638`)、`fingerprint_value_is_the_rfc_xor_of_the_crc` (`1703`)、`fingerprint_check_is_off_and_the_action_needs_it` (`src/main.rs:7481`)、`fingerprint_five_states_over_udp` (`7514`) |
| SOFTWARE | `src/main.rs:1763`（版本串）、`src/main.rs:2325-2359`（`answer_software`：仅反射防护小探针省略）、`src/main.rs:2551`（传入响应）、`src/protocol.rs:625-627` | `software_is_dropped_only_for_small_redirect_probes` (`src/main.rs:6774`)、`plain_response_bytes_are_frozen` (`src/protocol.rs:1214`) |
| 鉴权（短期/长期/RFC8489/REST/nonce） | `src/auth.rs:1-27`（范围/有意限制）、`src/auth.rs:390-515`（`verify`/REST 优先）、`src/auth.rs:541-579`（`verify_rest`）、`src/auth.rs:660-780`（401/438/nonce）、`src/auth.rs:60`（默认 3600s）、`src/main.rs:1190-1266`（`build_auth`） | `auth::tests::rest_password_matches_coturn_use_auth_secret` (`1367`)、`rest_credentials_verify_expire_and_do_not_need_a_stored_user` (`1431`)、`rfc5769_long_term_vector_verifies` (`1255`)、`nonce_round_trip_is_bound_to_expiry_and_client` (`1277`)、`long_term_401_carries_realm_nonce_and_algorithms_then_the_answer_is_signed` (`src/main.rs:8828`)、`wrong_password_gets_401` (`8908`)、`expired_nonce_gets_438_with_a_fresh_nonce` (`8992`)、`missing_long_term_attributes_are_400_while_wrong_values_are_401` (`9064`)、`sha256_algorithm_and_userhash_authenticate` (`9240`)、`require_sha256_rejects_md5_credentials` (`9364`)、`short_term_answers_400_without_credentials_and_401_for_a_bad_password` (`9443`)、`auth_makes_the_reflection_estimate_cover_the_401` (`9152`) |
| RFC 5780 | `src/rfc5780.rs:55-152`（`Plan::from_cli`/四 socket/TCP 两监听）、`src/protocol.rs:97-108,137-140,1873-2120`（属性/解析）、`src/main.rs:2410-2426`（重定向前置）、`src/main.rs:2490-2540`（PADDING 组合 400 / 路由） | `rfc5780` 单测：`src/rfc5780.rs:323-661`（`the_four_sockets...`、`change_request_flips...`、`default_alt_port_is_the_listen_port_plus_one`、 federation tests）；服务测试 `rfc5780_answers_with_origin_and_other_address` (`5321`)、`rfc5780_change_port...` (`5343`)、`rfc5780_change_ip...` (`5369`)、`rfc5780_change_both...` (`5394`)、`rfc5780_entering_on_the_other_address_still_reports_a_useful_pair` (`5419`)、`primary_socket_serves_all_three_change_request_combinations` (`5585`)、`udp_padding_is_echoed_back_with_the_same_length` (`6278`)、`udp_response_port_delivers_to_the_named_port` (`6302`)、`udp_response_port_with_padding_gets_a_400` (`6381`)、`response_port_is_udp_only` (`6411`)、`federated_rfc5780_ring_answers_all_paths_and_peer_down_is_500` (`9747`)。**RFC 合规三处缺口（缺 MAPPED-ADDRESS / 无备用地址 CHANGE-REQUEST 未回 420 / TCP OTHER-ADDRESS 不可达）见 RFC 侧报告 P1** |
| 300 / 500 / 420 | `src/protocol.rs:705-732,828-940`、`src/main.rs:2393-2426,2476-2500` | `alternate_server_answers_every_binding_with_300` (`src/main.rs:7593`)、`alternate_server_keeps_400_for_other_methods_and_takes_the_first_address` (`7632`)、`server_error_mapping_only_covers_internal_failures` (`7704`)、`server_error_answer_is_forty_bytes_with_the_transaction_id` (`7738`)、`unknown_attribute_response_is_a_420_with_a_two_byte_per_type_list` (`src/protocol.rs:1392`) |
| TLS/DTLS 与 Binding 回退 | `src/main.rs:1275-1371`（需 `--turn`/long-term）、`1937-2010`（监听）、`3880-3900`（TLS 流回退 `decide_guarded`）、`4760-4779`（DTLS 回退） | 未找到专门 Binding-over-TLS/DTLS 测试（见 §3.3）；`tls_flags_need_certificate_material` (`8162`)、`cert_poll_needs_a_secure_listener...` (`8248`)、`build_without_dtls_refuses_dtls_listeners_with_the_feature_name` (`8366`) 仅覆盖配置校验；TURN TLS/DTLS lab：`script/lab/rstun-turn.sh --tls/--dtls`（`script/lab/README.md:41-55`） |
| 限速/反射防护 | `src/limit.rs`、`src/main.rs:2627-2860`、`docs/book/src/rate-limit.md` | `rate_limit_drops_the_flooding_source_and_spares_another` (`7228`)、`max_inflight_actually_drops_udp_datagrams` (`7298`)、`deny_list_refuses_one_source_without_touching_the_other` (`7365`)、`reflect_defaults_let_a_real_rfc5780_probe_through` (`6687`)、`the_guard_actually_rejects_a_padded_redirect_probe` (`6859`)、`reflection_guard_drops_when_even_a_400_would_amplify` (`6985`)、`padding_plus_response_port_refusal_goes_through_the_guard` (`7009`)、`src/limit.rs:849-1343`；lab `script/lab/rstun-abuse.sh`（`script/lab/README.md:65-80`） |
| TURN peer 安全（边界） | `src/turn.rs:3197-3315`（`check_peers`/`is_own_endpoint`/`loopback_peers_allowed`）、`docs/book/src/turn.md:35` | `family_and_loopback_peers_are_refused` (`src/turn/tests.rs:864`)、`wildcard_listener_rejects_loopback_peers` (`2095`) |
| 运维端点 | `src/ops.rs`、`README.md:205-285`、`docs/book/src/cli.md:152-163` | `src/ops.rs:1568-1742`（`health_is_ok_while_every_listener_runs`、`metrics_text_carries_help_type_and_fixed_label_sets`、`serves_healthz_and_metrics_over_tcp` 等） |

### 5.5 复现命令（只读）

```bash
# rstun 版本与默认冻结测试（本次实际执行）
cd /data/project/rstun
./target/debug/rstun --version
# target/debug/rstun --version
# rstun 26.410.110（构建时版本串；Cargo.toml 已为 26.410.111，源码行为一致）
cargo test --bin rstun plain_response_bytes_are_frozen --quiet
# running 1 test / test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 339 filtered out; finished in 0.00s

# 获取 coturn master 资料（本次实际执行，文件落 /tmp/opencode）
curl -sSL https://api.github.com/repos/coturn/coturn/commits/master
curl -sSL -o /tmp/opencode/coturn-README.md https://raw.githubusercontent.com/coturn/coturn/master/README.md
curl -sSL -o /tmp/opencode/coturn-README.turnserver https://raw.githubusercontent.com/coturn/coturn/master/README.turnserver
curl -sSL -o /tmp/opencode/coturn-turnserver.conf https://raw.githubusercontent.com/coturn/coturn/master/examples/etc/turnserver.conf

# 本地 4.6.1 官方文档/man（只读）
dpkg -l | grep -i coturn                 # ii coturn 4.6.1-2
zcat /usr/share/doc/coturn/README.turnserver.gz | less
man turnserver
```

---

## 6. 结论与后续建议（仅研究输出）

1. **不建议把 coturn 的 TURN/多租户/数据库/ACME/Web-Admin/CLI 等产品能力混入 STUN 缺口**：本仓 `README.md:17-31` 已声明其为非目标；本次盘点只在需评估定位时以 `P2/P3` 标注。
2. **若继续做“STUN 标准/互操作对齐”小任务，优先候选**：
   - `FINGERPRINT` 响应输出（请求侧已具备，响应侧缺失，coturn 有明确开关；P2 可选/coturn 对等，RFC 5389 §8/§15.5、RFC 8489 §7/§14.7 为 optional/MAY）；
   - `SOFTWARE` 关闭/隐藏开关（coturn 4.6.1 有 `--no-software-attribute`，master 已默认关闭；rstun 当前无开关且与 byte-freeze 测试交互需采用 opt-in 设计）；
   - 为现有 `--turn-tls-listen`/`--turn-dtls-listen` 路径补一条 Binding-over-TLS/DTLS 测试（先把“部分支持/源码确认”升级为“已支持”）。
3. **中间优先级（看定位）**：`secure-stun` 解耦（匿名 STUN + 认证 TURN）、STUN-only over TLS/DTLS + ALPN。
4. **暂不做/待验证**：`--no-stun`/发送开关、`--alternate-server` 多目标/分传输/TURN ALLOCATE 语义、`--mobility`、OAuth、RFC3489 兼容、peer 白黑名单/配额等（非 STUN 或低需求）。
5. **文档修正候选（非本任务实施）**：`docs/book/src/auth.md:70` 与 `docs/book/src/faq.md:17` 的 coturn 对照措辞（需注明 coturn 默认匿名 + 需 `--secure-stun`）。
