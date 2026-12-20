# feat: 多实例 TURN 明文 UDP 的 owner→client 数据面应经入口回推（PUSH_CLIENT）

- **状态**：已实现 · 已随 26.410.109 正式发布（2026-12-18 合入：`3d12c0d` / `876e2fd`；post-release-verify 14/14）
- **范围**：后端（rstun TURN 多实例数据面）
- **关联**：提出方工作区 `/data/project/exvlan`；跟踪任务 `.trellis/tasks/archive/2026-12/12-18-rstun-prod-multi-instance/`（证据：`research/acceptance-2026-12-18.md`）；对端版本 `26.410.108+5b88fc`（镜像 digest `sha256:8d9cd5797400c7a722e3d9ce9c429f006a2c9f5d49efc0e508192dd691f33ddf`）；实施任务 `.trellis/tasks/12-18-turn-udp-return-path/`
- **日期**：2026-12-18

## 问题

生产三实例（A 形态：同机三容器 `a/b/c`，各绑独立私网 IP `10.254.66.5/.7/.8` 并经 1:1 NAT 映射 `43.98.203.136/8.219.211.50/8.219.215.202`，无 LB）上线后，**明文 UDP TURN** 在跨实例入口场景下回程丢包：

- `turnutils_uclient -y -n 20`（-y 使用 connected UDP socket）：
  - 客户端入口 = owner 实例时：`20/20`、0% loss（如 `.136` 单次 80/80、RTT ~70ms）；
  - 客户端入口 ≠ owner 时：`.136` 40/80（50% loss）、`.211.50` 80/80（100% loss）、`.202` 80/80（100% loss）。
  - 控制面正常（Allocate/Refresh/Permission 均成功，无鉴权/437 错误），只有媒体回程丢包。
- 同拓扑下 **TURN over DTLS/TLS** 正常：`-S -y` 三入口分别为 79/80、79/80、80/80（≈99–100%），`-S -g -y` 79/80。

## 根因

`src/turn.rs` 中 UDP client 的 `ClientSink::Udp(socket)` 属于 owner 实例；peer→client 的 Data indication / ChannelData 由 owner 直接 `socket.send_to(client)` 发出，源 IP 为 **owner 实例公网 IP**。

当客户端以 connected UDP socket 连接**非 owner 入口**时，控制面响应经集群 `REQUEST/RESPONSE` 回到入口并沿入口回推，源 IP 为入口 IP；但媒体 Data indication 直接由 owner 发出，源 IP 与 connected socket 对端不一致，被客户端内核丢弃。

TLS/DTLS/TCP 客户端存在入口连接会话，owner 通过 `ClientSink::Remote { session, .. }` + `cluster.push_client(owner_entry, ...)`（`FrameType::PushClient`）把数据推回入口连接，因此跨实例正常。UDP 无此入口会话可复用。

## 方案（建议）

`rstun` 上游为正文明文 UDP 的 peer→client 数据面补齐入口回推路径，使客户端始终从入口 EIP 收到媒体数据：

1. **入口登记**：UDP 客户端在入口实例的请求被转发给 owner 时，入口实例记录其 `(client 5-tuple -> session/entry)` 映射；分配成功后可携带一个集群层面的入口提示（如新增控制帧或 REQUEST 元数据）告知 owner 该 allocation 的入口实例与 session。
2. **owner 回推**：peer→client 时，owner 不再直接用本地 relay socket 向客户端公网地址发包，而是通过控制面/数据面把 Data indication（或 ChannelData）经入口回推；入口用本地 UDP socket（绑定入口 EIP 的 3478）向客户端发送，保证回程源 IP = 入口 IP。
3. **NAT 映射兼容**：需考虑客户端经入口 NAT 后的地址与 owner 看到的目标地址可能一致（入口转发的是原始 STUN 帧携带的 client endpoint）；回推时入口应发往原始客户端地址。若客户端迁移/入口状态失效，需保底语义（丢弃并计数，避免 437/静默黑洞无法诊断）。
4. **性能/安全**：数据面回推需避免放大攻击（仅转发已登记 allocation 的 peer 流量），并加指标（如 `rstun_turn_cluster_push_client_total{result}`）。

备选（不改集群数据面）：文档明确要求「UDP TURN 客户端须连接 owner」，或仅通过 LB/DSR/VIP 保证入口=owner；但 A 形态多 A 下客户端无法预知 owner，故不满足多实例分流目标，仅作为临时规避。

## 附：RFC5780 约束（暂不要求修复）

三实例同机占满 `3478` 端口后，无法保留 `--alt-listen`（需要同一实例第二 IP 的 3478）；因此 RFC5780 的 `CHANGE-REQUEST/RESPONSE-ORIGIN/OTHER-ADDRESS` 在测试与生产集群均关闭，`PADDING/RESPONSE-PORT` 保留。对 Exvlan 的影响是 NAT 类型判定对 cone NAT 可能从 FullCone/Restricted 退化为 PortRestricted。该项标注为「需拓扑/多 IP 支持后再评估」，本提案不要求改动。

## 验证

- 复现（已在生产 sips 私网探针确认，`failures=0` 覆盖其余集群不变量）：
  - 客户端 connected UDP socket 连入口 B（`10.254.66.7`），Allocate 落到 owner A（`10.254.66.5`）；经 B 创建 permission/channel、Send 出站 peer 收到源 `10.254.66.5:40006`；peer 回包到 relay 后，connected 客户端收不到（`recvfrom` 超时）。
  - 同一 owner 入口场景 `turnutils_uclient -y` 20/20（0% loss）。
- 修复后验收建议：
  - 三入口分别执行 `turnutils_uclient -y -n 20`，均 0% loss / 20/20；
  - 入口 B/C 的 connected UDP socket 能收到 peer 回包，且 `getsockname`/抓包确认源 IP 为入口 EIP（不是 owner EIP）；
  - 现有跨实例控制面/数据面断言（同 5 元组幂等、437、Refresh/Permission/ChannelBind、relay 立即释放、dead-owner 回 500）保持全绿；
  - TLS/DTLS 回归 `-S -y` / `-S -g -y` 不退化。

## 涉及文件

- `src/turn.rs`（`ClientSink::Udp` / `ClientSink::Remote`、`send_to_client`、allocation 登记与 peer→client 路径）
- `src/cluster.rs`（入口/owner 映射、`PUSH_CLIENT` 或等价回推帧、session 生命周期）
- `src/main.rs` / `README.md`（若新增指标或配置说明）
- 测试：`tests/` / `script/lab/rstun-turn.sh`（多实例 UDP 跨入口回归用例）

## 复核结论（rstun 仓 owner，2026-12-18）

**结论：成立（作为多实例能力增强；非现版本回归/缺陷，待排期）。**

独立复核依据（代码走读 + 提案复现数据一致）：

- `src/turn.rs:2227`（`Allocate` 的 `ClientTransport::Udp` 分支）：owner 用**自己**的
  `context.socket_for(local)` 构造 `ClientSink::Udp(socket)`；
- `src/turn.rs:3910-3912`（`send_to_client`）：`ClientSink::Udp` 直接 `socket.send_to(&payload, client)`，
  Data indication / ChannelData 的源 IP 必然是 **owner** 的监听 IP；
- `src/turn.rs:1670-1671`（`forward_request`）：UDP 转发的 `session` 为 0，没有可回推的入口连接；
  TCP/TLS/DTLS 则走 `ClientSink::Remote` + `PUSH_CLIENT`（`src/turn.rs:2240-2248`），且入口连接断开时
  `CLIENT_CLOSED` 立即释放 owner allocation；
- `docs/book/src/turn.md` 与 `.trellis/spec/backend/turn.md` 原先对「每实例独立公网 IP」的描述不精确，
  已先修正（commit `4b66899`）：明文 UDP TURN 跨实例要求回程源地址被客户端接受（DSR/VIP、NAT 型 LB
  回程，或客户端接受 owner 源地址）；TLS/DTLS/TCP 与 STUN 不受限。

实施时需补充的契约（提案 §方案 之外）：

1. **UDP 入口注册表**：不能复用 TCP connection 的 0 号 session；需为 UDP allocation 引入
   `entry` 绑定（建议键 `(owner/allocation key, client, transport, listen_port)` 或集群分配的
   session id），并在 allocation 删除 / TTL 到期 / owner 不可达时清理，避免表无限增长；
2. **入口发送**：入口用接收该客户端请求的本地 UDP socket 发送 owner 回推的完整 Data indication /
   ChannelData（源 IP/端口 = 入口），不能从其它 socket 发；
3. **保底与观测**：入口条目缺失/过期/owner 不可达时的语义（丢弃 + 计数，不静默黑洞），新增或复用指标
   需同步 `check-docs` 指标清单与 spec；
4. **并发/放大安全**：仅对已登记 allocation 的 peer 流量回推；保留 `EVEN-PORT`/`RESERVATION-TOKEN`
   跨实例路径与 dead-owner → `500` 语义不变；
5. **测试**：在现有 `multi-instance-udp` lab 上增加 connected UDP socket 经非 owner 入口收到 peer 回包
   （断言源 IP = 入口）的用例；TCP/TLS/DTLS/RFC 6062 回归不退化。

RFC 5780（`--alt-listen` / CHANGE-REQUEST）不在本提案范围，同意按「拓扑/多 IP 支持后再评估」处理。
本提案落盘于 rstun 仓 `docs/issues/`（唯一真源，由目标仓 owner 复核提交）；实施任务见
`.trellis/tasks/12-18-turn-udp-return-path/`。

## 实施结果（rstun 仓，2026-12-18）

**已实现**（实施任务 `.trellis/tasks/12-18-turn-udp-return-path/`）：

- `src/cluster.rs`：`HELLO_VERSION = 3`；`FrameType::PushClientUdp = 0x0C`；
  `encode_payload`/`decode_payload` 携带完整 `entry_local` endpoint（替代 `listen_port(2)`）；
  `Cluster::push_client_udp`、入口 `deliver_push_client_udp`（校验发送方 ==
  `owner_for(NodeKey(client, Udp, entry_local))` 且 `context.socket_for(entry_local)` 存在，
  从入口监听 socket `send_to`）；`execute_request` 构造 `RemoteSink::{Stream,Udp}`。
- `src/turn.rs`：`RemoteSink` 枚举、`ClientSink::UdpRemote`、`Allocate` 对转发 UDP 使用入口回推、
  `send_to_client` 路由 `push_client_udp`；`forward_request`/`push_to_owner` 传完整本地地址。
- 测试：`cluster_udp_reply_returns_via_the_entry_socket`（connected UDP 跨入口、Data indication 与
  ChannelData 均断言源 = 入口）、`a_push_client_udp_from_the_wrong_instance_is_dropped`、
  `a_push_client_udp_for_an_unknown_entry_socket_is_dropped`、payload/帧双族往返、HELLO v2/v1 拒绝；
  lab `multi-instance-udp` 探针新增 connected UDP（owner A / 入口 B）断言。
- 文档：`docs/book/src/turn.md`（A 形态部署前提改为入口回推、HELLO v3 升级提示）、
  `.trellis/spec/backend/turn.md`（5c 协议/UDP 入口回推/C1/测试点）、`CHANGELOG.md` `Unreleased`。
- 约束保持：不新增指标名、无持久化入口会话表、单实例 `frozen` 与 TLS/DTLS/TCP/RFC 6062 路径不变。
- 发布：随 **`26.410.109`** 正式发布（tag `rstun-v26.410.109`，镜像 digest
  `sha256:f16690d7d7dec28efa7025172a1981fcf18024bf90aba78e82a4836bbcdeeb6f`，
  `post-release-verify` 14/14）；`HELLO_VERSION=3` 与 `.108` 集群不兼容，升级需三实例同时切换。
