# 设计：Helm chart RFC 5780 联邦支持

## 1. 背景与二进制契约回顾

二进制（已归档任务 `.trellis/tasks/archive/2026-12/12-20-rfc5780-cluster-federation`）的联邦契约：

- 参数：`--alt-peer <ID>` + `--alt-port <P>`，集群限定（`--cluster-listen`）；要求非空
  `--cluster-secret`；不能与 `--alt-listen` 同用。
- 成员 `--listen` 必须恰有一个 concrete IPv4；所有参与者 `--alt-port` 相同；参与者构成有向置换环
  （每个参与者恰好指向一个不同参与者，且入度恰为 1）；`--cluster-peer` 的 IP 必须等于该成员
  `--listen` 的 IPv4（`alt_other_ipv4` 按目标成员 `--cluster-peer` 地址解析）。
- 每个参与者额外绑定 `listen_ipv4:alt_port` UDP socket；`--health-listen` 不涉及；`--tcp` 仍可用
  （联邦 TCP Binding 不返回 5780 属性）。
- `--alt-port` 不能与 `listen` / TLS / DTLS / `--cluster-listen` 端口冲突。

Helm chart 现有两种集群形态：
1. 单成员模式 `cluster.enabled=true`（一个 release = 一个成员，`cluster.members` 为完整成员表）；
2. 多成员模式 `cluster.deployments` 非空（一个 release 渲染 N 个成员）。

## 2. Values 契约

### 2.1 新增字段

`contrib/helm/values.yaml`：

```yaml
rfc5780:
  enabled: false
  altListen: ""
  altPort: null
  federation:
    enabled: false
    # 单成员集群模式（cluster.enabled=true）必填：本实例 --alt-peer 目标成员 id
    # （必须存在于 cluster.members 且不等于 cluster.instanceId）。
    # cluster.deployments 模式下留空，改在每个 deployments[] 条目里写 altPeer。
    altPeer: ""
```

`cluster.deployments[]` 每项新增可选字段：

```yaml
cluster:
  deployments:
    - id: a
      node: node-a
      listen: 10.0.0.11:3478
      clusterAddr: 10.0.0.11:34970
      relayPorts: 49152-50999
      altPeer: b          # 可选；联邦参与者写环上后继成员 id，非参与者留空
```

- 联邦总开关：`rfc5780.federation.enabled=true`。
- `rfc5780.enabled` 必须同时为 true（保持现有 RFC 5780 总开关语义，避免模板里隐式推断）。
- 单成员集群与多成员模式共用 `rfc5780.altPort`（显式整数/数字字符串，1–65535）。
- 单实例（无 cluster）的 `rfc5780.enabled=true` + `rfc5780.altListen` 路径不变。

### 2.2 取值校验与错误原则

- 所有端口数值一律十进制解析（复用 `rstun.dec`，不接受负数/小数/非数字/0/>65535）。
- 模板期 `fail` 信息必须含可操作关键字（测试按关键字断言），例如：
  - `rfc5780.federation.enabled=true 需要 rfc5780.enabled=true`
  - `rfc5780.federation 需要集群模式`
  - `rfc5780.altListen 与联邦互斥`
  - `rfc5780.altPort` / `冲突`
  - `altPeer` / `环` / `入度` / `IPv4` / `clusterAddr` 等。

## 3. 模板实现

### 3.1 `_helpers.tpl`

新增可复用 helper（名称可微调，行为固定）：

1. `rstun.requireIpv4Addr`（或等价）：调用 `rstun.requireAddr` 后确认 host 为 IPv4（拒绝 IPv6），
   返回原地址字符串；用于联邦的 listen / clusterAddr 校验。
2. `rstun.federationAltPort`：校验 `rfc5780.altPort` 必填、十进制 1–65535，返回规范化十进制字符串
   （无前导零）。缺失/非法直接 `fail`。
3. `rstun.validateRfc5780Federation`（共享校验入口，返回空串、不产出 YAML）：
   - 当 `federation.enabled=false`：
     * 若 `rfc5780.federation.altPeer` 非空，或任一 `deployments[].altPeer` 非空 → fail
       （提示需开启 `rfc5780.federation.enabled=true`）；
     * 若 `rfc5780.enabled=true` 且集群模式（`cluster.enabled` 或 `cluster.deployments`）→ fail
       （提示集群不能用 `--alt-listen`，需 `rfc5780.federation.enabled=true` 或关闭 `rfc5780`）。
   - 当 `federation.enabled=true`：
     * 校验 `rfc5780.enabled=true`、`rfc5780.altListen==""`；
     * 校验处于集群模式（`cluster.enabled` 与 `cluster.deployments` 恰好其一；两者互斥已由既有校验）；
     * 调用 `rstun.federationAltPort` 得 `altPort`；
     * 若 `cluster.deployments` 非空：调用多成员校验（§3.2）；
     * 否则（`cluster.enabled=true`）：调用单成员校验（§3.3）。
   - 调用点：`templates/deployment.yaml` 现有模板期校验区域；确保默认 values（两个开关都 false）
     渲染字节不受影响。`templates/cluster-members.yaml` 删除旧的
     `if .Values.rfc5780.enabled` 无条件拒绝，改为在自身成员校验后执行联邦多成员校验或由共享
     校验统一处理（两者行为等价，但避免重复/漏检；注意 Helm 模板渲染顺序）。

> 注意 Helm/Go template 的 `include` 只返回字符串；校验 helper 不应输出内容。调用时使用
> `{{- include "rstun.validateRfc5780Federation" . }}` 并验证默认渲染逐字节一致（模板空白裁剪
> 可能改变输出）。若影响默认输出，可把共享调用放进已有 `{{- if ... }}` 块内或用无输出 action。

### 3.2 多成员模式（`cluster.deployments`）校验与渲染

校验（在所有现有成员校验之后执行，利用现有 `$ids`/`$listenHosts` 等结果或重新遍历）：

1. `rfc5780.federation.altPeer` 必须为空（提示多成员模式用 `cluster.deployments[].altPeer`）。
2. 参与者集合 P = `{m | m.altPeer 非空}`；`len(P) >= 2`，否则 fail（至少 2 个成员参与环）。
3. 对每个参与者：
   - `listen` 必须是 concrete IPv4（复用 `requireAddr` 并拒绝 IPv6/通配）；
   - `clusterAddr` 的 IP 必须等于 `listen` 的 IP（否则 `alt_other_ipv4` 无法与目标 `listen_ipv4` 对齐）；
   - `altPeer != m.id`；目标 id 必须存在于 deployments 且属于 P（非参与者不能被指向）。
4. 入度：每个参与者恰好被一个参与者指向；重复目标（入度 >1）或缺前驱（入度 != 1）fail。
5. `altPort` 冲突：
   - 不等于参与者/所有成员的 `listen` 端口（现有全组同端口）；
   - 不等于参与者的 `clusterAddr` 端口；
   - 不等于任何成员写出的 `tlsListen`/`dtlsListen` 端口；
   - `service.enabled=true` 时不等于 `service.port`（避免 Service 端口名/数值冲突）。
6. 非参与者（`altPeer==""`）保留普通集群成员行为，不生成 alt 参数/端口。

渲染：
- `_podspec.tpl` 在 `$m` 分支：若联邦开启且 `$m.altPeer` 非空，追加
  `--alt-peer={{ $m.altPeer }}` 与 `--alt-port={{ 规范化 altPort }}`；不得出现 `--alt-listen`。
- `_podspec.tpl` ports：联邦开启时仅参与者追加
  `- name: stun-alt-udp` / `containerPort: {{ altPort }}` / `protocol: UDP`。
- `cluster-members.yaml` Service（`service.enabled` 时）：仅参与者追加
  `- name: stun-alt-udp` / `port: {{ altPort }}` / `targetPort: {{ altPort }}` / `protocol: UDP`。
- 其余 `--cluster-*`、secret env 注入、`service.enabled=false`（仅不出 Service）等既有逻辑不变。

### 3.3 单成员模式（`cluster.enabled`）校验与渲染

校验：

1. `rfc5780.federation.altPeer` 必填；`!= cluster.instanceId`；用
   `rstun.clusterMemberAddr`（或等价解析）确认它出现在 `cluster.members`（解析见现有 helper；
   缺失/重复 id 已有校验）。
2. `listen.addresses` 必须恰为 1 项且是 concrete IPv4（否则 fail；`requireAddr` 拒绝通配/主机名，
   额外拒绝 IPv6）。
3. 本实例在 `cluster.members` 里的地址（现有 `$selfAddr`）的 host 必须等于 `listen` 的 IPv4
   （与多成员模式的 `clusterAddr` IP 约束同理）。
4. `altPort` 冲突：不等于 `listen` 端口、本实例 `clusterAddr` 端口；`service.enabled=true` 时
   不等于 `service.port`。（TLS/DTLS 在单成员 values 里由 `extraArgs` 传入，模板无法可靠解析，
   由二进制启动校验兜底；文档注明。）
5. 不校验跨 release 全环（chart 只看到本 release 的 `cluster.members`，完整环由二进制 HELLO v4
   启动握手校验）；文档注明每个成员 release 必须配置相同的 `altPort` 且 `altPeer` 成置换环。

渲染：
- `_podspec.tpl` 非 `$m` 分支：联邦开启时输出 `--alt-peer=<federation.altPeer>` 与
  `--alt-port=<规范化 altPort>`，不输出 `--alt-listen`（即使 `altListen` 为空/非空都已校验）。
- ports：联邦开启时输出 `stun-alt-udp` containerPort=altPort。
- `service.yaml`：现有 `stun-alt-udp` 生成条件在联邦模式下同样生效；由于联邦要求
  `listen.addresses` 长度 1，只会生成一次（使用规范化十进制端口）。
- 既有 `--cluster-listen`（由成员表推导）、`--cluster-peer`、`--cluster-instance-id`、
  secret env 注入保持不变。

### 3.4 默认渲染兼容

- 默认 values 下不新增任何输出行；实现后在本地/临时 helm 对照改动前 `helm template` 输出
  （diff 必须为空），并确认既有 4 个 fixture 渲染断言全部保持。

## 4. Fixtures 与测试（`script/ci/check-helm.sh`）

### 4.1 新增 fixtures（`contrib/helm/test/`，`.helmignore` 已排除）

- `members-federation.yaml`：3 成员环 `a→b→c→a`，共同 `altPort: 3479`，每成员
  `listen 10.0.0.1{1,2,3}:3478`、`clusterAddr` 同 IP `:34970`、`relayPorts`/`tcpRelayPorts`、
  `altPeer` 成环；`rfc5780.enabled=true` + `federation.enabled=true`；`cluster.existingSecret`
  或 `cluster.secret`（建议 existingSecret 以覆盖 secret 不进 args）。extraArgs 带 `--turn`
  等可选。
- `single-federation.yaml`：`cluster.enabled=true`、`instanceId: a`、`members: [a@10.0.0.11:34970,
  b@10.0.0.12:34970]`、`listen.addresses: [10.0.0.11:3478]`、`rfc5780.enabled=true`、
  `federation.enabled=true`、`altPeer: b`、`altPort: 3479`、`existingSecret: rstun-cluster`。

### 4.2 正向断言

- lint：新增联邦多成员、联邦单成员 fixtures 两组 `helm lint --strict`。
- 多成员：渲染 3 个 Deployment + 3 个 Service；成员 a/b/c 分别含 `--alt-peer=b/c/a` 与
  `--alt-port=3479`，均不含 `--alt-listen`；每个 Pod 与 Service 含 `stun-alt-udp` 且端口 3479；
  `--cluster-peer` 仍逐行一致；secret 不在 args。
- 单成员：渲染 `--alt-peer=b`、`--alt-port=3479`、无 `--alt-listen`；Pod/Service 含
  `stun-alt-udp`；`--cluster-listen` 仍由成员表推导；secret 仍走 `secretKeyRef`。
- 默认与既有非联邦 fixtures：保持原断言全绿，默认渲染不含 `--alt-peer`/`--alt-port`/`stun-alt-udp`。

### 4.3 负例矩阵（每条失败且关键字匹配）

通用/单实例：
- 联邦开启但 `rfc5780.enabled=false`；
- 联邦开启但非集群模式（无 `cluster.enabled` 且无 `cluster.deployments`）；
- 联邦开启 + `altListen` 非空；
- 联邦开启缺 `altPort`；`altPort=0` / `>65535` / 非数字；
- 联邦开启且 `cluster.enabled` 但缺 `federation.altPeer`；
- 单成员 `federation.altPeer` 等于自身 / 不在 `cluster.members`；
- 单成员 `listen.addresses` 多个 / 通配 / IPv6 / 本成员成员地址 IP 与 listen IP 不一致；
- 单成员 `altPort` 等于 listen 端口 / clusterAddr 端口 / `service.port`（各自用例或合并）。

多成员：
- 非联邦时 `deployments[i].altPeer` 非空；
- 多成员模式设置顶层 `federation.altPeer`；
- 仅 1 个参与者（`altPeer` 自指或其余为空）；
- 自指、目标不存在、目标为非参与者；
- 重复目标（入度 2，如 a→b, b→a, c→a）；
- 环不完整（某参与者入度 0，如 a→b, b→c, c→b 之类）；
- 参与者 `listen` 为 IPv6 / 通配；参与者 `clusterAddr` IP 与 `listen` IP 不一致；
- `altPort` 冲突：listen 端口 / 参与者 clusterAddr 端口 / tlsListen 端口 / dtlsListen 端口 /
  `service.port`；
- `cluster.deployments` + `rfc5780.enabled=true` 但 `federation.enabled=false`（替换旧
  “rfc5780.enabled 互斥”负例，仍保持失败）；
- 既有负例全部保留。

## 5. 文档与规范

- `.trellis/spec/backend/distribution.md`：Helm 契约条目增加联邦 values / 渲染 / 校验 / 端口暴露 /
  默认字节不变；tests required 中更新原 “`rfc5780.enabled` 互斥” 表述并列出联邦正/负例。
- `contrib/helm/values.yaml`：新增字段与多成员 `altPeer` 注释、示例；更新 `cluster.deployments`
  关于 RFC 5780 的旧注释；说明 `altPort` 必填、所有参与者一致、alt 端口暴露。
- `contrib/README.md`：Helm 章节新增联邦单成员与多成员示例、负例说明、values 表新增行；更新
  `cluster.deployments` 可接受 `rfc5780.federation` 的说明（去掉“rfc5780.enabled 互斥”旧文案，
  改为单实例 alt-listen 互斥）。
- `docs/book/src/nat-discovery.md`：联邦章节补 Helm chart 入口（values 名称、单/多成员形态、
  同 IP 约束、端口暴露与注意：模板期只校验本 release，完整环由二进制启动握手校验）。
- `CHANGELOG.md` `## Unreleased`：增加 Helm chart 支持联邦的条目（不 bump 版本）。
- 每次文档修改后跑 `bash script/ci/check-docs.sh --no-build`（注意不要出现不存在的 flag/断链）。

## 6. 风险与验证

- **风险**：Helm 模板空白裁剪可能改变默认渲染字节 → 必须对照改动前 `helm template` 默认输出；
  Go template 变量作用域/字典累加器容易写错 → helper 采用显式 `dict`/`set`/计数并配负例；
  Helm v3.16.4 与本地 v4 行为差异 → CI 固定 v3.16.4；本地若未装 helm，可下载 v3.16.4 到
  `/tmp/opencode` 验证（或依赖 CI helm job），并保留 SKIP 语义。
- **验证命令**：
  ```bash
  bash script/ci/check-helm.sh
  bash script/ci/check-docs.sh --no-build
  cargo fmt --all -- --check
  cargo test --no-default-features
  cargo clippy --all-targets --no-default-features -- -D warnings
  # CI: helm job（helm v3.16.4）+ docs + 其他矩阵
  ```
- **回滚**：仅回滚 chart 模板/values/fixtures/文档/CHANGELOG 改动即可恢复旧行为；无数据迁移；
  默认 values 不变。

## 7. 评审待确认点

1. values 形状：`rfc5780.federation.enabled` + `rfc5780.federation.altPeer`（单成员）+
   `cluster.deployments[].altPeer`（多成员）；推荐。
2. 多成员模式支持**部分成员参与**（`altPeer` 为空即非参与者，但不能被指向）；也允许所有成员参与。
3. 单成员模式仅本 release 校验；完整环由二进制 HELLO v4 校验（Helm 无法看到其他 release 的
   `altPeer`）。
4. `altPort` 与 `service.port` 冲突在 service 开启时模板期拒绝。
