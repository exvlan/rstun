# 设计评估：RFC 5780 `--alt-listen` 在多 IP / 多实例拓扑下

## 1. 当前实现与约束（事实）

### 1.1 四 socket 模型

- `src/rfc5780.rs:31` `Plan { primary: ip1:p1, other_ip: ip2, other_port: p2 }`
  - `sockets()`（`src/rfc5780.rs:132`）固定返回 4 个 UDP 地址：
    `ip1:p1`（primary）、`ip2:p1`、`ip1:p2`、`ip2:p2`；
  - `tcp_listeners()`（`src/rfc5780.rs:147`）只在 `ip1:p1` / `ip2:p1` 开 TCP；
  - `other_of(local)`（`src/rfc5780.rs:160`）按「换 IP + 换端口」求对角；
  - `changed(local, request)`（`src/rfc5780.rs:173`）按 `CHANGE-REQUEST` 选回包源 socket。
- `src/main.rs:903` `resolve_listen`：`--alt-listen` 启用 plan；primary 是命令行顺序第一个
  IPv4 `--listen`；`--alt-port` 缺省为 `--listen` 端口 + 1；两者必须同族、不同 IP、不同端口。
- `src/main.rs:966` `bind`：先绑定 `plan.sockets()` 的四个 UDP socket，再补充 `--listen` /
  `--listen-v6` 中不在四 socket 内的普通地址；任何一个 bind 失败则整体启动失败。
- `src/main.rs:825` `ServerContext::addresses`：只有 `plan.is_plan_socket(local)`
  （`src/rfc5780.rs:127`）的 socket 才携带 `RESPONSE-ORIGIN` / `OTHER-ADDRESS`；
  `response_route` 也只对 plan socket 应用 `CHANGE-REQUEST`（其余 socket 忽略该属性）。
- `--alt-listen` 下的额外 `--listen` 地址与全部 `--listen-v6` 永远只做普通 Binding。

**硬前提**：同一进程必须能同时绑定 `ip1:p1`、`ip2:p1`、`ip1:p2`、`ip2:p2` 四个本地 UDP
socket；否则 `bind()` 直接 `failed to bind`（启动失败）。这是「一个包从哪个 IP/端口发出」无需
平台相关 `IP_PKTINFO` 的实现代价，也决定了多实例能否支持。

### 1.2 多实例集群与 RFC 5780 的交叉点

- `src/main.rs:1308` `build_cluster` 只校验 `--listen` / `--listen-v6`、
  `--turn-tls-listen`、`--turn-dtls-listen` 的端口一致性与 TCP relay 段；
  **没有检查 `--alt-listen` / `--alt-port`**。
- `src/cluster.rs:171` `Hello` 仅携带 `listen_port`、`tls_port`、`dtls_port`、
  `tcp_relay_ports`、成员数与摘要；**不包含 RFC 5780 plan 信息**。
- `src/turn.rs` 集群归属键为 `(client_ip, client_port, transport, listen_port)`；
  `NodeKey::new`（`src/cluster.rs:531`）使用请求到达 socket 的**端口**。
  plan 的 `alt_port` 会自然成为另一个 `listen_port` 维度，但既不在集群配置校验内、
  也不在 `HELLO` 一致性检查内；`owner_local`（`src/cluster.rs:2234`）按端口找到本实例
  「第一个」该端口 socket（双 IP 时可能是 `ip1` 而非请求到达的 `ip2`），relay 绑定 IP
  在双 IP 场景下是隐含取第一个地址。
- `.trellis/spec/backend/turn.md:253-254` 明确写「同机多实例下 `--alt-listen`/RFC 5780
  仍不在范围」；`docs/book/src/nat-discovery.md` 也未说明集群场景。
- 代码在 `--cluster-listen` + `--alt-listen` 同时出现时**不拒绝**：
  - 若每个成员各自拥有两个可用 IP（四个 plan socket 都能本机绑定），进程能启动，
    STUN Binding 的 RFC 5780 四 socket 路径在本实例内工作；但该形态未文档化、无测试，
    `alt_port` 不一致、TURN 从 plan/alt 端口进入时的集群键/relay IP 语义未审计。
  - 若成员只各有一个 IP（如 EXVlan 三实例共享三个 IP 各占 `3478`），第二个成员尝试
    绑定另一成员的 `ip:3478`，在 `bind()` 处以
    `failed to bind error=Address already in use (os error 98)` 退出；错误信息没有指出
    这是拓扑不满足 RFC 5780 的四 socket 前提。

### 1.3 本地验证证据

见 `research/assessment.md`：

- 两实例「每成员双 IP」loopback 实验：`--cluster-listen` + `--alt-listen` 启动成功，
  各自 `listeners=6` 并打印 `RFC 5780 enabled`（证明该组合未被校验拒绝，且本机四 socket
  可绑定）。
- 单机共享 IP 形态实验：实例 A 占 `127.0.0.1:35790`，实例 B 的 `--alt-listen` 指向 A 的地址，
  B 启动失败 `Address already in use (os error 98)`。

## 2. 拓扑支持矩阵

| 拓扑 | 四 socket 归属 | 现状 | 说明 |
| --- | --- | --- | --- |
| T1 单实例、单 IP | 不可能 | 不支持（启动拒绝 wildcard / 缺 second IP） | RFC 5780 本身需要两个 IP |
| T2 单实例、两个 IP | 同一进程本机绑定 | **支持** | 即现有 `--listen ip1:3478 --alt-listen ip2:3478 --alt-port 3479` |
| T3 单实例、多于两个 IP | 仅 primary + alt 参与 plan | **部分支持** | 其余 `--listen` / `--listen-v6` 只做普通 Binding（文档已写明） |
| T4 多实例、每个成员各有两个公网 IP | 每个成员自己绑定四 socket | **未文档化/未测试**（当前可启动） | STUN 四 socket 路径在本实例内可用；集群对 `alt_port`、TURN 在 alt 端口的键/relay 语义未验证；需正式化后才可声称支持 |
| T5 多实例、单机共享公网 IP 池（EXVlan 三实例三 EIP） | 任一实例都无法绑定第二个 IP 的 `3478` | **不支持** | 现实现直接 bind 失败；无跨实例回包能力 |
| T6 多实例 + 独立单实例 RFC 5780 端点（专用两个 IP/端口或新 EIP） | 该单实例本机绑定 | **运维可行（现有能力）** | 不改协议；需额外 EIP/端口与 DNS/客户端配置，NAT 行为发现端点与业务端点分离 |

## 3. 候选方案对比

### 方案 A：保持单进程四 socket，显式护栏 + 文档（推荐）

**做法**

- RFC 5780 继续要求**单个进程**拥有四个 socket。
- 在 `build_cluster` 中**显式拒绝** `--alt-listen` / `--alt-port` 与 `--cluster-listen` 同时出现，
  错误信息说明「RFC 5780 需要单进程绑定两个 IP × 两个端口，集群成员共享监听端口；
  请移除 `--alt-listen`，或为 NAT 行为发现单独部署单实例双 IP 端点」。
  （若后续确有「每成员双 IP 集群」需求，再按方案 B 单独立项。）
- 更新 `docs/book/src/nat-discovery.md`、`docs/book/src/turn.md`、`docs/book/src/cli.md`、
  README 与 `.trellis/spec/backend/turn.md`，加入拓扑矩阵与 EXVlan 形态说明。
- 单实例路径、`RESPONSE-PORT` / `PADDING`（无需 `--alt-listen`）字节不变。

**代价**：小（约 0.5–1 人日：校验 + 单测 + 文档 + 检查）。

**风险/取舍**：
- 当前「每成员双 IP 集群」若已有潜在用户，会被拒绝；但该组合从未文档化/测试，且
  `alt_port`/TURN 交错语义未定义，显式拒绝符合项目「宁可拒绝启动，不静默半支持」原则。
- EXVlan 三实例三 EIP 形态仍无 RFC 5780；但该限制已被对方接受，且可通过 T6 运维补足。

**兼容性**：默认无 `--alt-listen` 的集群配置不变；不涉及 `HELLO_VERSION`/线协议；
仅影响同时写了 `--cluster-listen` 与 `--alt-listen` 的配置（此前在共享 IP 形态也会 bind
失败，在双 IP 形态属于未定义支持）。

### 方案 B：正式支持「每成员双 IP」集群

**做法**

- 允许 `--cluster-listen` + `--alt-listen`，但要求每个成员本机绑定自己的四 socket；
  将 RFC 5780 配置（是否启用、`alt_port`）纳入集群握手一致性校验（可能需要
  `HELLO_VERSION` 4，或至少启动时校验成员一致）；
- 明确并测试 `alt_port` 作为集群归属键端口时的行为、`owner_local` 在双 IP 下的 relay IP
  选择、TURN 是否允许从 plan 的第二 IP / alt 端口进入（或限制这些 socket 仅服务 Binding）；
- 新增 lab/单测覆盖 STUN 三条 `CHANGE-REQUEST` + 跨实例 TURN 回归。

**代价**：中（约 2–4 人日，含协议/兼容性与测试）。

**风险**：`HELLO` 变更带来升级窗口与文档更新；双 IP 下 `owner_local` 取第一个同端口 socket
可能让 relay 绑定 IP 与入口 IP 不一致，需要明确契约；不解决 EXVlan T5（共享 IP）形态。

### 方案 C：集群协作联邦（跨实例发射响应）

**做法**

- 每个实例只绑定自己 IP 的 `primary`/`alt_port` socket；把另一成员的 IP 当作 `other_ip`；
- 对 `CHANGE-REQUEST` 需要从对端 socket 发出的响应，通过集群内部帧请求对端按指定本地
  socket 向客户端发送已生成的 Binding 响应（新增帧类型/HELLO 能力字段；必须带 HMAC/成员
  校验与严格大小/速率上限）；
- 需要定义对端不可达/超时语义（建议 `500 Server Error` 而不是静默丢/伪装过滤），
  反射防护与统计计数如何在入口/对端记账；
- 成员配对问题：只有成对成员才能对称互换 `OTHER-ADDRESS`；奇数成员（3 实例）无法完整两两
  配对，除非引入每个 socket 多套 plan/端口或牺牲部分成员不参与，集中配置复杂。

**代价**：高（约 1–2 周：协议版本、安全审计、配对拓扑校验、lab/回归、发布兼容）。

**风险**：
- 跨实例 UDP 发射面扩大反射/放大攻击面；集群无 secret 的私有部署信任边界、成员宕机时的
  NAT 判定误导风险；
- 3 实例 EXVlan 拓扑仍不能自然完整覆盖（需配对或额外成员设计）；
- 与「A 形态入口回推」不同，RFC 5780 请求不需要分配状态，跨实例新增无状态发射权限，需要
  更严格限流/校验。

**结论**：当前无明确需求，投入产出比低；列为未来重估项。

### 方案 D：运维/基础设施方案（不改协议）

- **D1 独立单实例 RFC 5780 端点**：为 NAT 行为发现单独部署一个单实例 `rstun`，绑定两个公网
  IP（现有 `--alt-listen` 能力即可），DNS 可单独给发现域名；与多实例 TURN/STUN 端点解耦。
  代价：需要 2 个可用公网 IP/端口；风险最低、零代码/协议变更。
- **D2 每成员第二公网 IP**：给每个集群成员增加第二个公网 IP 并采用方案 B；三实例需 3 个
  额外 EIP，且仍需方案 B 的代码正式化。
- **D3 降低目标**：只支持 `RESPONSE-PORT` / `PADDING`（无需 `--alt-listen`），接受 NAT
  过滤类型判定退化；EXVlan 现状即此，无需动作。

## 4. 推荐结论

**推荐方案 A（护栏 + 文档 + 必要的单测）作为近期落地；多实例场景若确需 RFC 5780，优先采用
方案 D1（独立单实例双 IP 端点）。暂不实施方案 C（集群联邦），方案 B 仅在出现明确的
「每成员双 IP 集群」需求时另立任务。**

理由：

1. RFC 5780 的判据是**回包真实源 IP/端口**；在单机共享 IP 池的三实例拓扑里，任何单实例都
   不拥有第二份 `ip:3478`，只有跨实例发射才能实现，而这会把 STUN 无状态服务变成集群依赖
   路径并引入新的 UDP 发射安全面；当前 EXVlan 仅消费 STUN、已接受该限制。
2. 方案 A 不改变任何已发布二进制路径与默认行为，能消除「`--alt-listen` + `--cluster-listen`
   被接受但拓扑不满足时只报裸 `Address already in use`」的误导，并把支持边界写进文档单一
   真源。
3. 若未来有真实需求，方案 B 是较小、无跨实例发射风险的中间步（先解决每成员自有双 IP）；
   方案 C 只有在方案 D 的 IP/运维代价不可接受且需求明确时才值得重估。

## 5. 推荐方案的实现设计草案（方案 A，待授权后实施）

### 5.1 校验位置

- `src/main.rs::build_cluster`（`src/main.rs:1308`）：在现有参数校验前/后增加：
  - 若 `args.alt_listen.is_some() || args.alt_port.is_some()`，返回明确错误：
    `--alt-listen/--alt-port belong to RFC 5780's single-process four-socket plan and cannot be combined with --cluster-listen; remove it or run a dedicated single-instance RFC 5780 endpoint with two public IPs`
  - 保留 `resolve_listen` 自身对单实例（非集群）的既有校验与行为。
- 可选：在 `--alt-listen` 的 CLI help / `docs/book/src/cli.md` 里补一句「not with
  `--cluster-listen`」，并在启动日志/错误中给出拓扑提示。

### 5.2 文档更新点

- `docs/book/src/nat-discovery.md`：新增「多实例 / 多 IP 拓扑」小节与 T1–T6 支持矩阵，
  明确 EXVlan 形态（三实例共享公网 IP 池）不可用，给出 D1 独立端点建议。
- `docs/book/src/turn.md`：多实例表「部署前提」补一句 RFC 5780 约束与链接。
- `docs/book/src/cli.md`：`--alt-listen` help 说明与集群不兼容（并由 `check-docs.sh` 守护）。
- `.trellis/spec/backend/turn.md`：同步契约（当前只写「同机多实例下不在范围」）。
- `CHANGELOG.md` 的 `## Unreleased`：记录 `--alt-listen` + `--cluster-listen` 明确拒绝。

### 5.3 验收测试点

- 单测：`build_cluster` 在 `cluster_listen` 存在且给 `alt_listen` 或 `alt_port` 时返回错误，
  错误文案包含 `--cluster-listen` 与 `--alt-listen` 且不改变无 alt 配置的通过路径。
- 回归：现存 RFC 5780 单实例测试（`alt_listen_builds_the_four_socket_plan`、
  `rfc5780_change_*`、interop `rfc5780` 项）全绿；`cargo fmt --all -- --check`。
- 文档：`bash script/ci/check-docs.sh --no-build` 通过（help 片段同步）。
- 手工/脚本证据：`rstun server --cluster-listen ... --alt-listen ...` 立即以明确错误退出，
  不再在 bind 阶段报裸 `Address already in use`。
- 若选择方案 D1，无需代码测试（沿用现有单实例 `--alt-listen` 测试与 lab）。

### 5.4 发布/回滚与风险

- 无依赖/协议变更；`HELLO_VERSION` 保持 3；无头、无迁移。
- 回滚：还原 `build_cluster` 校验与文档即可（单 commit）。
- 发布注意：CHANGELOG 记一条**行为收紧**——此前允许但未文档化的
  `--cluster-listen` + `--alt-listen` 组合现在会在启动时被明确拒绝（共享 IP 形态此前本来
  就会 bind 失败；每成员双 IP 形态若需要应走后续方案 B）。

## 6. 未来重估方案 C 的边界（备查）

若重估集群协作联邦，至少需明确并在设计中逐项验证：

1. 成对成员映射与奇数成员策略（EXVlan 3 实例不能自然两两配对）；每成员至少哪些 socket
   参与 `OTHER-ADDRESS` 对称关系；
2. 内部帧的认证（`--cluster-secret` / HMAC）、目标本地 socket 存在性、载荷最大尺寸、
   每源/全局速率与反射防护记账；
3. 发射失败的客户端可见语义（`500` vs 忽略）与统计/日志；对端宕机是否影响普通 Binding；
4. `HELLO_VERSION` 升级与全组重启/回滚；`frozen` 默认路径不变；
5. Lab 验收：三实例/两实例下 RFC 5780 四条地址路径的**真实回包源地址**断言 +
   connected UDP TURN 不退化。
