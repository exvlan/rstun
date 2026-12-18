# 设计：多实例明文 UDP TURN 入口回推

## 1. 根因与目标

现状（26.410.108）：`Turn::handle` 对 UDP 传 `session = 0`；`forward_request` 的 payload 只有入口
`listen_port`；`execute_request` 仅在 `session != 0` 时构造 `RemoteSink`。因此 UDP allocation 在
owner 上总是使用 `ClientSink::Udp(context.socket_for(local))`，peer→client 数据从 **owner** 的监听
socket 发出。A 形态（客户端直连入口 EIP、1:1 NAT、无 LB）下 `入口 ≠ owner` 时，connected UDP
客户端（只收到发往目标 IP 的包）丢弃回程。

目标：UDP allocation 也记录「入口实例 + 入口本地监听地址」，peer→client 数据由 owner 通过控制链路
发回入口，入口用**接收该客户端请求的同一 UDP socket** 发往客户端。

## 2. 协议变更（HELLO v3）

1. `HELLO_VERSION: 3`（从 2 升）。原因：REQUEST/PUSH_DATA payload 格式改变 + 新增帧类型；混版本
   不能安全互操作，启动握手直接拒绝（`check_hello_version` 已有逻辑）。
2. 新增帧 `FrameType::PushClientUdp = 0x0C`（Owner → Entry）：
   payload = `client endpoint(10|22) | entry_local endpoint(10|22) | bytes`
   - `client`：客户端源地址（原样回发目标）；
   - `entry_local`：入口接收请求的监听 socket 当地地址（IP+端口）；
   - `bytes`：已封装的完整 Data indication 或 ChannelData 帧（保持消息边界）。
3. `encode_payload` / `decode_payload`（REQUEST 与 PUSH_DATA 共用）：
   `stream_session(4) | client endpoint(10|22) | transport(1) | entry_local endpoint(10|22) | datagram`
   以完整 `entry_local` 替换原 `listen_port(2)`；`decode` 返回 `entry_local: SocketAddr`（owner 用
   `entry_local.port()` 调 `owner_local` 解析自己这一侧应绑定的 relay IP/端口；完整 `entry_local`
   只用于 UDP 回推地址）。

## 3. 数据流

### 3.1 入口 → owner（控制面）

`Turn::forward_request` / `push_to_owner` 把入口本地 `local`（`serve_udp` 的 `socket.local_addr()`）
写入 payload。`Cluster::execute_request` 解码得到 `peer_id`（控制链路 HELLO 确认的入口 id）、
`session`、`client`、`transport`、`entry_local`、`datagram`：

- `session != 0`（TCP/TLS/DTLS）：维持 `RemoteSink::Stream { peer, session }`；
- `session == 0 && transport == Udp && peer_id 非空`：`RemoteSink::Udp { peer, entry_local }`；
- 其它：`None`（与旧行为一致）。

owner 仍用 `owner_local(&config, &context, transport, entry_local.port())` 得到**自己**的本地地址，
用它做 relay bind IP / `XOR-RELAYED-ADDRESS`（不变，不能使用入口 IP）。

### 3.2 owner 侧 sink

`RemoteSink` 改为枚举：

```rust
pub(crate) enum RemoteSink {
    Stream { peer: String, session: u32 },
    Udp { peer: String, local: SocketAddr },
}
```

`Allocate`（`ClientTransport::Udp`）：

- `remote == Some(RemoteSink::Udp { peer, local })` → `ClientSink::UdpRemote { cluster, entry: peer, local }`；
- 否则维持本地 `ClientSink::Udp(context.socket_for(local))`（单实例/入口即 owner 路径不变）。

`ClientSink::UdpRemote` 在 `send_to_client` 中调用
`cluster.push_client_udp(&entry_member, client, local, payload)`：把 `PushClientUdp` 帧经该 peer 的
控制链路 `send_sync` 入队（有界队列，满则丢弃并返回 false，与既有 Data indication best-effort
语义一致）。

TCP/TLS/DTLS 分支仍要求 `RemoteSink::Stream`；`Allocation.session/session_peer` 仍只记录 stream
session（UDP 保持 0/空，因此不进入 `remember_allocation` / `CLIENT_CLOSED` 流程）。

### 3.3 owner → 入口 → 客户端

入口 `serve_inbound_frame` 新增 `PushClientUdp` 分支 → `deliver_push_client_udp(peer_id, payload)`
（async）：

1. 解码 `(client, rest)`、`(entry_local, bytes)`；失败丢弃；
2. 发送方 `peer` 必须存在且
   `cluster.owner_for(NodeKey::new(client, TransportClass::Udp, entry_local)).id == peer`，否则 warn 丢弃；
3. `context.socket_for(entry_local)` 必须存在（入口确实绑定了这个本地地址），否则 debug 丢弃；
4. `socket.send_to(bytes, client).await`；发送失败 debug 日志（不返回错误，不影响控制链路）。

无任何持久化 UDP 会话表：入口身份/地址由每帧携带并校验，allocation 生命周期内 owner 的
`ClientSink` 保存入口 id/local；allocation 删除/过期随 `Allocation` 一起释放，无需额外清理。

## 4. 边界与语义

- **入口即 owner**：`forward_owner` 返回 None，本地 `handle_request` 用本地 socket，和以前逐字节一致。
- **首包入口绑定**：allocation 的回推入口由创建它的 Allocate 请求所在入口决定（与流式连接 session
  一致）；connected UDP 客户端固定打一个入口 IP，不受影响。未连接客户端跨入口发请求时控制面仍转发，
  数据面回推走创建入口（可接受；文档注明）。
- **dead-owner**：控制面仍 `500`；媒体面 `push_data` 本来就是 UDP fire-and-forget；回推帧发送失败
  同样 best-effort（不新增错误码）。
- **入口重启/成员不可达**：控制链路断开时 `send_sync` 返回 false，媒体丢弃（既有 best-effort 语义）；
  客户端控制请求按既有 dead-owner → 500。
- **IPv4/IPv6**：`entry_local` 用现有 `encode_endpoint` 支持两族；`socket_for` 精确匹配绑定地址；
  `owner_local` 选中 owner 同端口 socket 的行为不变（本次不改善「仅 A 有 v6」的混族场景）。
- **安全**：帧受 `--cluster-secret` HMAC 保护（无 secret 时仅私网/回环地址可按现有校验启动）；
  入口校验 sender==owner 且本地 socket 存在，避免任意成员借入口向任意地址发任意字节。
- **指标**：不新增指标名（保持现有 metrics 契约）；owner 侧 `bytes_out` 统计照常计。

## 5. 涉及文件

- `src/cluster.rs`：`HELLO_VERSION`、`FrameType::PushClientUdp`、payload 编解码、`push_client_udp`、
  `deliver_push_client_udp`、`execute_request` 的 `RemoteSink` 构造、`execute_push` 解码适配。
- `src/turn.rs`：`ClientSink::UdpRemote`、`RemoteSink` 枚举、`ClientSink::Debug`、`forward_request`/
  `push_to_owner` 传 `local` 完整地址、`Allocate` 分支、`send_to_client`。
- `src/cluster/tests.rs`、`src/turn/tests.rs`：帧/载荷回环测试、错误来源校验、connected UDP 跨入口端到端测试。
- `script/lab/rstun-turn.sh` / `script/lab/rstun-turn-probe.py`：`multi-instance-udp` 增加 connected UDP
  跨入口断言（或 probe 新 mode），保持原有断言。
- `docs/book/src/turn.md`、`.trellis/spec/backend/turn.md`、`CHANGELOG.md`、
  `docs/issues/feat-turn-udp-cross-instance-return-path.md`（状态与闭环）。

## 6. 兼容性与升级

- 协议不兼容 `.108` 及更早的多实例进程：`HELLO v3` 使混版本握手失败（启动即拒绝）。升级需三实例
  一起切换（静态成员表，文档写明）。
- 不写 `--cluster-*` 时无任何新路径/字段/帧；单实例响应不变。
- 回滚：Rust 改动集中在 `src/cluster.rs` / `src/turn.rs` 及测试/脚本/文档；按文件清单恢复即可，
  不使用工作区级破坏操作。
