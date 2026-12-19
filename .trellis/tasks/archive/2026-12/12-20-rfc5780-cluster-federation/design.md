# 设计：RFC 5780 跨实例联邦（`--alt-peer`）

## 1. 背景与目标拓扑

现有 `rfc5780::Plan` 是**单进程四 socket**：一个进程必须同时绑定
`ip1:p1` / `ip2:p1` / `ip1:p2` / `ip2:p2`。多实例共享 IP 池拓扑（EXVlan：三实例分别绑定
`10.254.66.5/.7/.8:3478`，EIP 1:1 NAT）中每个实例只有一个 IP，无法在本地绑定第二个 IP 的
`3478`（锁死其他成员）。

联邦方案把「第二个 IP」的 socket 放到**另一个集群成员**上，用控制连接请求其代为发射已生成
的 Binding 响应；每个参与成员只额外绑定自己 IP 的 `alt_port` 一个 UDP socket。

### 1.1 成员拓扑：有向置换环

参与者集合 P 上每个成员指定一个 `other` 成员（`--alt-peer <ID>`），要求：

- `other != self`；
- 每个参与者的 `other` 也是参与者；
- 每个参与者恰好被一个参与者指向（`other` 映射是 P 上的双射，即若干有向环的并）。

这样每个参与者的 `alt` socket 有**唯一前驱**（谁把它当 other）与唯一后继（它的 other 是谁），
可对称定义四地址语义，无需为每个 socket 维护多套 plan。

示例（EXVlan 三实例，共同 `--alt-port 3479`）：

| 实例 | `--listen` | `--alt-peer` | 绑定 socket |
| --- | --- | --- | --- |
| a | `10.254.66.5:3478` | `b` | `10.254.66.5:3478`、`10.254.66.5:3479` |
| b | `10.254.66.7:3478` | `c` | `10.254.66.7:3478`、`10.254.66.7:3479` |
| c | `10.254.66.8:3478` | `a` | `10.254.66.8:3478`、`10.254.66.8:3479` |

对入口 a：`ip1=a, ip2=b, p1=3478, p2=3479`，四地址 = `a:3478, b:3478, a:3479, b:3479`；
`a:3478` 与 `a:3479` 在 a 本地，`b:3478`/`b:3479` 由 b 代发。`b` 自己的入口对是 `(b, c)`；
`c` 的是 `(c, a)`。三组对覆盖全部实例，没有额外 IP。

> 2 实例时 A→B、B→A 是长度为 2 的同一对（对称）；3 实例用三环；4 实例可 4 环或两对。
> 不参与联邦的成员（`--alt-peer` 未设）不绑定 alt 端口；但若它被某人选作 `--alt-peer`
> 或链路指向非参与者，HELLO 校验拒绝。

### 1.2 为什么同一 `alt_port` 足够

所有参与者绑定同一 `listen_port`（现有集群要求）和同一 `alt_port`（新增集群一致性校验）。
每个参与者的本地 socket 集合固定为：

- `self_ip:listen_port`（已有 UDP `--listen` socket）
- `self_ip:alt_port`（新增，仅 STUN Binding）

任意入口的四地址里，两个本地 socket 都在自己这里，另两个在 `other`（后继）成员那里；
不需要成员之间动态约定端口，也避免启动时绑定顺序依赖（`bind` 阶段只绑自己的两个 socket）。

## 2. CLI / 配置校验

### 2.1 新参数

- `--alt-peer <ID>`：仅与 `--cluster-listen` 一起使用；值必须是集群成员 id（来自
  `--cluster-peer` 或自身 id，禁止等于自身）。
- `--alt-port <P>`：与 `--alt-peer` 同时使用且必须显式给出（不默认 `listen_port+1`，
  避免静默打开未在防火墙放行的端口）；所有参与成员必须相同。
- 互斥：
  - `--alt-peer` 不能与 `--alt-listen` 同用；
  - `--cluster-listen` 与 `--alt-listen` / 单独 `--alt-port` 组合**拒绝启动**，提示改用
    `--alt-peer` 或独立单实例 RFC 5780 端点；
  - 单实例（无 `--cluster-listen`）保持现有 `--alt-listen` / `--alt-port` 语义不变。
- 联邦启用需要：
  - 非空 `--cluster-secret`（若配置了公网/通配集群时既有校验已强制 secret；联邦进一步要求
    即使私有地址也必须显式 secret）；
  - 本实例有且仅有一个 concrete IPv4 `--listen` 作为 `listen_ipv4`（`--listen-v6` 不参与，
    其余 `--listen` 地址只做普通 Binding）；
  - `alt_port != listen_port`，且不与 `--turn-tls-listen` / `--turn-dtls-listen` /
    `--cluster-listen` 端口冲突（本地 bind 也会兜底，但提前给出清晰错误）。
- `--alt-peer` 目标必须存在于成员表中；目标是否合法（参与、端口一致、成环）在 HELLO 校验阶段
  确认。

### 2.2 `ops.rs` / 文档

- `Args` 增加 `alt_peer: Option<String>`；`ops.rs` env 映射（如有 `RSTUN_*` 约定）同步；
- `docs/book/src/cli.md` help 快照由 `check-docs.sh` 守护；`nat-discovery.md` / `turn.md` /
  README / `.trellis/spec/backend/turn.md` 更新拓扑与升级说明。

## 3. 集群 HELLO v4 与校验

### 3.1 HELLO 布局

`HELLO_VERSION` 3 → 4。在现有字段后（id 之前或之后固定位置；实现选固定位置并加长度校验）
追加 10 字节：

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `listen_ipv4` | `[u8;4]` | 本实例用于联邦的 concrete IPv4 `--listen` 地址；未启用/无则 `0.0.0.0` |
| `alt_port` | `u16` | 联邦 alt 端口；`0` = 本实例未参与 |
| `alt_other_ipv4` | `[u8;4]` | 本实例 `--alt-peer` 目标的 `listen_ipv4`；未参与为 `0.0.0.0` |

版本不匹配时继续走现有 `cluster HELLO version N is not supported (expected 4)` 拒绝路径。
`Hello::decode` 对旧 3 长度/新 4 长度严格校验。所有集群成员（即使未启用联邦）都必须升级到
HELLO v4（全组同版本重启，发布说明明确）。

### 3.2 校验规则（启动握手）

`Cluster::handshake` 收集所有可达 peer 的 `Hello`（不再丢弃返回值），并保留
`peer_hellos: HashMap<String, Hello>`：

1. 既有成员表/端口/TCP relay 校验不变。
2. 本实例启用联邦（own.alt_port != 0）→ 要求**所有其他成员**都必须成功交换 HELLO
   （否则启动失败：错误说明「RFC 5780 federation needs all members reachable at startup to
   validate the four-address ring」）。未启用联邦保持既有「不可达仅警告」。
3. 若任何成员 `alt_port != 0`（启用联邦），收集所有 `alt_port != 0` 的成员 E 及全部成员全集 M：
   - 每个 `e ∈ E`：`listen_ipv4` 为 concrete 且非 `0.0.0.0`、`alt_port != 0`、
     `alt_other_ipv4 != 0.0.0.0` 且 `!= 自身 listen_ipv4`；
   - 所有 `e ∈ E` 的 `alt_port` 相等；
   - 所有成员 `listen_ipv4` 非零时互不重复（参与者的必须非零）；
   - 每个 `e ∈ E` 的 `alt_other_ipv4` 必须恰好匹配某个 `t ∈ E` 的 `listen_ipv4`（不能指向
     非参与者或不存在成员）；
   - 目标计数：每个 `t ∈ E` 恰好被一个 `e ∈ E` 指向（双射/置换；同时覆盖无自指、无重复目标）。
4. 若本实例未启用联邦但发现其他成员 alt_port != 0：按规则 3 仍要求所有成员（包括自己）参与？
   不参与成员 `alt_port=0` 允许作为普通成员；但若有人指向它（它是某人 other）则规则 3 的目标
   必须属于 E 会拒绝。即允许「部分成员组成置换子集」，其余成员纯普通；但启动握手时若本地
   未启用联邦且看不到全部 peer（不可达），无法完整校验环？只有启用联邦的成员需要严格校验；
   未启用者若收到某 peer Hello 的 alt 字段做**逐对一致性校验**（alt_port 相同或一方为 0、
   向非参与者指向仅在全局可见时拒绝）。为简化并避免未参与成员漏检，要求：**集群中只要有任一
   成员声明 alt_port != 0，所有成员启动握手都必须可达并做全环校验**；本地未启用时也同样严格
   （若某个 peer 不可达则拒绝启动），确保任何成员都不会在环不完整时上线。错误信息同 2。
5. 长连接重连 HELLO：沿用 `verify_hello` 做逐对基本一致性检查（版本、成员表、端口、
   federation 字段的静态合法性与 alt_port 相等规则），并用更新后的 `peer_hellos` 缓存；
   与启动时全局环不一致时拒绝连接（记录 warn，不影响已启动实例的本地普通 Binding）。

> 运行时 `Cluster` 保存 `peer_hellos`，供构造/刷新联邦拓扑（`ClusterRfc5780`）。

## 4. 运行期数据路径

### 4.1 绑定与 context 结构

- `build_cluster` / `resolve_listen` 阶段识别联邦配置：在本地 UDP 绑定集合中追加
  `listen_ipv4:alt_port`（仅启用联邦的实例）；该 socket 只服务 STUN Binding，不进入 TURN 处理。
  - `respond_to_datagram`（或 `serve_udp`）需知道该 socket 是联邦 alt socket：可给
    `ServerContext` 增加 `rfc5780` 模式与本地 socket 角色表；命中 alt socket 时跳过
    `turn.handle`，直接走 `decide_guarded`。
  - `--tcp` 下联邦模式的 TCP Binding 不返回 `RESPONSE-ORIGIN`/`OTHER-ADDRESS`（仅 UDP
    联邦；单实例 TCP 行为不变）。
- `ServerContext.rfc5780` 从单一 `Option<Plan>` 扩展为：
  - `Local(Plan)`：现有单实例四 socket 行为不变；
  - `Federated(ClusterPlan)`：由校验后的成员 Hello 得出：
    - `self_ip`, `primary_port`, `alt_port`；
    - `successor`（`--alt-peer` 目标：id、listen_ipv4、Member 地址）；
    - `predecessor`（指向本实例的唯一成员：id、listen_ipv4）；
    - `member_by_ip` 查找表（id ↔ listen_ipv4/SocketAddr）。
  - 非启用实例：`None`（原有行为）。
- 启动顺序调整：`Cluster::bind` → 收集/校验 HELLO（`handshake`）→ 构造 `ClusterPlan` 写入
  `ServerContext` → `cluster.start(...)` → 启动各 listener。现有 `Cluster::bind` /
  `handshake` 不依赖 `ServerContext`，仅需在 `run` 中把 handshake 提前到 `start` 之前；
  若 `start` 必须早于 handshake（测试便利），可让 `Cluster` 内部保存 plan 并用
  `Arc<OnceLock<...>>` 共享到 context，实现时择一并保持测试顺序可调。

### 4.2 本地入口的 plan 上下文（关键不变量）

对本地联邦 socket，给定请求到达地址 `local`：

| `local` | 使用的四地址对 | `other` |
| --- | --- | --- |
| `self_ip:primary_port` | `(ip1=self_ip, ip2=successor_ip, p1=primary, p2=alt_port)` | 后继 |
| `self_ip:alt_port` | `(ip1=predecessor_ip, ip2=self_ip, p1=primary, p2=alt_port)`（本实例是该对的 diagonal/alt socket） | 前驱 |

- `addresses(local)`：返回 `origin=local`，`other=opposite(local)`（沿用现有对称模型
  `other_of`，与单实例语义一致）。
- `CHANGE-REQUEST`：
  - 在 `self_ip:primary_port` 到达：按后继对把 `(ip,port)` 翻转；结果落入
    `self primary` / `self alt`（本地）或 `successor primary` / `successor alt`（远端）。
  - 在 `self_ip:alt_port` 到达：按前驱对翻转（该 socket 是前驱对的 diagonal）；结果落入
    `self primary` / `self alt`（本地）或 `predecessor primary` / `predecessor alt`（远端）。
- 响应属性：`RESPONSE-ORIGIN=from`；`OTHER-ADDRESS=opposite_in_that_pair(from)`；与单实例
  `other_of(from)` 模型逐字节一致（包括 `change-port` / `change-ip` 的当前对称行为）。
- 直接探测 `OTHER-ADDRESS`（如入口 a 的 other 为 b，探测 `b:alt_port`）：到达 b 的 alt socket
  → b 用前驱（a）对响应，`RESPONSE-ORIGIN=b:alt_port`、`OTHER-ADDRESS=a:primary_port` 对称成立。
- 入口 a 的 primary 作为 c 的 other-IP primary 同时可能收到 c 的 change-ip 发射请求；远端发射
  由 c 生成字节、a 仅按帧指定 socket 代发，不会误用 a 自己的对上下文。

### 4.3 响应路由与远端发射

现有 `response_route` 返回 `(from, to, addresses)`，`respond_to_datagram` 只支持
`context.socket_for(from)` 本地发送。扩展：

1. `ResponseRoute`/`Decision` 增加远端目标信息（peer id + `from` socket）；本地与远端共用
   `decide_guarded` 的反射防护估算（入口按响应大小/请求长度检查，行为不变）。
2. 本地目标：走现有 `socket.send_to` 路径。
3. 远端目标：调用 `Cluster::emit_binding(peer_member, target=from, client=to, bytes)`：
   - 复用控制连接（新增 `FrameType::EmitBinding = 0x0D`），使用现有 pending session
     请求/应答机制；超时 `REQUEST_TIMEOUT`（500 ms）；成功收到 ACK 后入口
     `stats.count_answered(Udp)`（与现有入口计数口径一致；对端不重复计 `answered`）。
   - 对端处理（`serve_inbound_frame`）：
     - 只接受已通过 HELLO 的 `peer_id` 发来的帧；要求目标 socket 是本实例当前联邦 plan 的
       两个本地 socket 之一（`self primary` 或 `self alt`；用 `ServerContext.rfc5780` 校验，
       不接受任意本地 UDP socket/通配/非联邦 socket）；
     - 解码 `target endpoint | client endpoint | bytes`（endpoint 支持 v4/v6 编码但仅接受
       v4 目标/客户端；长度受 `MAX_PAYLOAD` 与 UDP 最大载荷上限约束）；
     - 解析 `bytes` 要求为合法 STUN Binding **成功响应**且 `RESPONSE-ORIGIN` 等于 `target`
       （防止被用作任意字节发射器；解析失败/不匹配拒绝）；
     - 从 `target` socket `send_to(bytes, client)`；成功回 `FrameType::Response` ACK（空/状态
       字节），失败回错误状态（含 send 错误）。
   - 若 entry 请求发送失败、超时或对端回错误：入口用**收到请求的本地 socket** 向客户端回
     `500 Server Error`（记录 `warn`，包含 `cluster=emit peer_instance=... client=... target=...`），
     不静默丢；不把该失败包装成 200 响应。
4. 反射防护与安全：
   - 入口仍执行 `reflect_guard`/速率/`max_inflight`；`decide_guarded` 在估算响应时须把远端
     目标的响应大小纳入（逻辑一致）。
   - 联邦启用强制非空 `--cluster-secret`（HMAC 帧）；对端二次校验目标 socket 与响应内容；
     无持久化状态、无新指标名；失败日志复用既有字段风格。
5. 普通 Binding / 只需本机 socket 的 `change-port` 不访问集群；仅 `change-ip` / 两者及在
   alt socket 上需要远端的方向走控制通道。对端宕机时普通 Binding 与换端口仍可用。

## 5. 失败、兼容与回滚

- **对端宕机/不可达**：需远端发射的路径 → `500 Server Error`；入口日志记录；普通 Binding /
  `change-port` 仍 200；直接连接故障对端由其自身缺失的自然超时处理。
- **HELLO v4**：与 v3（`26.410.109`/`.110`）混版本集群在 HELLO 即拒绝；升级需集群全组同版本
  重启（与 `.108→.109` 相同流程），文档与 CHANGELOG 明示；单实例无影响。
- **默认路径**：无 `--alt-peer` 时联邦代码不激活；`frozen` 与现有单实例 RFC 5780 字节不变。
- **防火墙/运维**：每个参与实例新增监听 `primary_ip:alt_port` UDP；EXVlan 需在三个公网 EIP/
  安全组放行 `3479/udp`（或所选 `--alt-port`），`healthz` listeners 计数会 +1（文档/验收预期
  更新）。
- **回滚**：移除 `--alt-peer`/`--alt-port` 配置并回退到无联邦版本，集群全组同版本重启；
  无状态迁移。

## 6. 测试与验收设计

### 6.1 单元测试（不依赖真实网络尽量用现有夹具）

- `build_cluster`：`--alt-peer` 与 `--cluster-listen`/master 成员校验；缺 `--alt-port`、
  `--alt-peer` 与 `--alt-listen` 互斥、`--cluster-listen` + `--alt-listen` 拒绝、无
  `--cluster-secret` 拒绝、alt_port 与其他端口冲突拒绝；未启用路径不变。
- HELLO v4 encode/decode 往返（含未启用/启用两种）、v3 拒绝、旧长度拒绝、环校验：
  2 环通过、3 环通过、自指拒绝、缺目标/目标非参与者拒绝、重复目标（入度 2）拒绝、
  alt_port 不一致拒绝、listen_ipv4 重复/通配拒绝、部分参与者非法指向拒绝。
- 计划/路由纯函数：对每个 `local`（self primary/alt）验证四路径目标 socket 与
  `addresses`（origin/other）表；远端 IP→成员映射；非法 target 拒绝。
- `EmitBinding` 帧：编码/解码往返、超限长度拒绝、对端目标非联邦 socket 拒绝、非法 STUN/
  origin 不符拒绝、成员鉴权（无 secret 不启用）。
- 响应失败语义：mock/short timeout 下决定返回 500（可在 `respond_to_datagram` 层单测/集成）。

### 6.2 Lab（`script/lab/rstun-turn.sh` 新项或 `rstun-interop.sh` 扩展）

- **2 实例互指** loopback（两个 IP 同端口，类似现有 multi-instance-udp 夹具）：
  - A/B 都以 `--alt-peer` 互指、同一 `--alt-port`、`--cluster-secret`；
  - 从 A primary 发无/0x02/0x04/0x06 请求，断言真实 `recvfrom` 源分别为
    `A:p1` / `A:p2` / `B:p1` / `B:p2`，以及 `RESPONSE-ORIGIN`/`OTHER-ADDRESS`；
  - 单独直接向 OTHER-ADDRESS (`B:p2`) 发 Binding，断言源 `B:p2` 与对称 other；
  - 停掉 B 后 A 的 change-IP/both 返回 500，A 本地 no-change/change-port 仍 200。
- **3 实例环（EXVlan 形态）** loopback：A→B→C→A，三入口分别跑上述四路径 + 映射探测，全部
  断言真实源；模拟一个实例关闭的 500 路径。
- **回归**：现有 `multi-instance-{udp,tcp,tcp-relay,tls,dtls}` 全绿；alt socket 上 TURN 请求
  返回 400/不进入集群（按设计）；单实例 RFC 5780 interop（coturn/pion/webrtc/probe）全绿；
  `frozen` 3×17 不变。
- **预检**：`release-preflight` 的 full/lean lab、SBOM、cargo clippy/fmt/test 全绿。

## 7. 风险与待确认点

- HELLO v4 为全局版本变更：即使未使用联邦，集群升级也要全组重启一次；发布说明必须强调。
- 联邦启用时启动握手要求全员可达：与现有「peer 不可达仍启动」不同；若运维希望启动容忍单实例
  短暂不可达，需要额外设计（例如延迟上线 alt socket/本地缓存）；本设计先按「环不完整拒绝启动」
  保证正确性。
- `--alt-peer` 命名/`--alt-port` 必须显式：若希望与单实例一样缺省 `listen_port+1`，可在评审时
  调整。
- 3 环的 EVERY socket 语义依赖现有对称 `OTHER-ADDRESS` 模型（`other_of(from)`）；实现必须以现有
  单实例测试字节/属性断言为准，不顺便改写 RFC 5780 单实例语义。
