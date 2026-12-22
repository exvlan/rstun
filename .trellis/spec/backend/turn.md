# TURN 契约（RFC 8656 中继：T1 UDP/TCP + T2 TLS/DTLS/REST/带宽）

> 来源：2026-11-20 `rstun-turn-udp` 冷复核。三个阻塞项（441 / 通配监听防回环 / permission
> 容量绕过）与两项 RFC 对齐（Refresh 缺 LIFETIME、容量超限 508）已修复。任何改动
> `src/turn.rs`、TURN 请求分流、`--turn` 配置或 TURN 指标的提交都必须满足本文。

## 1. Scope / Trigger

- 修改 `src/turn.rs`、`main.rs` 的 TURN 分流（UDP/TCP）、`--turn` 相关 flag、`rstun_turn_*`；
- 新增 TURN 方法/属性/错误码、修改 allocation/permission/channel TTL 或配额语义；
- 任何会改变「`--turn` 关闭时字节」的改动。

## 2. Signatures（可执行契约）

| 项 | 契约 |
| --- | --- |
| 5 元组 | `(client SocketAddr, client transport, server SocketAddr)`；relay 恒为 UDP |
| `Allocate` 幂等 | **同一 transaction id** 的重传 → `200` + 原 `XOR-RELAYED-ADDRESS`/`LIFETIME`；**新 tid → `437`** |
| `Allocate` 换用户 | 5 元组命中但 `allocation.username != identity.username` → **`441`**；不得读/改他人 allocation |
| `Refresh` 生命周期 | 缺 `LIFETIME` → 服务端默认（600s，§8.2）；`LIFETIME=0` → 立即释放；未知 allocation → `437` |
| `REQUESTED-ADDRESS-FAMILY` (0x0017) | 4 字节 `family | reserved`；**reserved 24 位必须忽略**；`Allocate`：族与 `relay_ip` 一致 → `200`；不一致或族值非 `0x01`/`0x02` → **`440`**（计 `rejected_family`）；长度 ≠ 4 → **`400`**；`Refresh`：族与该 allocation 的 relay 族**不匹配 → `443`**（§8.2 MUST，计 `rejected_family`）、匹配 → 正常续期、长度 ≠ 4 → `400`；`RESERVATION-TOKEN` 与 `EVEN-PORT` **或 RAF** 互斥 → **`400`**，且**步骤 5 先于步骤 7**（异族 token 也是 400，coturn 同）；`ADDITIONAL-ADDRESS-FAMILY` (0x8000) 未实现（comprehension-optional，忽略）⇒ §7.2 **步骤 6**（RAF+AAF → 400）**不生效**，记账于 `docs/book/src/turn.md` |
| `DONT-FRAGMENT` (0x001A) | **平台**：`DONT_FRAGMENT_SUPPORTED = cfg!(any(target_os="linux","macos","ios"))` —— 只有 `set_dont_fragment` 真实现的三个平台为真；Windows 与其它 unix（FreeBSD 等）为假 ⇒ `0x001A` 保持未知 comprehension-required → **`420`** + `UNKNOWN-ATTRIBUTES=[0x001A]`（§7.2 步骤 4 允许）；编译期断言禁止该常量为真而实现缺失。**支持平台的行为**（§18.9）：`Allocate` 带它 → relay socket 置 DF（Linux `IPPROTO_IP/IP_MTU_DISCOVER`=`IP_PMTUDISC_DO`，IPv6 socket 用 `IPV6_MTU_DISCOVER`；macOS/iOS `IP_DONTFRAG`/`IPV6_DONTFRAG`），**整个 allocation 生命周期有效**；长度 ≠ 0 → **`400`**；`setsockopt` 失败 → **`500 Server Error`** + 计 `rejected_df` + 端口归还池。`Send` indication 带它 → **仅该报文**置位，发送后恢复 `IP_PMTUDISC_WANT`（Linux）/`0`（macOS），切换在同一 allocation 的互斥锁内（并发**带 DF 的** `Send` 不得看到彼此的临时状态；不带 DF 的 `Send`/`ChannelData` 不取锁，见下方「已知限制」）；**置位失败 → 丢弃该 indication**（§11.2 原文：视为未知 comprehension-required 属性，「and thus the Send indication is discarded」）+ 计 `rejected_df`，**不得**降级为「不置位但照常转发」；属性长度 ≠ 0 → 同样丢弃 + 计 `rejected_df`（indication 无错误响应）。`ChannelData` 无属性位 ⇒ 沿用 allocation 级设置。`cfg(unix)` 之外不得引用 `libc`。**已知限制（并发窗口）**：`df_lock` 只被**带 DF 的 `Send`** 持有 —— 不带 DF 的 `Send` 与 `ChannelData` 不取锁（数据面零锁开销），因此同一 allocation 上「DF-Send 置位窗口」与普通发包并发时，普通报文可能被短暂带上 DF；后果仅限「该报文超过路径 MTU 时被丢」，不跨 allocation、不改变协议语义。取锁范围**不得**说成「所有外包发互斥」 |
| 依赖 | `[target.'cfg(unix)'.dependencies] libc = "0.2"` 是 DF 的**唯一**新增直接依赖（不得引 `nix`/`rustix`）；直接依赖计数 unix 口径 **10（lean）/ 15（full）**，Windows 9/14；`script/ci/gen-sbom.sh` 的 `EXPECTED_DIRECT` 必须同步。`x509-parser`（optional，仅 `tls`；当前 0.18）是证书到期 gauge 的唯一新增直接依赖（已在 lock，不得引 `notify`/`inotify`）|
| 他人 allocation | `Refresh` / `CreatePermission` / `ChannelBind` 命中他人 allocation → **`441`**；他人 `LIFETIME=0` 不删除 |
| permission 容量 | `--permission-limit`（默认 10）；一条请求里多个 `XOR-PEER-ADDRESS` **先全量校验再写入**，超限 → **`508`** 且零生效 |
| channel 容量 | `ChannelBind` 的隐式 permission 占用同一上限，超限 → **`508`** |
| 403 语义 | 只用于「地址本身被禁」：unspecified / multicast / **广播** / 本进程监听地址 / 自身 relay / loopback peer（见 §4） |
| 地址归一化 | 先做 `Ipv6Addr::to_ipv4_mapped()` 归一，再跑四类判定（否则 `::ffff:127.0.0.1` 会跳过全部检查）|
| `--allocation-lifetime` | **同时**是「缺省授予值」与「上限」：缺省 / `< 600` → 600；`> cap` → cap（`--allocation-lifetime 2` 用于回收测试）。help 与本节口径一致 |
| `ChannelData` | UDP 声明长度 > 实际报文 → 静默丢弃（不转发截断内容）；TCP 按 4 字节对齐；未命中通道静默丢弃 |
| 成功响应 | 均带 `SOFTWARE`（§14.10 SHOULD）并按 RFC 8489 §9.2.4 单一完整性属性规则签名（legacy 无 `PASSWORD-*` → `MESSAGE-INTEGRITY`，显式合法协商 → `MESSAGE-INTEGRITY-SHA256`）；401/438 不带 SOFTWARE |
| TCP 写队列 | **有界**（`TCP_SINK_CAPACITY = 64`）+ `try_send`；溢出丢 relayed 数据，不无界增长 |
| TTL | permission 5 分钟、channel 10 分钟、allocation 600s（受 `--allocation-lifetime` 上限约束）；1s 扫描回收 |
| 指标 | `rstun_turn_allocations`、`rstun_turn_bytes_total{direction}`、`rstun_turn_allocations_total{result}`、`rstun_turn_rejected_total{reason=quota\|ports\|family\|loopback\|df\|tcp_connect\|tcp_bind\|tcp_send\|tcp_buffer\|tcp_quota}`、`rstun_turn_tcp_connections{state=pending\|bound}`；仅 `--turn` 输出 |
| RFC 6062 开关 | `--turn-tcp-relay` **默认关**；关时 `REQUESTED-TRANSPORT=6` 仍 `442`、`Connect`/`ConnectionBind` 不是 TURN 方法（仍 400），默认路径字节冻结不变 |

## 3. 判定顺序（四个 request 方法）

```
准入（限速/在途）→ 鉴权（401/438/400）→ 420（未知 comprehension-required）
→ 5 元组查表（无 → 437）
→ 用户名比对（不同 → 441）
→ 方法特定校验（400/442/440/443/508；其中 RAF 族比对在 `egress_ip` **与 §7.2 步骤 5（`EVEN-PORT`/`RESERVATION-TOKEN` 互斥）之后** —— 异族 token 也是 400）
→ 写入 → 200（签名 + SOFTWARE）
```

`Allocate` 额外在「5 元组查表」命中后先比用户（441）、再比 tid（437）、最后才幂等 200。

> **有意偏离（SHOULD）**：RFC 8656 §6.1 建议失败响应也带 `SOFTWARE`；本实现只在成功响应带
> （401/438 复用 STUN 的共享函数，加进去会破坏「默认关闭字节冻结」）。要补时只能加在 `--turn` 分支。

## 4. 防回环（`is_own_endpoint`）

一律拒绝（先做 IPv4-mapped 归一）：`is_unspecified()`、`is_multicast()`、**`is_broadcast()`**、
与任一已绑定监听地址相等、与请求到达的 socket 相等、与该 allocation 自身 relay 相等；
以及**通配监听下的宿主自身地址**：若 peer 端口是本进程某个监听端口，且 `egress_ip(local, peer) == peer.ip()`
（内核去往该地址会从它自己发出），即判定为本机地址。

**loopback peer**：仅当请求到达的 socket `local.ip().is_loopback()` 时允许（本地开发/测试与
`turnutils_uclient -y` 矩阵）；通配 `0.0.0.0` 或公网监听下一律拒绝 —— 这是通配下
`peer = 127.0.0.1:<监听端口>` 的唯一拦截点。

**允许**其它 allocation 的 relay 地址（同进程 client-to-client 是标准路径）。

**已知盲区**：只拒绝「本进程监听端口」上的宿主地址。宿主在**其它端口**上的服务不在判定范围
（PRD 的范围是「本服务自身监听地址」）；枚举全部接口属另一件事（接口枚举=新依赖），不得悄悄引入。

## 5. Tests Required（断言点）

1. 同一 5 元组换用户：`Refresh` / `CreatePermission` / `LIFETIME=0` 三个都 `441`，allocation 仍在。
2. `--listen 0.0.0.0:0` 下对 `127.0.0.1:<listen-port>` 的 `CreatePermission` → `403`。
3. `--permission-limit 1` + 一条请求 2 个 peer → `508` 且**零生效**（随后单个 peer 成功）。
4. `Refresh` 不带 LIFETIME → 600（coturn 同）。
5. permission/channel 容量超限 → `508`（不是 403）。
6. 新 tid 重复 `Allocate` → `437`；同 tid 重传 → 200 且 relay 不变。
7. 长度撒谎的 UDP `ChannelData` → peer 收不到。
8. 成功响应含 `SOFTWARE`（Allocate/Refresh/CreatePermission/ChannelBind）。
9. 不配 `--turn`：3 组配置 × 17 请求与 `FROZEN_BASE`（默认 `231bdaa`，P1 的 CHANGE-REQUEST 420 变更之后）逐字节一致。
10. `REQUESTED-ADDRESS-FAMILY` 四态：族匹配（+ reserved 非零）→ `200`；IPv4 客户端请求
    `0x02` → `440` 且 `active()==0`、`rejected_family` 增长；长度 3 → `400`；族值 `0x03`
    → `440`；`RESERVATION-TOKEN` + RAF **两种族（0x01/0x02）都** → `400`（步骤 5 先于
    步骤 7）；`Refresh`：RAF `0x02`（IPv4 分配）→ **`443`** 且 allocation 存活（含
    `LIFETIME=0` 的异族请求也不得释放）、RAF `0x01` → `200` + 正常 LIFETIME、RAF 长度 3
    → `400`；lab `raf` 项用真 uclient 断言 `-X` 中继、`-x` → `error 440`。
11. `DONT-FRAGMENT`（0x001A）：
    - 支持平台（Linux/macOS/iOS）：`Allocate` 带 DF → `200`、allocation 标记 DF，且
      **`getsockopt` 回读 relay socket 为 `IP_PMTUDISC_DO`/`IP_DONTFRAG=1`**
      （`allocate_with_dont_fragment_sets_the_relay_socket`）；DF 长度 ≠ 0 → `400` 且零分配；
      `set_dont_fragment` 往返（set→DO、clear→WANT、IPv4 与 IPv6 各一遍：
      `set_dont_fragment_round_trips`）；`Send` 带 DF（allocation 未开）→ 转发成功、回读恢复
      `WANT`；**置位失败 → peer 收不到（丢弃）且 `rejected_df` 增长**；畸形 DF 的 `Send` →
      同样丢弃且 `rejected_df` 增长（`send_indication_dont_fragment_is_per_datagram`，
      失败分支用 `df_failure` 注入；两条断言都做过「改成转发 → 测试红」的反证）；
    - 不支持平台（Windows / FreeBSD 等）：`turn_unknown_attributes([0x001A]) == [0x001A]`，
      `Allocate` → `420` + `UNKNOWN-ATTRIBUTES=[0x001A]`；`DONT_FRAGMENT_SUPPORTED` 必须等于
      `cfg!(any(linux, macos, ios))`（`dont_fragment_support_matches_the_platforms_that_can_set_the_bit`
      与编译期 `const _: () = assert!(!DONT_FRAGMENT_SUPPORTED)`）；
    - lab `df` 项：`uclient -g` 必须中继（旧行为 `error 420`）、中继字节 > 0、`rejected_df` 可读；
      `tcpdump -i lo` 的 `flags [DF]` **只是记录性证据**（Linux 默认 `IP_PMTUDISC_WANT` 本来就置
      DF），判别性证据是上面的 `getsockopt` 回读；
    - lab `ipv6relay` 项：`--listen [::1]` + IPv6 客户端 → `XOR-RELAYED-ADDRESS` 是 IPv6、
      `Send`/`Data`/`ChannelData` 双向字节 > 0；无 `::1` 时 SKIP（不算通过）。

外部对照：`script/lab/rstun-turn.sh` 的 `wrong-user` / `lifecycle` / `relay` / `coturn` 项用同一
探针分别对 rstun 与本地 `turnserver` 跑，输出应逐行一致（唯一允许差异：coturn 在
`LIFETIME=0` 后会把 allocation「复活」，rstun 按 RFC 回 437）。

**字节冻结口径**

- 默认关闭（无 `--turn`）由 lab `frozen` 项（3 配置 × 17 请求）对照 `FROZEN_BASE`。
  基线二进制用 `RSTUN_BUILD_VERSION=<当前二进制的版本串>` 重建，因此**版本号 bump 不会让
  frozen 假红**，基线不必随发版挪动；只有想换对照点时才改 `script/lab/rstun-turn.sh` 里的
  默认值（当前 `231bdaa`，即 P1 把无 alternate 计划的 UDP `CHANGE-REQUEST` 改为
  `420 + UNKNOWN-ATTRIBUTES(0x0003)` 之后的基线；更早的 `cad4fa2` 早于该有意变更）。
- TURN 侧**不设**「不带 RAF 的请求」的字节对照：RAF 缺失走 `Ok(None)` 分支，不进入任何族
  比较/拒绝路径；由 `requested_address_family_parsing` 的 `Ok(None)` 与
  `requested_address_family_selects_the_relay_family` 中「无/匹配 RAF → 200」隐含保证。
  将来若给 TURN 加字节冻结，应按 `--turn` + 固定 transaction id 增补一组。

## 5a. RFC 6062 契约（`--turn-tcp-relay`，出站 + 被动）

| 项 | 契约 |
| --- | --- |
| 范围 | **两半都做**：出站 `Allocate(TCP)` + `Connect` + `ConnectionBind`，以及被动模式 `ConnectionAttempt`（§5.3，peer 主动连入 relay）。两半由 `script/lab/rstun-turn-probe.py` 的 `tcp-relay` / `tcp-relay-passive` 覆盖；coturn 4.6.1 `turnutils_uclient -T/-P` 在新 TCP 数据连接复用控制 nonce、遇源 `IP:port` 绑定的 `401` 不重试并挂起/刷日志，**不作为判据** |
| `Allocate` TCP | 控制面必须 TCP/TLS（UDP/DTLS → `400`）；带 `DONT-FRAGMENT`/`EVEN-PORT`/`RESERVATION-TOKEN` → `400`（**与平台无关**：420 gate 对「`Allocate` + `REQUESTED-TRANSPORT=6`」把 `0x001A` 视为已知，Windows 也不得回 420；UDP Allocate + DF 在 Windows 仍按 §7.2 步骤 4 回 420）；成功 `200` + TCP `XOR-RELAYED-ADDRESS` + `XOR-MAPPED-ADDRESS` + `LIFETIME` + `SOFTWARE`，**无 `CONNECTION-ID`**；`Refresh`/`LIFETIME` 语义同 UDP |
| 端口池 | `used_tcp_ports` 独立于 UDP 池；listener 以 `SO_REUSEPORT` 绑定（`Connect` 从该地址出站）；「出站源端口 = relay 端口」只在 `RELAY_SOURCE_PORT_BOUND`（`cfg!(unix)`）成立，Windows 回退临时源端口 —— 实现与测试共用该常量，不得另写平台判断 |
| `Connect` | 无 allocation / 非 TCP allocation → `437`；他人 allocation → `441`；缺/非法 `XOR-PEER-ADDRESS` → `400`；禁用地址 → `403`（含 family `443`）；重复 peer（connecting/pending/bound）→ `446`；出站失败/超时（`TCP_CONNECT_TIMEOUT = 30s`）→ `447`；每 allocation 数据连接上限 16 → `508` + `tcp_quota`；成功 `200` + `CONNECTION-ID`，**不带 `SOFTWARE`**（对齐 coturn）|
| **`ConnectionAttempt`（§5.3，被动）** | TCP allocation 创建后 spawn **accept 任务**（句柄在 `Allocation.accept_task`，`Drop` abort；**abort 是异步的**：`release_port` 先回池、listener 在任务被调度取消时才关闭 —— 断言按「**最终** `ss -ltn` 无残留」而不是「同步关闭」，lab/单测都用轮询）；accept 失败 → 只记日志 + 短退避，不通知客户端；peer **无 live permission** → accept 后立即关闭且**不发 indication**；有 permission → **先**插表（`Pending`，`expires_at = now + TCP_BIND_TIMEOUT`）**再**发 indication；attribute 集固定 `CONNECTION-ID` + `XOR-PEER-ADDRESS` + `SOFTWARE`，**无 `MESSAGE-INTEGRITY`（indication）也无 `FINGERPRINT`**（与本服务的 `Data` indication 一致）；indication 送不出去（控制连接已死或队列满）→ 关闭该入站连接 + `tcp_send`（不占 30s 窗口）；配额满（16）→ 关连接 + `tcp_quota`（入站无请求可回 `508`）。入站与出站**共用**同一张 `CONNECTION-ID` 表、同一 16 条上限、同一 64 KiB 预绑定缓冲与同一 `sweep` 回收 |
| `ConnectionBind` | 必须 stream 传输、新连接（该 5 元组无 allocation）、`CONNECTION_ID` 4 字节且指向 pending、同用户名、未过期；否则 `400` 且**发完响应再关连接**（401/438 挑战保留，不关）；成功后该连接裸字节，不再解析 STUN（**入站 pending 走同一路径，不改**）|
| 生命周期 | pending 30s 未 bind → 关闭（`sweep`）；`LIFETIME=0`/allocation 过期 → 关闭全部数据连接（**控制连接保留**，与 coturn 的差异）；任一方向干净 EOF 只半关闭，错误/stop 信号关双向 |
| 缓冲 | 预绑定 peer→client 最多 `TCP_PREBIND_BUFFER = 64 KiB`，超限关连接 + `tcp_buffer`；绑定后先刷缓冲再双向 copy |
| 其它方法 | `CreatePermission` 正常 `200`；`ChannelBind` → `400`；`Send`/`ChannelData` 丢弃 + `tcp_send` |
| 资源 | **出站**数据连接是 `serve_tcp` 收下的 accepted TCP 连接，占一个 `--max-inflight` 名额（写进文档）；**入站**（被动）连接由该 allocation 的 relay listener 在 `turn.rs` 内 accept，**不经过 `--max-inflight`**，只受每 allocation 16 条（`tcp_quota`）与 30s 未 bind 回收约束 |

### Tests Required（RFC 6062 断言点）

1. 出站全流程（`connection_bind_relays_raw_bytes_both_ways`、探针 `tcp-relay`、lab `tcprelay`）。
2. 被动正向（`inbound_peer_is_announced_with_a_connection_attempt_and_binds` + 探针
   `tcp-relay-passive`）：indication 的 method/class、`CONNECTION-ID`、`XOR-PEER-ADDRESS` 等于
   拨入 peer 的源地址、带 `SOFTWARE`、**无** `MESSAGE-INTEGRITY`；bind 后裸字节双向 + 预绑定字节先到。
3. 无 permission（`inbound_peer_without_permission_is_closed_without_an_attempt`）：连接被关、
   控制连接 300ms 内**没有**任何帧。
4. 配额（`inbound_connection_quota_closes_extra_peers`）：第 17 条被关、`tcp_quota` 增长、无 indication。
5. 预绑定溢出（`inbound_prebind_overflow_closes_and_counts`）：`tcp_buffer` 增长、随后 bind `400`。
6. 30s 未 bind（`inbound_pending_connection_expires_without_a_bind`）：`sweep` 关连接、`tcp_pending` 归零。
7. `LIFETIME=0`（`lifetime_zero_stops_the_inbound_accept_loop`）：入站连接被关、**relay 端口停止 accept**
   （轮询到「再连被拒」为止；abort 是异步的，不要断言同步关闭，也不要用「端口可重绑」顶替 ——
   `SO_REUSEPORT` 让重绑本来就成功）。
8. `ClientSink::Udp` 分支（`connection_attempt_can_go_out_over_a_datagram_sink`）：TCP allocation 的
   控制面只可能是 TCP/TLS（§5.1 步骤 2），故该分支直接从 helper 层测编码 + `send_to`。
9. lab `tcp-relay-passive`：探针断言数 ≥14、**不调用** `uclient -P/-T`（coturn 4.6.1 uclient
   在新建 TCP 数据连接复用控制 nonce，遇源端口绑定 `401` 不重试并挂起/刷日志）、结束后
   `ss -ltn` 在 relay 段无监听。
10. **测试隔离**：`tcp_relay_config()` 必须给每个 harness 独占 relay 端口段 —— relay listener 带
    `SO_REUSEPORT`，共用默认段时内核会把并发测试的 peer 轮转投递给别的实例（假红/竞态）。

## 5b. T2 契约（`turns:` / DTLS / REST / 带宽）

| 项 | 契约 |
| --- | --- |
| TLS | `--turn-tls-listen` + `--tls-cert`/`--tls-key`；材料在**启动时**解析，缺失/不可读/不配对 → exit 1（**不降级明文**）；TLS 与明文**不共用端口**；通告 ALPN **`stun.turn`**（RFC 7443：匹配则协商、无 ALPN 兼容握手、仅不匹配则握手失败）；独立 STUN TLS（`--stun-tls-listen`）另用 ALPN `stun.nat-discovery`，两者共享同一 cert/key 材料与热载槽位、各自持有按角色配置的 `ServerConfig`；握手 **5s** 超时，失败计数（退出日志 `handshake_failed`，仅 TURN 监听），日志不含证书内容 |
| DTLS | `--turn-dtls-listen` / `--stun-dtls-listen` + 同材料；DTLS **1.2**（`webrtc-dtls`）；**一个 datagram = 一个 STUN/TURN 消息或一个 `ChannelData`**（无 4 字节对齐）；5 元组 client transport = `ClientTransport::Dtls`；握手在每客户端任务里（5s），不阻塞 accept；**不协商 ALPN**（`webrtc-dtls 0.12` 无 ALPN API；STUN DTLS 与 TURN DTLS 保持专用端口，不新增依赖/不改上游） |
| DTLS 无 cookie（RFC 8489 §11） | 独立 STUN DTLS 与 TURN DTLS 在已建立会话内收到 `inspect_cookieless` 判定的无 cookie Request → 标准 header `500 Server Error`（MAGIC_COOKIE + 请求 bytes[8..20] + 请求 method，固定 40B；TURN DTLS 经 writer `try_send`，满则 `count_dropped(Udp)`）；无 cookie Indication 静默 `count_ignored(Udp)`；畸形/带 cookie 请求保持原路径；**`--rfc3489-compat` 绝不作用于 DTLS**；正常 TURN/Binding 语义与字节不变。**例外**：`--no-stun` 下 TURN DTLS 的无 cookie **Binding** Request 改为 `count_ignored(Udp)` 且不发 500，无 cookie TURN 方法仍发 500 |
| DTLS 私钥 | 必须 PKCS#8 + **ECDSA P-256 / Ed25519**（`webrtc-dtls` 的硬限制）；启动时明确报错，不得静默跳过 DTLS |
| **证书热加载** | `SIGHUP`（`cfg(unix)`，独立任务，不塞进 `wait_for_shutdown`）+ **文件轮询**（`(mtime,len)` 去重；间隔由 `--tls-cert-poll <秒>` 决定：**默认 30s**、`0` = **不启动轮询**、只认 `SIGHUP`、其它正整数 = 该间隔；Windows 无 `SIGHUP` ⇒ 轮询是唯一触发，`0` **启动即拒绝**）共用同一个 `reload`，该 reload **必须**调用 `load_secure_material`（不得另写校验）；成功后**一次** `Arc` swap 整个 `SharedMaterial`（角色配置 `tls_turn`/`tls_stun` 两份 `Arc<ServerConfig>` + DTLS `Config`），对 TURN 与独立 STUN 监听同时生效；失败后 1s 重试一次，两次都失败才计 failed 并保留旧材料；SIGHUP 立即重试，轮询只在 `(mtime,len)` 变化时解析。`--tls-cert-poll` 属 secure-material 组：给了却没有任何安全监听（`--turn-tls-listen` / `--turn-dtls-listen` / `--stun-tls-listen` / `--stun-dtls-listen`）→ 启动失败；lean 构建给出 → `` `tls` feature `` 错误。仅配置独立 STUN 安全监听时 reloader 同样启动。**启动时**打一行 `rstun: certificate reloader started poll=Some(30s)|None`（即 `?setup.poll` 的原值；SIGHUP 注册失败时按 `poll` 分支：`Some` → warn「falls back to polling」，`None` → error「不再自动轮换」），lab 用它断言 `0` 真的没装定时器（只等 4s 抓不到 30s 定时器的变异体：`setup.poll.or(Some(30s))` 必须让 `poll=None` 断言变红）。**生效范围**：新连接/新 DTLS 会话用新材料，已建立会话持旧材料（无重协商）；路径不可运行期修改。日志含路径与 mtime/notAfter，不含私钥。**`SIGHUP` 是稳定接口**：`--tls-cert-poll 0` 的部署（写文件 + 主动发信号）完全依赖它，移除/改名/语义变化按**破坏性变更**处理（CHANGELOG + 发版前通知）|
| **材料校验范围** | DTLS 的密钥规则**只在该次启动真的配了任一 DTLS 监听（`--turn-dtls-listen` 或 `--stun-dtls-listen`）时**才应用。只开 TLS 监听（TURN 或 STUN）时 RSA 证书必须被接受（Let's Encrypt 的默认形态）；`--features tls`（无 dtls）单独构建同理。反例：同时配任一 DTLS 监听 + RSA → 启动失败（热载沿用同一 `needs_dtls`）。四类安全监听（两个 TURN + 两个 STUN）共享 `--tls-cert`/`--tls-key` 成对材料与 `--tls-cert-poll`；无任一安全监听时给 materials/poll → 启动失败；`--turn-tls-listen`/`--turn-dtls-listen` 仍要求 `--turn` 与长期凭据，`--stun-tls-listen`/`--stun-dtls-listen` 不需要 |
| TLS 5 元组 | 与明文 TCP 相同（`ClientTransport::Tcp`）；区分靠监听端口 |
| REST | `--rest-secret`；`username=<expiry>:<label>`（按**第一个** `:` 切分，label 可含 `:`）、`password=base64(HMAC-SHA1(secret, username))`（**标准 base64，带 padding**）；过期 → **401**（不是 438）；错 secret → 401；**REST 优先于用户表**（能解出时间戳即不查表）；`--rest-secret` 需要 `--realm` + `--auth-secret`，可以没有静态用户 |
| 带宽 | `--turn-bandwidth` 字节/秒，**每方向**一个令牌桶，容量 = 1 秒，默认 1 MiB/s，`0` = 不限；超限**丢该包 + 计数**，allocation 不销毁；与端口/分配配额独立 |
| 指标 | T2 新增 `rstun_turn_bytes_dropped_total{direction}`；证书热载按监听角色输出：配了 TURN 安全监听（`--turn-tls-listen`/`--turn-dtls-listen`）→ `rstun_turn_tls_reload_total{result=ok\|failed}` + `rstun_turn_tls_cert_expires_seconds`；配了独立 STUN 安全监听（`--stun-tls-listen`/`--stun-dtls-listen`）→ `rstun_stun_tls_reload_total{result=ok\|failed}` + `rstun_stun_tls_cert_expires_seconds`；两族共享同一计数/到期值，默认无安全监听都不出现；握手失败**不进 `/metrics`**（保持标签集合；TURN 只进退出日志，STUN 只记 debug 日志） |
| 默认关闭 | 不配任何 T2 开关时与 T1 逐字节一致（`frozen` 项 3 配置 × 17 请求）|
| **构建 feature** | `default = []`（lean）／`tls`／`dtls`（含 `tls`）／`full`。TLS/DTLS 的监听、材料解析、连接处理与单测全部 `#[cfg(feature = …)]`；**七个 flag 始终定义**（四个监听：`--turn-tls-listen` / `--turn-dtls-listen` / `--stun-tls-listen` / `--stun-dtls-listen`，加三个材料/poll：`--tls-cert` / `--tls-key` / `--tls-cert-poll`；`--help` 不随构建变化），lean 下给出 → 启动失败且错误含 `` `tls` ``／`` `dtls` `` feature 名与 `--features tls,dtls`。`--rest-secret` / `--turn-bandwidth` **不 gate** |

### Tests Required（T2 断言点）

1. `turnutils_uclient -S -t`（TLS）与 `-S`（DTLS）两侧完成中继（对 rstun 与 coturn 同参数）。
2. `openssl s_client`（TLS）与 `-dtls1_2`（DTLS）握手成功。
3. 有监听无材料 / 证书路径不可读 → 启动失败并给出可操作错误。
4. REST：有效 200、过期 401、错 secret 401、label 含 `:` 200；静态用户仍可用；
   REST 与用户表同名时 REST 优先（同名用户的表口令必须被拒）。
5. 带宽：超过配额后 `rstun_turn_bytes_dropped_total{direction="in"}` 增长，
   allocation 存活（随后的小流量仍能中继），`/healthz` 仍 200。
6. `TokenBucket` 单测：满桶、恰好耗尽、空桶丢弃、连续补充、容量上限。
7. **两种构建**：`cargo test`（lean）与 `cargo test --all-features` 都必须全绿；
   `cargo tree -e normal --depth 1` 在 lean 下是 10、`--all-features` 下是 15（Windows 9/14）。
8. **RSA 证书 + 仅 TLS**：full 构建下 `--turn-tls-listen` + RSA 私钥必须能启动并完成 TLS 中继
   （lab `tls` 项第 4 步；单测 `full_build_accepts_an_rsa_certificate_when_dtls_is_off`）；
   同一份 RSA 材料再开 `--turn-dtls-listen` → 启动失败。
9. **lean 构建拒绝 secure flag**：`--turn-tls-listen` / `--stun-tls-listen` / `--tls-cert` /
   `--tls-key` / `--tls-cert-poll` → 错误含 `` `tls` feature `` 与 `--features tls,dtls`；
   `--turn-dtls-listen` / `--stun-dtls-listen` → 错误含 `` `dtls` feature `` 与 `--features tls,dtls`
   （`#[cfg(not(feature = …))]` 单测，经 `validate_secure_listeners`）。
10. **脚本**：`rstun-turn.sh` 默认用 lean 构建，`tls`/`dtls`/`multi-instance-tls`/`multi-instance-dtls`/`cert-reload`/`cert-poll` 项记 SKIP 并说明；
   `--tls`/`--dtls`（或 `--only tls|dtls|multi-instance-tls|multi-instance-dtls|cert-reload|cert-poll|coturn`）自动 `--features full` 构建；
   `--no-build` 时探测二进制是否带 feature（读启动错误里的 feature 名，不猜）。
11. **热载成功**：`reload_swaps_atomically_and_keeps_the_old_material_on_failure`
   （成功换 `Arc`、失败保持同一 `Arc` 且只计一次 failed）；
   `material_stamp_tracks_rewrites_and_missing_files`（`(mtime,len)` 去重、缺文件返回 None）；
   lab `cert-reload` 项：SIGHUP 后 TLS 与 DTLS 新连接指纹同时变化、轮询路径换第三张证书。
11a. **`--tls-cert-poll`**：`cert_poll_interval_defaults_to_30s_and_can_be_disabled`
   （不传 → `Some(30s)`；`0` → `None`，即不 spawn 轮询；`2` → `Some(2s)`）；
   `cert_poll_needs_a_secure_listener_and_a_signal_source`（无 secure 监听 → 错误；
   `has_sighup=false` + `0` → 错误且文案含 `SIGHUP`；Windows 下正整数值仍可用）；
   `tls_cert_poll_needs_a_secure_listener`（`validate_secure_listeners` 两条负例 + 四类监听任一
   接受 0/2；`--tls-cert-poll` 不再是 TURN 专属 flag）；
   lab `cert-poll` 项：无监听 + flag → 启动失败、`0` 下改文件 4s 不重载而 `SIGHUP` 重载、
   `2s` 下改文件约 2s 内重载。
12. **坏材料**：不配对 / 截断 / 非 PKCS#8 / RSA（DTLS 监听下）→ 旧证书继续服务、
   `reload_total{result="failed"}` 增长、进程存活（单测两条 + lab 的坏密钥对一段）。
13. **到期 gauge**：`load_reads_the_leaf_not_after`、`secure_stats_expiry_follows_the_clock_and_marks_unknown_as_minus_one`；
   lab 断言 `rstun_turn_tls_cert_expires_seconds` 与 `openssl x509 -enddate` 差 ≤ 60s。
14. **门禁**：未配任何安全监听时两个证书族**都不出现**
   （`tls_reload_metrics_appear_only_with_secure_material`、
   `stun_tls_reload_metrics_follow_the_configured_secure_scope`、`turn_metrics_appear_only_when_enabled`）；
   作用域四态：无 secure、仅 TURN、仅 STUN、两者都配（两族均出且同计数/到期值）；
   `cargo check --target x86_64-pc-windows-msvc`（`cfg(unix)` 隔离 SIGHUP）。
15. **独立 STUN TLS/DTLS**（`--stun-tls-listen` / `--stun-dtls-listen`）：
    - 配置/校验：无需 `--turn`/凭据；half cert/key、无安全监听给 cert/key/poll 拒启动且文案列四类
      监听；`--turn-tls-listen`/`--turn-dtls-listen` 仍要求 `--turn`；env
      `RSTUN_STUN_TLS_LISTEN`/`RSTUN_STUN_DTLS_LISTEN` 映射/CLI 优先/空值/非法值；DTLS 规则仅任一
      DTLS 监听（RSA + stun-dtls 拒绝、RSA + TLS-only 接受）。
    - 真实 TLS：匿名 Binding 200 + `XOR-MAPPED-ADDRESS`（无 `--turn`）；ALPN `stun.nat-discovery`
      协商成功、无 ALPN 兼容、仅 `stun.turn`/未知 ALPN 握手失败；鉴权 401→签名 200 +
      `--fingerprint`/`--no-software-attribute`；TURN `Allocate` 400；TURN TLS 以 `stun.turn`
      协商且拒绝 `stun.nat-discovery`、无 ALPN 兼容；`SharedMaterial` 双配置热载 swap 失败保留旧材料。
    - 真实 DTLS：匿名 Binding 200；长期凭据 401→200；TURN `Allocate` 400；握手 5s 超时/在途拒绝
      /关闭清理；不协商 ALPN。
    - DTLS 无 cookie（RFC 8489 §11）：独立 STUN DTLS 与 TURN DTLS 会话内无 cookie Request 回标准
      40B `500`（MAGIC_COOKIE、transaction id、method 匹配），无 cookie Indication 无响应；正常
      带 cookie 请求/鉴权/TURN 不回归；`--rfc3489-compat` 不改变 DTLS（仍 500）。
    - 集成：`/healthz` listeners 计数包含新监听；仅 STUN 安全监听时 reloader 启动且真实 `run`
      的 `/metrics` 只输出 `rstun_stun_tls_*`
      （`run_stun_tls_only_exposes_stun_metrics_and_reloads_certificate` 用轮询轮换断言
      reload 计数与到期值变化）；lean 下 DTLS flag + cert/key 报 `dtls` feature 与两类
      DTLS 监听（`lean_build_reports_dtls_feature_when_dtls_flags_carry_cert_material`）；
      默认无新 flag 的监听集合/字节/指标/env 不变。

## 5c. 多实例契约（`--cluster-listen` 等，M1–M3）

> 来源：2026-11-28 `rstun-turn-multi-instance`。M1 UDP → M2 TCP/TLS/DTLS → M3 RFC 6062 已全部落地；
> 任何改动归属键、内部帧、会话联动或 `--cluster-*` 配置的提交都必须满足本节。
>
> **独立 STUN 安全监听边界（2026-12-20）**：`--stun-tls-listen` / `--stun-dtls-listen` 不加入
> TURN 集群端口集合、HELLO 端口校验或 ownership（`--cluster-*` 可与之共存，但成员表不声明它们；
> 端口冲突由 bind 失败启动失败）。

| 项 | 契约 |
| --- | --- |
| 归属键 | `(client_ip, client_port, transport_class, listen_port)`；`transport_class ∈ udp/tcp/dtls`（TLS 归 tcp）；IPv4-mapped IPv6 先归一；**集群模式**下 `Key.server = 0.0.0.0:<listen_port>`，非集群保持原值 |
| 成员环 | 成员按 id 排序 + 16 个虚拟点，`FNV-1a`（**不得**用 `RandomState`：跨进程必须一致）；`owner_for` 纯函数；改成员 = 排空重建（不做在线迁移）|
| 启动握手 | 每条控制连接先交换 `HELLO`（**协议版本 4**，收到旧版 HELLO 载荷即断连并报 `cluster HELLO version N is not supported (expected 4)`；旧进程不回复直接断开时表现为连接关闭；v3 及更早不兼容，升级需全组同版本重启）+ instance-id + `--listen`/TLS/DTLS 端口 + 本实例 TCP relay 段 + **成员表摘要** + RFC 5780 联邦元数据（`listen_ipv4 [4]`、`alt_port u16`、`alt_other_ipv4 [4]`；未参与全 0）。**成员必须服务同一组端口**（靠 IP/netns 区分实例），TCP relay 段必须**互不重叠**，每个实例的 `--cluster-peer` 必须**完全一致**（摘要 + 成员数）；任一项不一致 → **拒绝启动**；未启用联邦时 peer 不可达仅告警。**只要任一成员 `alt_port != 0`**，启动握手要求**所有成员可达**并校验置换环（见联邦行），否则拒绝启动。连接的首帧必须是 `HELLO`，否则断连 |
| 内部帧 | 12 字节头 `len(4)|type(1)|flags(2)|reserved(1)|session(4)`；`flags & 0x01` = HMAC-SHA256 截断 16B（覆盖 header + payload，尾随）；有 secret 时**未签名帧拒绝**；`len > 1 MiB` / 未知 type / 未知 flag 一律断连。类型：`REQUEST/RESPONSE/PUSH_DATA/PUSH_CLIENT/PUSH_CLIENT_UDP/CLIENT_CLOSED/RAW_RELAY/PING/PONG/HELLO/BOUND/RAW_CLOSED/EMIT_BINDING(0x0D)` |
| RFC 5780 联邦 | `--alt-peer <ID> --alt-port <P>`（仅集群；不能与 `--alt-listen` 同用；集群 + `--alt-listen`/单独 `--alt-port` 拒绝启动；需非空 `--cluster-secret`；参与成员的 `--listen` 必须恰有一个具体 IPv4，忽略 `0.0.0.0`/`--listen-v6`）。参与者额外绑定 `listen_ipv4:alt_port` 的 UDP socket（STUN Binding-only：跳过 `turn.handle`，其上的 TURN 方法按 STUN 路径 `400`；`--tcp` 下联邦成员 TCP Binding **不输出** 5780 属性）。参与者集合 = `alt_port != 0` 的成员：所有 `alt_port` 相同、`listen_ipv4` 具体且唯一、`alt_other_ipv4` 非自身且必须指向某个参与者的 `listen_ipv4`；每个参与者恰好被一个参与者指向（有向置换环，支持 2 互指 / 3 环）。本机 primary 入口用 `(self, successor)` 对、alt 入口用 `(predecessor, self)` 对（alt 是前驱对的 diagonal）；`RESPONSE-ORIGIN`/`OTHER-ADDRESS`/`CHANGE-REQUEST` 沿用对称 `other_of` 语义。远端源地址经控制连接 `EMIT_BINDING`（帧载荷 `target endpoint \| client endpoint \| stun bytes`，500 ms 超时）；接收方校验发送方 HELLO 为联邦参与者、目标是本机两个联邦 socket 之一、载荷是合法 STUN Binding 成功响应且 `RESPONSE-ORIGIN == target`（≤65507 字节），再从目标 socket `send_to`，ACK 用 `RESPONSE{session}` 状态字节（0 成功/1 拒绝/2 发送失败）。入口失败/超时 → 从入口本地 socket 回 `500 Server Error` 并 warn（`cluster=emit peer_instance=… client=… target=…`），不静默丢；普通 Binding/换端口不依赖对端；成功只在入口计一次 answered；不新增指标名。ACK 状态字节必须恰好 1 字节（`0` 成功/`1` 拒绝/`2` 发送失败），空或其它长度/值均视为失败回 `500`；接收方只在上下文已有校验通过的联邦 plan 后允许发射（启动握手失败不装 plan、不发射），目标必须是该 plan 的 primary 或 alt socket。重连 HELLO 必须与已校验快照一致（联邦字段/其它元数据变化拒绝并保持缓存不被覆盖）；非参与成员启动时若发现联邦成员 HELLO 则必须等所有成员 HELLO 齐全并校验置换环后才接受该链路，之前只记 pending、不进校验缓存。`--tcp` 下联邦成员 TCP Binding 不输出 5780 属性 |
| 承载 | `--cluster-listen` **同端口**：TCP 长连（请求/响应/推送/裸字节）+ UDP（`PUSH_DATA`）。每对端一条 TCP，断线重连；控制请求 **500 ms** 超时 |
| 转发面 | 只有 TURN 帧转发：`ChannelData` / `Send` indication / 四个 request 方法 / `Connect` / `ConnectionBind`。**非 TURN 帧必须原样返回 `None`**。`ConnectionBind` **只按 `CONNECTION-ID` 的实例下标路由**，绝不回退到 5 元组键 |
| 执行 | 鉴权、permission/channel 判定、带宽桶**只在 owner**；owner 用请求验证通过的 key `seal`，入口只回写字节、不解析。relay 绑定地址按**传输类别**从 owner 自己的监听表解析（UDP/TCP = `--listen`，TLS = `--turn-tls-listen`，DTLS = `--turn-dtls-listen`），同机多 IP 同端口时 `XOR-RELAYED-ADDRESS` 必须是归属实例自己的 IP |
| 会话（M2） | 每个 stream/DTLS 连接在入口注册 `session`；`REQUEST`/`PUSH_DATA` 载荷带 `session(4)`；owner 的 `ClientSink::Remote` 用 `PUSH_CLIENT{session}` 回推 peer→client 字节（有界 `try_send`）；入口连接结束发 `CLIENT_CLOSED{session}`，owner **立即** `remove` allocation + relay socket（不等 TTL），并清理会话/裸中继状态 |
| UDP 入口回推 | `REQUEST`/`PUSH_DATA` 载荷为 `session(4)\|client endpoint(10\|22)\|transport(1)\|entry_local endpoint(10\|22)\|datagram`（原 `listen_port(2)` 改为完整 `entry_local`；`payload` 的 `entry_local.port()` 用于 owner 的 `owner_local`）；owner 仅在 `session==0 && transport==Udp && 入口 peer 非空` 构造 `RemoteSink::Udp{peer,local}`，`Allocate` 建 `ClientSink::UdpRemote{cluster,entry,local}`（TCP/TLS/DTLS 仍要求 `RemoteSink::Stream`，其它走防御性 500）；`send_to_client` 经 `push_client_udp` 发 `PUSH_CLIENT_UDP{0}`（载荷 `client endpoint\|entry_local endpoint\|bytes`，控制链路 `send_sync` 有界队列，满则丢弃）。入口 `deliver_push_client_udp` 解码后校验发送方 == `owner_for(NodeKey::new(client, Udp, entry_local))` 且 `context.socket_for(entry_local)` 存在，再 `socket.send_to(bytes, client)`；**无持久化入口会话表**（随 `Allocation` 释放；发送方不符/未知 socket **丢弃 + warn/debug**，不 panic）；`Allocation.session/session_peer` 对 UDP 保持 0/空（不进 `remember_allocation`/`CLIENT_CLOSED`）；不新增指标名 |
| 裸中继（M3） | `ConnectionBind` 在 owner 成功后，owner 先写 `BOUND`（载荷前缀 = 入口连接 session），再交接 `DataConnection`；入口把该连接切到 `RAW_RELAY{session}` 双向裸字节；`RAW_CLOSED{0/1/2}` 传播半关闭/中止。half-close：客户端 EOF 只关 peer 写半边，peer EOF 只关客户端写半边，错误/`LIFETIME=0`/allocation 删除才关双向 |
| 错误 | 归属实例不可达 / 超时 → **`500 Server Error`**（不签名：入口没有验证过的 key）；**不回 437、不静默丢**；客户端重试需用**新的本地端口**（同一 5 元组仍命中同一 owner）；日志 `cluster=forward peer_instance=<id>`、`session=<n>` |
| `EVEN-PORT` | token = `port(2) \| issuer_index(1) \| unique(5)`；issuer 走预留表（一次性 + 30 s）；**另一个实例**优先用同端口（自己的 relay IP），被占用则用该实例的空闲奇数端口。返回 `508`（§7.2 step 8）会让 coturn `uclient` 在端口对跨实例时直接退出 |
| 端口 | 每实例 `--listen`/TLS/DTLS **端口相同、IP 不同**；UDP relay 段可共用（bind 失败自动分区）；**`--turn-tcp-relay` 在集群中必须显式 `--tcp-relay-ports`**，且与 `--relay-ports` 及其它成员不重叠（TCP relay listener 用 `SO_REUSEPORT`）|
| 启动校验 | 无 `--turn` / 无 `--cluster-peer` / 公网**或通配**（`0.0.0.0`、`::`）`--cluster-listen` 或 peer 无 `--cluster-secret` / 成员 > 255 / 同一实例的多个监听地址端口不一致 / TCP relay 段重叠或缺失 / 成员表不一致 / 联邦：缺 `--alt-port`、自指或不在 `--cluster-peer` 的目标、通配 `--listen`、缺/空 `--cluster-secret`、`alt_port` 冲突、环非法或成员不可达 → **拒绝启动** |
| 指标 | **不新增指标名/标签**（`ops.md` 固定集合）；每实例 `/metrics` 仍是本进程视角，全局上限 = N × 单实例 |
| 并发创建 | 同一 5 元组的 `Allocate` 在「查表 → 绑端口 → 插入」之间用 per-key 占位串行化；并发落败者回 `437`（同一 tid 的后续重传由查表路径幂等回 `200`），**不得出现两个 200 / 两个 relay 地址**；`insert` 对存活条目再做一次防御性拒绝并归还新端口 |
| 发送方校验 | 入口处理 `PUSH_CLIENT` / `PUSH_CLIENT_UDP` / `RAW_RELAY` / `RAW_CLOSED` / `BOUND` 时校验发送实例 == 该 session 记录的 owner（UDP 为 `owner_for(NodeKey(client, Udp, entry_local))`），不匹配丢弃 + warn |
| 默认 | 不写 `--cluster-*`：`Turn.cluster = None`，键不归一化，零任务、零监听；`frozen` 3×17 与 `231bdaa` 逐字节一致 |

**Tests Required**：两实例（不同 IP、同端口）上的 `Refresh`/`CreatePermission`/`ChannelBind` = `200`；
同 tid 重传返回同一 relay、新 tid → `437` 且全集群只有一份 allocation；经非 owner 的 `Send`/`ChannelData`
到达 peer；owner 不可达 → `500`；非 TURN 帧留在入口；`--cluster-secret` 全链路；TCP 控制连接
（`cluster_stream_control_forwards_and_pushes_bytes_back`）的 peer→client 经 `PUSH_CLIENT`；
断连即释放（`cluster_stream_close_releases_the_owner_allocation`）；`HELLO` 端口不一致拒绝；
UDP 入口回推（`cluster_udp_reply_returns_via_the_entry_socket`，connected UDP 跨入口、断言源 = 入口；
`a_push_client_udp_from_the_wrong_instance_is_dropped`、`a_push_client_udp_for_an_unknown_entry_socket_is_dropped`、
`push_client_udp_frames_carry_both_endpoints_and_bytes`、payload 往返含 `entry_local` 双族、
HELLO v2/v1/v3 拒绝，v4 往返/长度严格校验）；RFC 5780 联邦（`validate_federation_ring` 2/3 环与非法形态、`federation_plan` 路由纯函数、`EMIT_BINDING` 帧与接收方校验、端到端两实例四路径真实源地址 + 直探 OTHER-ADDRESS + 对端宕机 500 + alt socket 上 TURN/集群跳过、`--alt-peer` CLI 校验）；RFC 6062 出站（`cluster_raw_relay_binds_and_carries_bytes_both_ways`）与被动
（`cluster_passive_attempt_is_pushed_to_the_entry`）；B2（`concurrent_allocate_for_one_five_tuple_yields_one_allocation`，120 轮双 200=0）；B3（`cluster_hello_rejects_a_member_list_mismatch`）；B4（`a_wildcard_cluster_listener_needs_a_secret`、`a_push_client_from_the_wrong_instance_is_dropped`）；S1（`owner_local_resolves_each_transport_listener` + lab `multi-instance-tls-relay-ip`）；N2（`a_full_raw_relay_queue_aborts_the_session`、`a_full_owner_raw_queue_aborts_the_relay`）；lab `multi-instance-{udp,tcp,tcp-relay,tls,dtls}`，其中 `multi-instance-udp` 含 connected UDP 跨入口断言（源 = 入口）。

**部署前提（C1，2026-12-18 已支持 A 形态入口回推）**：`turnutils_uclient` 的 UDP socket 是 `connect` 过的
（`ss -uanp` 显示 `ESTAB`），只接受来自它发送目标的响应。明文 UDP TURN 的 peer→client 现在由 owner
经 `PUSH_CLIENT_UDP` 回推到**创建该 allocation 的入口**，入口用收到 `Allocate` 的监听 socket `send_to`
客户端，因此回程源地址 = 入口（A 形态每实例独立公网 IP 直连、无 LB 也可用）。回推入口绑定在
`Allocate` 所在入口（connected socket 固定打一个入口）；入口无持久化会话表，只校验「发送方 ==
`owner_for(NodeKey(client, Udp, entry_local))` 且本进程绑定了该 socket」。TLS/DTLS/TCP 仍经入口连接
`PUSH_CLIENT` 回推（源 = 入口），STUN 在入口直接应答。每实例 IPv6 TURN、成员在线迁移、同机多实例下
`--alt-listen` 仍不在范围（集群模式拒绝；需要 RFC 5780 时用 `--alt-peer` 联邦，每成员仅一个 IP）；
lab 的假 LB 覆盖 NAT 形态，`multi-instance` 探针的 connected 段覆盖直连形态。

## 5d. 运维模式契约（`--allow-anonymous-stun` / `--no-stun` / `--no-udp`）

> 来源：2026-12-21 `coturn-ops-parity`；三个开关默认关闭，启动校验先于绑定，默认路径字节/监听/指标冻结。

| 项 | 契约 |
| --- | --- |
| `--allow-anonymous-stun` | 需 `--turn`（长期凭据）；拒绝 `--no-stun`、`--alternate-server`、`--alternate-allow-anonymous`。`decide` 用 `binding_requires_auth() = auth.is_some() && !allow_anonymous_stun` 决定是否 `auth.verify`：开启后所有传输（明文 UDP/TCP、TURN TLS/DTLS 回退、独立 STUN TLS/DTLS）上 Binding 直接匿名未签名 200（带伪造凭据属性也不 401/438），不计 auth 计数；TURN `handle_request` 仍用 `context.auth` 完全不变；`reflect_guard` 按匿名成功响应估算（不计 401 挑战） |
| `--no-stun` | 需 `--turn`；拒绝 `--allow-anonymous-stun`、`--rfc3489-compat`、`--stun-tls-listen`、`--stun-dtls-listen`、`--alternate-server` / `--alternate-allow-anonymous`、RFC 5780 `--alt-listen`/`--alt-peer`/`--alt-port`、`--mapped-address`、`--no-software-attribute`、`--check-fingerprint`、`--fingerprint`、`--reflect-min-request`、`--reflect-ratio`。运行期：所有入口（明文 UDP/TCP、TURN TLS/DTLS）的现代 Binding Request 在 `decide`（method 检查后、alternate/鉴权前）返回 `Decision::Ignore("--no-stun: Binding disabled")` → 无响应并计 `ignored`；stream 连接保持打开，后续 TURN 帧照常处理；TURN DTLS 无 cookie Binding 静默计 `ignored`，无 cookie TURN 方法仍 500；malformed 仍计 `error`。TURN 方法/ChannelData/中继/配额/指标完全不变 |
| `--no-udp` | 不绑定普通明文 UDP（`--listen`/`--listen-v6` 与默认 `0.0.0.0:3478`）；`bind(..., udp_enabled=false, ...)` 跳过 UDP、`Bound.udp` 为空、不 spawn `serve_udp`；TCP 逻辑不变；TURN 中继内部 UDP socket 与显式 `--turn-dtls-listen`/`--stun-dtls-listen` 保留。拒绝 `--rfc3489-compat` 与 RFC 5780 `--alt-listen`/`--alt-peer`/`--alt-port`；必须至少保留一个其他客户端入口（`--tcp` 或任一 TURN/STUN TLS/DTLS 监听），否则启动失败。`/healthz` listeners 与实际任务数一致 |
| 启动校验/日志 | `validate_mode_switches` 在 `validate_alternate`/`validate_rfc3489_compat` 之后、`validate_secure_listeners` 之前、绑定之前调用（lean/full 都先报模式冲突）；错误列出冲突 flag 且不泄露 secret；开启时各打印一条 info 启动日志 |
| env | `RSTUN_ALLOW_ANONYMOUS_STUN`、`RSTUN_NO_STUN`、`RSTUN_NO_UDP`：`EnvKind::Switch`，`1/true/yes/on` 生效，空值/falsy 视为未给，CLI 优先，应用名进入 `applied_env` |

### Tests Required（运维模式断言点）

1. 校验矩阵与先于绑定：允许/拒绝组合及错误关键字；`--no-stun --stun-tls-listen` 在 lean/full 都报模式冲突；占用端口不掩盖模式错误。
2. 匿名 Binding：真实 UDP + TURN 下匿名/带伪造凭据属性均未签名 200、auth 计数不增长、TURN Allocate 仍 401→长期凭据成功；反射估算按匿名成功响应；full 下真实 TURN TLS 与 TURN DTLS 同一路径；默认关闭时既有 401/438/签名测试不变。
3. `--no-stun`：真实 UDP/TCP 与 full 的 TURN TLS/DTLS 上 Binding 无响应且 `ignored` 增长、stream 连接保持、同连接后续 Allocate 401→成功；`--no-stun` 的 Binding 仍受限速/在途准入（未超限计 `ignored`、超限被拒计 `dropped` 且无响应，`no_stun_binding_still_obeys_admission_limits`）；TURN DTLS 无 cookie Binding 不 500、无 cookie Allocate 仍 500；畸形仍计 `error`。
4. `--no-udp`：真实 `--no-udp --tcp` 启动后同端口 UDP bind 成功、TCP Binding 正常、`/healthz` listeners=1；full 下仅安全监听可启动且普通 UDP/TCP 空闲；`bind(..., udp=false)` 单测；默认仍绑 UDP；校验失败用例（无入口/`--rfc3489-compat`/RFC 5780）。
5. env 三项映射/CLI 优先/空值/falsy/非法值；启动日志各出现；默认关闭监听/字节/指标不变。

## 6. Wrong vs Correct

#### Wrong
```rust
// 命中他人 allocation 却继续执行：bob 能删 alice 的 relay
let Some(allocation) = self.get(&key, now) else { ... };
self.remove(&key); // LIFETIME=0
```

#### Correct
```rust
if allocation.username != identity.username {
    return Decision::Respond(signed_error(.., ERROR_WRONG_CREDENTIALS, ..));
}
```

#### Wrong
```rust
// 循环外算一次 live，循环内 insert 不递增：一条请求可越过上限
let live = state.permissions.len();
for address in &peers { if live >= limit { fail } insert(address); }
```

#### Correct
```rust
// 先统计「本次要新增的 IP」，超出就整条拒绝，再统一写入
if live + wanted.len() > limit { return 508; }
for address in &peers { state.permissions.insert(address.ip(), now + TTL); }
```
