# 实现 RFC 5780 跨实例联邦（集群 `--alt-peer`）

## Goal

让多实例集群在**成员各自只拥有一个 IP、共享同一监听端口**（如 EXVlan 三实例三 EIP `3478`）
的拓扑下也能提供完整的 RFC 5780 UDP NAT 行为发现：`RESPONSE-ORIGIN` / `OTHER-ADDRESS` 与
`CHANGE-REQUEST` 的换端口 / 换 IP / 两者同时三条路径都能从真实的四地址之一发出响应。

通过**跨实例联邦**实现：每个参与实例绑定自己的 `primary IP:listen_port` 与
`primary IP:alt_port`；把环上下一个成员的对端 socket 作为 `CHANGE-REQUEST` 的远端源地址，
经集群控制连接请求对端从指定本地 socket 发射响应。成员按有向置换环配对，无需任何实例本机
拥有第二个 IP。

## Requirements

- **R1 拓扑与配置**
  - 复用的既有四地址语义不变：`primary = 本实例 concrete IPv4 --listen 地址`，`alt_port`
    为共同第二端口；每个参与成员只绑定自己 IP 的 `listen_port`（已有）与 `alt_port`（新增一个
    UDP socket）。
  - 新增 `--alt-peer <ID>`（仅集群模式）：指定本实例 RFC 5780 的「另一个 IP」所属集群成员 id；
    必须同时显式给 `--alt-port <P>`，不能与 `--alt-listen` 同用。
  - 所有参与成员的 `--alt-port` 必须相同；参与成员集合必须构成**有向置换环/环的并**
    （每个参与成员恰好指向一个不同参与成员，且恰好被一个参与成员指向；支持 2 实例互指、
    3 实例 A→B→C→A 等，非参与成员不绑定 alt 端口、不提供服务）。
  - `--cluster-listen` + `--alt-listen`（单实例本地第二 IP 形态）在集群模式下**明确拒绝**，
    错误信息指向 `--alt-peer` 或独立单实例端点；单实例 `--alt-listen` 行为保持不变。
  - 启用联邦必须提供非空 `--cluster-secret`（防止未认证的集群控制帧触发 UDP 发射）。
- **R2 协议行为**
  - 参与成员的 UDP Binding 响应在 plan socket 上携带 `RESPONSE-ORIGIN` 与对称
    `OTHER-ADDRESS`；`CHANGE-REQUEST` 四条路径（无 / 换端口 / 换 IP / 两者）发出源地址与现有
    单实例语义一致（`other_of(from)` 对称模型），`RESPONSE-PORT` / `PADDING` / 反射防护 /
    鉴权 / FINGERPRINT 行为不变。
  - 仅 UDP 行为发现进入联邦；alt 端口 socket 只服务 STUN Binding（不处理 TURN 方法），
    避免其成为集群归属键/turn relay 的未定义入口；`--tcp` 下联邦成员的 TCP Binding 不返回
    RFC 5780 属性（单实例 TCP 行为不变）。
  - 入口请求的反射防护与速率限制仍在入口执行；只有通过入口认证/防护的请求才会触发远端发射。
- **R3 集群协议与校验**
  - `HELLO_VERSION` 升级（3 → 4）并携带联邦元数据（本实例 `listen_ipv4`、`alt_port`、
    `alt_other_ipv4`）；跨成员校验环的合法性、端口一致、IP 唯一与置换性质；不合法**拒绝启动**。
  - 启用联邦时启动握手要求所有成员可达以完成环校验（未启用联邦时保持既有「不可达仅警告」）。
  - 新增内部帧用于「从指定本地 socket 向客户端发射已生成的 Binding 响应」，经现有控制连接
    请求/应答（有超时与显式失败），不新增 UDP 数据面端口、不新增指标名。
- **R4 失败语义**
  - 普通 Binding 与仅换端口（本机 socket）不依赖其他成员；需要对端发射的路径在对端不可达/
    超时/拒绝时回 `500 Server Error`（由入口本地 socket 发出），不静默丢、不伪装 NAT 过滤。
  - 对端只允许从自己确实绑定的联邦 plan socket 发射，并校验载荷是合法 STUN Binding 成功响应
    且 `RESPONSE-ORIGIN` 等于目标 socket；超限/非法帧拒绝并记录日志。
- **R5 兼容与发布**
  - 默认无 `--alt-peer` 的单实例与集群路径行为不变（除 HELLO 版本升级导致的集群全组同版本
    重启要求）。
  - 文档同步（nat-discovery / turn / cli / README / spec）、`CHANGELOG.md` Unreleased、
    `check-docs.sh` 通过；HELLO v4 升级注意写入发布说明（类似 `26.410.109` v2→v3）。
  - lab/单测覆盖 2 实例互指、3 实例环（EXVlan 形态）、四路径真实回包源、对端缺失 500、
    跨实例 TURN 回归、安全拒绝路径。

## Out of Scope

- 不实现 `--alt-listen` 的每成员双 IP 正式化（保留现状；集群模式下拒绝）。
- 不支持 IPv6、TCP/TLS/DTLS 的跨实例行为发现（仅 UDP）。
- 不改变单实例 `--alt-listen` 的四 socket 实现、不新增外部依赖、不新增指标名。
- 不涉及 EXVlan 生产切换/DNS/防火墙变更（实施完成后仅在发布后通知）。

## Acceptance Criteria

- [ ] `--alt-peer <ID> --alt-port <P>` 在 2 实例互指与 3 实例环配置下启动成功；错误环
      （自指、缺目标、重复目标、alt_port 不一致、非参与成员被指向、缺 `--cluster-secret`）
      启动即拒绝并给出可操作错误。
- [ ] 3 实例环上对每个入口四路径（无/换端口/换 IP/两者）断言**真实 recvfrom 源地址**与
      `RESPONSE-ORIGIN`/`OTHER-ADDRESS` 正确；客户端直接探测 OTHER-ADDRESS 也能得到对称响应。
- [ ] 对端不可达/超时时，需远端发射的路径返回 `500 Server Error`；普通 Binding 与换端口仍工作。
- [ ] 对端拒绝非 plan socket、非法 STUN 响应/错误 origin、超限帧（单测）；集群 TURN 多实例
      lab 回归全绿；单实例 `frozen`/RFC 5780 现有用例不变。
- [ ] `HELLO_VERSION=4` 混版本握手被拒绝并给出明确错误；文档、CHANGELOG、`check-docs` 全绿；
      CI（Linux/macOS/Windows、lean/full）全绿。
