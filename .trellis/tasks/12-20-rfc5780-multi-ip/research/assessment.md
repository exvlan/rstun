# 评估证据：RFC 5780 在多 IP / 多实例拓扑

## 代码依据

- `src/rfc5780.rs:31` `Plan`；`src/rfc5780.rs:62` `from_cli` 校验同族/不同 IP/不同端口，
  primary 必须是具体 IP（拒绝 wildcard）。
- `src/rfc5780.rs:132` `sockets()` 固定 4 个 UDP 地址：`ip1:p1`、`ip2:p1`、`ip1:p2`、`ip2:p2`；
  `src/rfc5780.rs:147` `tcp_listeners()` 只在两个 IP 的 primary 端口开 TCP。
- `src/rfc5780.rs:127` `is_plan_socket` 与 `src/main.rs:825` `addresses()`：只有 plan 四
  socket 带 `RESPONSE-ORIGIN` / `OTHER-ADDRESS`，其它 `--listen` / `--listen-v6` 只做普通
  Binding；`response_route` 也只对 plan socket 应用 `CHANGE-REQUEST`。
- `src/main.rs:903` `resolve_listen`：primary = 命令行顺序第一个 IPv4 `--listen`；
  `--alt-listen` 仅取 IP，端口来自 `--alt-port`（缺省 primary port + 1）。
- `src/main.rs:966` `bind`：先绑 `plan.sockets()`，任一 socket 失败则整个进程启动失败。
- `src/main.rs:1308` `build_cluster`：校验 `--listen` / `--listen-v6` / TLS / DTLS 端口一致性、
  TCP relay 段、成员与 secret；**未读取或校验 `alt_listen` / `alt_port`**。
- `src/cluster.rs:171` `Hello` 字段：`listen_port` / `tls_port` / `dtls_port` /
  `tcp_relay_ports` / member_count / member_digest；无 RFC 5780 字段。
- `src/cluster.rs:531` `NodeKey::new` 使用请求本地端口作为归属键 `listen_port`；
  `src/cluster.rs:2234` `owner_local` 按端口取本实例第一个匹配 socket（双 IP 时是绑定时
  的第一个地址）。
- `.trellis/spec/backend/turn.md:253-254`：「同机多实例下 `--alt-listen`/RFC 5780 仍不在范围」。
- `docs/book/src/nat-discovery.md:7`：RFC 5780 需要「两个公网 IP × 两个端口 = 四个传输地址」；
  第 31 行起说明多地址共存时除 primary/alt 外只做普通 Binding；第 37 行起解释 wildcard
  必须拒绝（回包源由内核选，会错误判定）。

## 本地复现记录（2026-12-20 CST）

二进制：`target/debug/rstun`（lean 构建，版本 `26.410.109` 工作树，仅用于行为验证）。

### 1) 每成员双 IP + 集群 + `--alt-listen` 可启动

两实例各配两个 loopback IP（A: `.1` primary / `.2` alt；B: `.3` primary / `.4` alt），
共享 `--listen` 端口 `35780`、`--alt-port 35781`、`--cluster-listen` 端口 `35970`：

```bash
rstun server --listen 127.0.0.1:35780 --alt-listen 127.0.0.2:35780 --alt-port 35781 \
  --turn --realm r --auth-secret s --auth-user u --auth-pass p \
  --cluster-listen 127.0.0.1:35970 \
  --cluster-peer a@127.0.0.1:35970 --cluster-peer b@127.0.0.3:35970 \
  --cluster-instance-id a
# B 同上，--listen 127.0.0.3:35780 --alt-listen 127.0.0.4:35780 --cluster-listen 127.0.0.3:35970
```

观测：两进程均保持运行；日志出现 `RFC 5780 enabled ... primary=127.0.0.1:35780
other_ip=127.0.0.2 other_port=35781`、`listeners=6`（4 个 plan UDP socket + 2 个 TCP
listener，见下方「附带观察」）与集群成员表。
说明：该未文档化组合目前**未被启动校验拒绝**；但 `alt_port` 未纳入集群一致性校验，
TURN 在 plan/alt 端口的契约也未验证，不声称已正式支持。

**附带观察**：`src/main.rs:973-976` 对 `plan` 的 `tcp_listeners()` 无条件加入
`tcp_addresses`（不受 `--tcp` 开关控制），因此 `--alt-listen` 会在不传 `--tcp` 时也监听
两个 IP 的 TCP primary 端口（本地日志 `listeners=6` 即 4 UDP + 2 TCP）。该现象与
`--tcp` 的帮助文字不一致，属于相邻待确认项，不在本次结论内改动。

### 2) 共享 IP 池（EXVlan 形态）启动失败

实例 A 占 `127.0.0.1:35790`；实例 B 使用 `--listen 127.0.0.2:35790
--alt-listen 127.0.0.1:35790`（把 A 的 IP 当作 RFC 5780 第二 IP），其余集群参数同上：

```
a_poll None b_poll 1
ERROR rstun: rstun: failed to bind error=Address already in use (os error 98)
```

即：`--alt-listen` 需要本机绑定第二个 IP 的同一端口；共享 IP 池的多实例拓扑里该端口
已由其它成员占用，进程只能以裸 bind 错误退出。

## EXVlan 生产拓扑核对（来自归档证据）

- 2026-12-18 生产三实例 A 形态：三个 EIP → 三个私网 IP（`10.254.66.5/.7/.8`），
  `stun-a/b/c` 分别只绑自己的 IP:3478（TLS/DTLS 5349、cluster 34970），DNS 三个 A/TXT；
- RFC 5780 `--alt-listen` 已按三实例约束去掉，限制为「CHANGE-REQUEST 不可保留」，
  EXVlan 当前仅消费 STUN/DNS 多 A，接受该限制；
- 该拓扑属于 T5（每成员只有一个 IP，且同端口被其他成员占用），**任何单实例四 socket
  方案都不可用**；不改协议时的最小路径是 T6 独立单实例双 IP 端点或增配 EIP。

## 结论摘要

- 当前 RFC 5780 是单进程四 socket；多实例共享 IP（EXVlan 形态）不可能在不跨实例发射
  响应的前提下支持。
- 跨实例联邦需要新增集群发射能力、协议版本与安全边界，且 3 实例奇数配对复杂；当前需求
  （EXVlan 已接受限制）不足以支撑投入。
- 推荐：显式拒绝 `--cluster-listen` + `--alt-listen`/`--alt-port`（给出可操作错误），
  文档补齐拓扑矩阵；多实例需要 RFC 5780 时优先独立单实例双 IP 端点（现有能力，无代码改动）。
