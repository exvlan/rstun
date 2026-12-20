# RFC 5780（NAT 行为发现）

四 socket 布局、`CHANGE-REQUEST` / `RESPONSE-PORT` / `PADDING` 的语义，以及部署前必须确认的
回程可用性（EIP 1:1 NAT、丢 UDP 回程的地址）。RFC 5780 §3.1 的映射测试也可走 TCP
（`--tcp` 同时绑定四个 TCP listener），§3.2 的过滤测试只在 UDP 上生效。

RFC 5780 让客户端判断自己处于**哪种 NAT**（映射行为 / 过滤行为），是 P2P 打洞策略的输入。
它需要服务器在**两个公网 IP × 两个端口 = 四个传输地址**上应答：

```
  ip1:port1   ← 客户端从这里开始（DNS / 发现链路里公布的那一个）
  ip1:port2   ┐
  ip2:port1   ├ CHANGE-REQUEST 会把响应改成从这三个之一发出
  ip2:port2   ┘（change-port / change-ip / 两者同时）
```

启用方式（示例用 RFC 5737 的 TEST-NET 地址，替换成你自己的两个公网 IP）：

```bash
rstun server \
  --listen 203.0.113.10:3478 \
  --alt-listen 198.51.100.20:3478 \
  --alt-port 3479
```

- **primary = 命令行顺序里第一个 IPv4 `--listen`**。它必须**写具体 IP**：`0.0.0.0` 与
  `--alt-listen` 同时出现会**直接报错退出**（不静默降级），因为「一个地址一个 socket」
  正是为了知道「这个包是发到哪个 IP 的」。
- `--alt-listen` 是第二个公网 IP（RFC 5780 的 "other address"）；**只取其中的 IP**，
  端口由 `--alt-port` 决定（默认 `--listen` 端口 + 1）。
- 两个 IP 必须同族（v4/v4 或 v6/v6）、互不相同；两个端口必须不同。校验失败一律启动即退出。
- **多地址共存**：`--listen` 可重复，`--listen-v6` 可重复；除 primary 与 alt 之外的所有地址
  （其余 v4 `--listen` + 全部 `--listen-v6`）**只做普通 Binding** —— 不带
  `RESPONSE-ORIGIN` / `OTHER-ADDRESS` / 强制的 `MAPPED-ADDRESS`；UDP 上收到
  `CHANGE-REQUEST` 时按 RFC 5780 §6 回 **`420` + `UNKNOWN-ATTRIBUTES` 列出 `CHANGE-REQUEST`
  （0x0003）**（该 socket 无法换源；TCP 上仍忽略并沿原连接回 200）。`--alt-listen` 存在时
  **必须至少有一个 IPv4 `--listen`**：`--listen-v6` 不计入 primary 选择（`change-ip` 是 v4 语义）。
- **与 `--mapped-address` / `--rfc3489-compat` 的区别**：RFC 5780 路径的成功响应无论
  `--mapped-address` 与否都同时带 `MAPPED-ADDRESS` + `XOR-MAPPED-ADDRESS`；`--mapped-address`
  只是给普通现代响应补旧属性，**不接受**无 magic cookie 的 RFC 3489 客户端。
  `--rfc3489-compat` 的经典响应**不**输出 RFC 5780 属性（`RESPONSE-ORIGIN` / `OTHER-ADDRESS` /
  `PADDING` 等）且与 `--alternate-server` 互斥，不参与集群联邦。

> **为什么 wildcard 必须拒绝（不是「实现限制」而是「必然错答」）**：绑 `0.0.0.0` 时本机所有
> 地址共用一个 socket，回包源地址由内核按默认路由 / 策略路由**替我们挑**（通常是主 IP）。
> 客户端把请求发到第二个地址，回包却从第一个发出 —— 客户端侧 NAT / 防火墙按「请求的目标
> 地址」记账，会直接丢掉这个来自别的地址的回包。而 RFC 5780 的判据**正是回包源地址**，
> 所以这不是精度问题，而是**每个 change/advertise 路径都会给出错误结论**。一个地址一个
> socket，`send_to` 的源地址才等于「请求到达的那个地址」，也才谈得上 `RESPONSE-ORIGIN`
> 与 `OTHER-ADDRESS` 的语义。
>
> `RESPONSE-ORIGIN` 的值**故意保持**「发响应那个 socket 的本地地址」：云主机上 EIP 是
> 1:1 NAT，客户端拿到的回包源会被映射成公网地址；把属性改成公网地址反而会让
> 「属性值 ≠ 实际回包源」，破坏客户端用真实源地址做的校验。

常见形态是「两个 v4 入口 + 一个 v6 入口，只在其中一个上开 5780」：

```bash
rstun server \
  --listen 10.0.0.5:3478 --listen 10.0.0.8:3478 \
  --alt-listen 10.0.0.7:3478 --alt-port 3479 \
  --tcp --listen-v6 [::]:3478
# 10.0.0.5:3478（primary）与 10.0.0.7:* 四 socket 参与 5780；
# 10.0.0.8:3478 与 [::]:3478 只做普通 Binding。
```

## 实现要点：四个 socket，不要 `IP_PKTINFO`

本服务单实例 `--alt-listen` 在 UDP 上绑定四地址；`--tcp` 同时绑定**四个 TCP listener**
（`ip1:p1`、`ip1:p2`、`ip2:p1`、`ip2:p2`），使 TCP 响应里的 `OTHER-ADDRESS` 真正可达
（RFC 5780 §3.1 的映射测试可走 TCP；§3.2 过滤测试的 `CHANGE-REQUEST` 在 TCP 上仍被忽略）。

常见做法是绑一个 `0.0.0.0` 的通配 socket，再用 `IP_PKTINFO` / `IPV6_RECVPKTINFO` 取出每个
datagram 的**目的地址**。那是平台相关代码（Linux/Windows/BSD 各一套，Rust 标准库不给）。

本服务反过来：**每个地址各绑一个 socket**（`ip1:p1`、`ip1:p2`、`ip2:p1`、`ip2:p2`），于是

| 问题                       | 答案                                                                          |
| -------------------------- | ----------------------------------------------------------------------------- |
| 这个包发到哪个 IP / 端口？ | 处理它的那个 socket 的 `local_addr()`                                         |
| 回包要从哪儿发出？         | 在**目标地址对应的那个 socket** 上 `send_to`（源地址就是它）                  |
| `RESPONSE-ORIGIN` 填什么？ | 应答 socket 的本地地址                                                        |
| `OTHER-ADDRESS` 填什么？   | 相对该 socket「换 IP + 换端口」的那一个（对称，从四个中的任一个进来都有意义） |

`CHANGE-REQUEST`（0x0003，4 字节：`0x04` 换 IP、`0x02` 换端口，可同时置位；未知位与保留位
忽略）只改**选哪个 socket 回包**，不改报文内容 —— 所以 `XOR-MAPPED-ADDRESS` 仍是客户端地址，
客户端用「回包源地址」就能验证。若请求落在**没有第二地址/端口**的 socket 上（未启
`--alt-listen`/联邦，或普通 `--listen`/`--listen-v6`、联邦非环地址），UDP 上回
`420` + `UNKNOWN-ATTRIBUTES` 列出 `CHANGE-REQUEST`（0x0003）—— 让客户端明确知道该机制不可用；
TCP 上该属性仍被忽略（§3.2 过滤测试只定义于 UDP）。

**RFC 5780 响应必带 `MAPPED-ADDRESS`**：§6.1 要求 NAT 行为发现响应同时包含
`XOR-MAPPED-ADDRESS` 与 `MAPPED-ADDRESS`，因此有效 RFC 5780 路径（四 socket / 联邦 UDP）的成功
响应**总是**同时带两者（无论 `--mapped-address` 是否开启；普通监听路径仍默认不带，字节冻结不变）。

`RESPONSE-PORT`（0x0027，2 字节端口 + 2 字节填充）按 §7.5 / §6 原文实现：响应**发往**
「请求的源 IP + `RESPONSE-PORT` 给的端口」—— 它只改**目的端口**，**源地址与源端口不变**，
仍从收到请求的那个 socket 发出，`RESPONSE-ORIGIN` 也仍然是它。因此该端口**不需要**是本进程
绑定的端口：§7.5 的 "Allowable values of RESPONSE-PORT are 0-65536" 就是说「任意端口都算合法
目的端口」，`0` 或没人监听的端口交给内核报 `send_to failed`，记一条 `warn` 后继续服务
（**不 panic、不回 400**）。
与 `CHANGE-REQUEST` **正交**：两者同时出现时，前者改**源** socket、后者改**目的**端口。

`PADDING`（0x0026）是**长度即语义**的填充串：请求带 N 字节，响应就回 N 字节（不超过 N，
且受 16 位 Message Length 上限约束），用来让一个 STUN 报文跨过路径 MTU、观察分片行为。
它不属于「地址发现」那部分，所以**不需要** `--alt-listen`。与 `RESPONSE-PORT` 同时出现时
按 §6（"the server MUST return an error response of type 400"）回 **`400 Bad Request`**；
§7.5 的 "MUST NOT process" 与 §10 的 "are rejected" 说的是同一件事，我们选最可见的那种拒绝
（静默丢弃会被客户端读成「链路被过滤」）。UDP 读缓冲是 **64 KiB**（最大 UDP 载荷），所以
1500 MTU 与 9000 jumbo 帧的探测都能被解析并原样回声 —— 缓冲更小会把要测的那些报文直接截断丢掉。

> **有意偏离：响应 `PADDING` 的长度**。RFC 5780 §6 对响应侧的 `PADDING` 用 SHOULD：
> 长度取「出接口 MTU 向上取整到 4 的倍数」（不足则补齐）。本服务**回显请求里 `PADDING`
> 的长度**（且永不放大）。理由：① 无放大风险（响应大小只由请求决定，不会被当成反射器）；
> ② 行为确定（不做 MTU 探测/缓存，不依赖平台接口，回环与容器里结果一致）；③ 易测
> （请求 N 字节 → 响应 N 字节，一条断言钉死）。代价是「按出接口 MTU 精确填充」的探测精度
> 略低，但该属性的用途是「看这个报文是否被路径分片」，客户端本来就要自己比对响应大小，
> 长度回显足够。

## 部署前先确认「回程可用」

协议正确 ≠ 网络可用。云主机上常见两种坑，都表现为「服务端看起来没问题，客户端什么都收不到」：

1. **EIP 是 1:1 NAT**：公网 IP 不在网卡上，`--listen <公网IP>` 会 `Address not available`
   直接退出。要绑**网卡上的地址**（私网 IP），云侧再把它映射成公网。
2. **某些 EIP 的 UDP 回程被云侧丢弃**：请求到达、回包已从网卡发出、客户端 0 入包，
   而同 IP 的 TCP/ICMP 正常。这种地址不能用于 `--listen` / `--alt-listen`，
   否则 `change-ip` 那一半测试永远超时，看起来像「服务器没实现」。
   上线前用 `script/ci/rstun-smoke.sh <ip>:3478 --tcp` 对每个地址各验一次；
   RFC 5780 的 `change-port` / `change-ip` / 两者同时三条路径见
   [`docs/interop-matrix.md`](https://github.com/exvlan/rstun/blob/main/docs/interop-matrix.md)（要点是看 `recvfrom` 的**真实源地址**）。

## 容器部署：必须 host 网络

`docker -p 13478:3478/udp` 这类端口映射会做源地址 NAT，`change-ip` / `change-port` 的回包
会被改写成「宿主机地址:发布端口」，RFC 5780 的判据就失效了（实测确认）。部署用
`--network host`，或给容器直连两个地址。

## 多实例集群：`--alt-peer` 联邦（每个实例只拥有一个 IP）

多实例集群（`--cluster-listen`，见 [`turn.md`](turn.md#多实例--cluster-listen-等)）中每个成员只绑定
自己的一个 IP，全部成员共享同一 `--listen` 端口（例如三个 EIP 各自映射到三台实例的 `:3478`）。
这种拓扑里没有成员能在本机绑定第二个 IP，因此单实例的四 socket 形态（`--alt-listen`）不适用；
集群模式会明确拒绝 `--cluster-listen` 与 `--alt-listen` / 单独 `--alt-port` 的组合。

取而代之的是**跨实例联邦**：参与者用 `--alt-peer <ID>` 指向环上的下一个成员，把自己没有的
「另一个 IP」交给对方代发。每个参与者只额外绑定一个 UDP socket：

```text
  self_ip:listen_port   ← 已有 UDP --listen socket（含 TURN）
  self_ip:alt_port      ← 新增 UDP socket，只服务 STUN Binding（不进入 TURN）
```

参与成员构成**有向置换环**（每个参与者恰好指向一个不同的参与者，且恰好被一个参与者指向）：
2 实例互指 `a→b→a`，3 实例 `a→b→c→a`，不参与联邦的成员（未写 `--alt-peer`）不绑定 alt 端口。

```bash
# 3 实例环（a→b→c→a），共同 --listen 3478 / --alt-port 3479 / --cluster-listen 34970
rstun server \
  --listen 10.254.66.5:3478 --alt-peer b --alt-port 3479 \
  --turn --realm example.org --auth-secret "$SECRET" --auth-file /etc/rstun/users.txt \
  --cluster-listen 10.254.66.5:34970 \
  --cluster-peer a@10.254.66.5:34970 --cluster-peer b@10.254.66.7:34970 \
  --cluster-peer c@10.254.66.8:34970 \
  --cluster-instance-id a --cluster-secret "$CLUSTER_SECRET"
# b 用 --listen 10.254.66.7:3478 --alt-peer c；c 用 --listen 10.254.66.8:3478 --alt-peer a
```

- `--alt-peer` 需要 `--cluster-listen`、**显式** `--alt-port`（不回退到 `listen+1`）和非空
  `--cluster-secret`（集群帧能触发 UDP 发射，必须签名）；不能与 `--alt-listen` 同用。
- 参与者的 `--listen` 必须**恰有一个具体 IPv4 地址**（`0.0.0.0` 被忽略、不参与；多个具体 IPv4
  拒绝启动）；联邦只支持 UDP + IPv4。
- 每个参与者在本机的两个 socket 分别是 `self_ip:listen_port` 与 `self_ip:alt_port`：
  - 请求到达 `self_ip:listen_port`：四地址对为 `(self, successor)`；
  - 请求到达 `self_ip:alt_port`：它是**前驱对** `(predecessor, self)` 的 diagonal socket；
  - `RESPONSE-ORIGIN` / `OTHER-ADDRESS` 与 `CHANGE-REQUEST` 的翻转语义与单实例的对称
    `other_of(from)` 模型一致。
- 需要从对端 IP 发出响应时（`change-ip`、`change-both`，以及 alt socket 上的对称路径），
  入口实例把**已经生成好的** STUN Binding 成功响应经集群控制连接（`EMIT_BINDING` 帧）交给目标
  成员，对方校验：发送方是已通过 HELLO 的联邦成员、目标 socket 是本实例的两个联邦 socket 之一、
  载荷是合法 STUN Binding 成功响应且 `RESPONSE-ORIGIN` 等于目标 socket，然后从该 socket
  `send_to` 客户端。
- **失败语义**：对端不可达 / 超时（控制请求 500 ms）/ 拒绝时，入口用收到请求的本地 socket 回
  `500 Server Error`（不静默丢、不伪装 NAT 过滤）；普通 Binding 与 `change-port` 不依赖对端，
  仍正常工作。
- **启动校验**：`HELLO` 协议版本升到 **v4**，携带每个成员的 `listen_ipv4` / `alt_port` /
  `alt_other_ipv4`。只要集群里有任一成员参与联邦，启动握手要求**所有成员可达**才能完成全环校验
  （非法环、端口不一致、重复 IP、指向非参与者等一律拒绝启动）；非参与成员稍后发现联邦成员时
  也必须等全员 HELLO 齐全并校验环后才接受该链路。重连时 HELLO 的联邦元数据必须与已校验快照
  一致（变化会被拒绝且不覆盖缓存）。升级到 v4 后整个集群必须同版本重启一次。
- **运维**：每个参与实例的防火墙/安全组需要放行 `listen_ipv4:alt_port/udp`；`/healthz` 的
  `listeners` 计数会多 1（新增 alt socket）；`alt_port` 不能与 `--listen` / TLS / DTLS /
  `--cluster-listen` 端口冲突。alt socket 只服务 STUN Binding（其上的 TURN 方法按 STUN 路径回
  `400`），`--tcp` 下联邦成员的 TCP Binding 不返回 RFC 5780 属性。
- 联邦元数据里的 `listen_ipv4` 由成员的 `--listen` 给出；`--alt-peer` 目标 IP 在启动时按其
  `--cluster-peer` 地址解析，因此集群联邦要求每个成员的 `--cluster-peer` IP 与其
  `--listen` IP 相同（例如上面 `10.254.66.5` 同时用于两者）。

Lab 验收（真实 socket + 真实集群握手，非 mock）：

```bash
bash script/lab/rstun-turn.sh --only rfc5780-federation        # 两实例互指环（127.0.0.1/127.0.0.2，四路 CHANGE-REQUEST + 对端停机 500）
bash script/lab/rstun-turn.sh --only rfc5780-federation-ring   # 三实例环 a→b→c→a（127.0.0.3 回环别名不可用时 SKIP）
```

### Kubernetes / Docker Compose 示例

除 Helm chart 外，`contrib/` 还提供可直接抄用的二进制联邦示例：

- Kubernetes：[`contrib/k8s/multi-instance-federation.yaml`](../../../contrib/k8s/multi-instance-federation.yaml)
  （两成员 `rstun-fed-a`/`rstun-fed-b`，`hostNetwork`，各自节点具体 IPv4 作 `--listen`，`--alt-peer` 互指，
  共同 `--alt-port 3479`，同一份 `--cluster-peer` 成员表；Pod 暴露 `stun-alt-udp` 3479/UDP）。
- Docker Compose：[`contrib/docker/compose-federation.yaml`](../../../contrib/docker/compose-federation.yaml)
  （同机 loopback 两实例 `127.0.0.2` / `127.0.0.1`，`network_mode: host`，互指 `--alt-peer`，共同
  `--alt-port 3479`，密钥与 TURN 认证走 `RSTUN_*` 环境变量且不写进 args）。

部署前注意（细节见 [`contrib/README.md`](../../../contrib/README.md) 与对应 YAML 头部注释）：

- **镜像门槛**：`--alt-peer` 需要 `26.410.111+` 或自行构建 main；若所用 `:latest` 尚未包含
  联邦特性，请改用固定版本 tag（`26.410.111+`）或自行构建的 main 镜像。
- **`--listen` 必须是具体 IPv4**（不能是 `0.0.0.0`），且与自己在 `--cluster-peer` 里的 IP 一致；
  所有参与者共用同一个**显式** `--alt-port`，并放行 `listen_ipv4:alt_port/udp`。
- **同机 loopback 只是演示**：生产应让每个成员位于不同主机 / netns 并使用真实可达 IP；无论哪种
  形态都要保持 `listen IP == cluster-peer IP`、共同 `altPort` 与防火墙放行。
- `--tcp` 下联邦成员的 TCP Binding 不返回 RFC 5780 属性（RFC 5780 联邦只走 UDP；单实例
  `--alt-listen --tcp` 的四 TCP listener 行为不受影响）。

### Helm chart 用法（`rfc5780.federation`）

`contrib/helm` 通过 `rfc5780.federation.enabled` + 显式 `rfc5780.altPort`（1–65535，所有参与者
相同，不回退 `listen+1`）启用联邦，要求同时 `rfc5780.enabled=true` 且处于集群模式
（`cluster.enabled` 或 `cluster.deployments` 恰好其一）；`rfc5780.altListen` 与联邦互斥。
参与者 Pod 与 Service 自动增加 `stun-alt-udp`（UDP，`altPort`），非参与者不暴露。

单成员模式（`cluster.enabled`，每个成员一份 release）用 `rfc5780.federation.altPeer` 指向本实例
后继（必须在 `cluster.members` 且不等于 `cluster.instanceId`），`listen.addresses` 必须恰有一个
具体 IPv4 且与成员表里自己那条的 IP 相同：

```yaml
cluster:
  enabled: true
  instanceId: a
  members: [a@10.0.0.11:34970, b@10.0.0.12:34970]
  existingSecret: rstun-cluster
listen:
  addresses: [10.0.0.11:3478]
rfc5780:
  enabled: true
  altPort: 3479
  federation:
    enabled: true
    altPeer: b
```

多成员模式（`cluster.deployments`，一个 release 渲染 N 个成员）在每个成员条目写 `altPeer`
（留空即非参与者且不得被指向；顶层 `federation.altPeer` 必须为空），参与者 `listen` 必须是
具体 IPv4 且与自己的 `clusterAddr` 同 IP，参与者构成置换环（至少 2 个、每个入度恰为 1）：

```yaml
rfc5780:
  enabled: true
  altPort: 3479
  federation:
    enabled: true
cluster:
  existingSecret: rstun-cluster
  deployments:
    - {id: a, node: node-a, listen: 10.0.0.11:3478, clusterAddr: 10.0.0.11:34970, relayPorts: 49152-50999, altPeer: b}
    - {id: b, node: node-b, listen: 10.0.0.12:3478, clusterAddr: 10.0.0.12:34970, relayPorts: 49152-50999, altPeer: c}
    - {id: c, node: node-c, listen: 10.0.0.13:3478, clusterAddr: 10.0.0.13:34970, relayPorts: 49152-50999, altPeer: a}
```

模板期只校验本 release 可见的约束（环结构/自指/重复目标/IP 一致性/端口冲突等）；**地址可达性与
跨 release 的完整环由二进制 HELLO v4 启动握手校验**（任一成员参与即要求集群全员可达）。完整
示例见 `contrib/helm/test/members-federation.yaml` 与 `single-federation.yaml`，护栏矩阵由
`script/ci/check-helm.sh` 回归。

> 单实例（无 `--cluster-listen`）的 `--alt-listen` 四 socket 行为完全不变；需要多实例但不想用
> 联邦时，也可以把某个独立单实例实例同时绑定两个 IP 作为 RFC 5780 入口。

## 客户端侧

客户端只认 `RESPONSE-ORIGIN` / `OTHER-ADDRESS`（老客户端会忽略这两个属性），
不需要做任何适配；用 coturn 或本服务都能拿到同一组判据。
