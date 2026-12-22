# Changelog

版本线**独立于任何宿主项目**：`YY.QMM.Mmpp`（年.季度月.月日+序号），首发 `26.410.100`。
`rstun-v*` 的 Release tag / 镜像 tag / 资产名都用这里给出的版本号。

## Unreleased

## 26.411.100

### STUN 合规与 RFC 8489 鉴权

- **300 Try Alternate 双模式**：默认严格模式仅在鉴权成功（请求带有效 `USERNAME`/`USERHASH` +
  `MESSAGE-INTEGRITY` 或 `MESSAGE-INTEGRITY-SHA256`）后返回 `300`，响应按请求选择单一完整性属性
  签名，且 `ALTERNATE-SERVER` 必须与请求源同址族；未配置鉴权时 `--alternate-server` 启动拒绝。
  新增 `--alternate-allow-anonymous`（`RSTUN_ALTERNATE_ALLOW_ANONYMOUS`，默认关，需配合
  `--alternate-server`），显式保留鉴权前未签名 `300` 的 legacy 行为（已登记 RFC 偏离）。
- **RFC 5780 与 MI 后属性**：处于 RFC 5780 响应路径的成功响应同时包含 `MAPPED-ADDRESS` 与
  `XOR-MAPPED-ADDRESS`；无可用 alternate 地址/端口的 UDP `CHANGE-REQUEST` 返回 `420` +
  `UNKNOWN-ATTRIBUTES(0x0003)`；单实例 `--alt-listen --tcp` 绑定四个地址使 `OTHER-ADDRESS` 可达；
  `MESSAGE-INTEGRITY` / `MESSAGE-INTEGRITY-SHA256` 之后的属性按 RFC 忽略（仅保留 MI-SHA256 /
  FINGERPRINT 例外）；反射防护 allowance 调整为 48 字节。
- **RFC 8489 鉴权合规**：短期凭据支持 `MESSAGE-INTEGRITY-SHA256`（HMAC-SHA256），长期请求按
  `MI-SHA256` 优先校验；响应只输出与请求匹配的**单一**完整性属性；长期 `NONCE` 增加 RFC 8489
  nonce cookie 与安全特性位（Password algorithms + Username anonymity），并绑定源 IP:port 与广告
  算法列表；`PASSWORD-ALGORITHMS` 协商不匹配/降级回 `400`；长期检查顺序对齐
  `400 → 401(nonce) → 400(bid-down) → 401(身份/MAC) → 438(过期)`；`--auth-require-sha256` 继续
  区分 legacy MD5（401）与显式非法 MD5（400）。文档术语改为 RFC 8265 OpaqueString 口径并注明
  当前按 UTF-8 字节原样使用、未做规范化。
- **RFC SHOULD/边缘兼容**：新增 `--rfc3489-compat`（`RSTUN_RFC3489_COMPAT`，默认关），仅在普通
  明文 UDP 接受无 magic cookie 的经典 RFC 3489 Binding 请求，经典响应原样复制请求 `bytes[4..8]`
  并回显 `bytes[8..20]`（经典 transaction id），且只带 `MAPPED-ADDRESS`；经典未知必需属性（含
  `CHANGE-REQUEST` / `RESPONSE-ADDRESS`）返回经典 `420`；与鉴权、`--turn`、`--alternate-server`/
  `--alternate-allow-anonymous` 组合启动失败。独立 STUN DTLS 与 TURN DTLS 对无 magic cookie 的合法
  请求返回 `500`（indication 静默丢弃，`--rfc3489-compat` 不作用于 DTLS）。认证属性按 RFC 8489
  长度/UTF-8 边界校验（`USERNAME` <509 UTF-8 字节、`REALM`/`NONCE`/`SOFTWARE`/reason 短语 <128
  字符），补齐 `USERHASH`/legacy MD5 与截断 `MI-SHA256` 边缘语义；非 Binding 请求返回
  `<method> Error Response 400` 已在协议文档登记为已知偏离（RFC 5389 §7.3 要求静默丢弃）；
  OpaqueString/PRECIS 规范化、domain 形式 `ALTERNATE-SERVER` 等未实现边界亦已在协议文档登记。
- **响应兼容开关**：新增 `--fingerprint`（`RSTUN_FINGERPRINT`，默认关）在 STUN Binding 成功及
  常规错误响应（200/300/400/401/420/438/反射 400）末尾追加 RFC 5389 `FINGERPRINT`（`500` 固定
  40 字节与 TURN 响应不变）；新增 `--no-software-attribute`（`RSTUN_NO_SOFTWARE_ATTRIBUTE`，默认
  关）省略 STUN Binding 成功响应的 `SOFTWARE`（TURN 响应仍带）。为 TURN TLS/DTLS 监听上的 STUN
  Binding 路径补齐真实连接与 401→签名 200 测试。

### 独立 STUN over TLS/DTLS 与 ALPN

- 新增可重复 `--stun-tls-listen <ADDR>` / `--stun-dtls-listen <ADDR>`（env
  `RSTUN_STUN_TLS_LISTEN` / `RSTUN_STUN_DTLS_LISTEN`），无需 `--turn` 或凭据；事件循环复用 STUN
  Binding 决策路径、限速/在途与分帧，**不**参与 TURN 集群 ownership/端口校验。
- 四类安全监听（TURN/STUN × TLS/DTLS）共享 `--tls-cert` + `--tls-key` 成对材料与
  `--tls-cert-poll` 热加载；STUN TLS 按 RFC 7443 通告 ALPN `stun.nat-discovery`（TURN TLS 为
  `stun.turn`），无 ALPN 仍兼容握手、仅不匹配 ALPN 握手失败；DTLS 不协商 ALPN（专用端口）。
  `/metrics` 按配置角色输出 `rstun_stun_tls_*` / `rstun_turn_tls_*` 证书与重载指标；新监听计入
  `/healthz` listener 数。

### 运维模式与 coturn 对等

- 新增三个默认关闭的运维开关（均映射 `RSTUN_*`，CLI 优先，启动校验先于任何绑定并打印启用日志）：
  - `--allow-anonymous-stun`（`RSTUN_ALLOW_ANONYMOUS_STUN`，需 `--turn`）：配了凭据/TURN 时仍将
    所有传输上的 STUN Binding 作为匿名请求处理（未签名 200，不查凭据/不增 auth 计数），TURN 方法、
    ChannelData 与 REST 仍强制长期凭据；拒绝与 `--no-stun`、`--alternate-server` /
    `--alternate-allow-anonymous` 共存。
  - `--no-stun`（`RSTUN_NO_STUN`，需 `--turn`）：TURN-only，所有入口（明文 UDP/TCP、TURN
    TLS/DTLS）的现代 Binding 请求无响应（准入通过计 `ignored`，限速/在途仍生效，stream 连接保持
    打开供后续 TURN）；TURN DTLS 无 cookie 的 Binding 也不再回 `500`，无 cookie 的 TURN 请求仍
    回 `500`；拒绝与 STUN-only/响应/反射/转发选项共存。
  - `--no-udp`（`RSTUN_NO_UDP`）：不绑定普通明文 UDP 监听（TURN 中继内部 UDP 与显式
    `--turn-dtls-listen`/`--stun-dtls-listen` 保留），要求至少保留一个其他客户端入口（`--tcp` 或
    任一 TURN/STUN TLS/DTLS 监听）；拒绝与 `--rfc3489-compat`、RFC 5780 `--alt-listen` /
    `--alt-peer` / `--alt-port` 共存。
- 文档补充与 coturn 的对应关系：rstun 配凭据默认保护 Binding 等价 `--secure-stun`，匿名 Binding
  用 `--allow-anonymous-stun`；`--no-tcp`/`--no-tls`/`--no-dtls` 对应不传对应 opt-in 监听开关、
  `--stun-only` 对应不传 `--turn`。

### 兼容性与升级注意

- 所有新增开关默认关闭；默认路径（无新 flag、无凭据、无 TURN）的 Binding 响应字节冻结、监听集合、
  指标与 env 行为不变。
- RFC 8489 nonce 格式升级后，旧版签发的 22 字符 nonce 失效（客户端收到 401 后自动重试）；legacy
  长期客户端继续可用并得到 `MESSAGE-INTEGRITY` 响应。`--rfc3489-compat` 仅为显式兼容开关，默认
  仍拒绝无/错 magic cookie 的报文。
- 未新增运行期依赖；不改变 TURN 中继状态机、带宽配额、集群归属/联邦、安全监听证书轮换的默认语义。

### 发布说明与文档

- Release 说明开场白修正为「独立 STUN/TURN 服务器」并同步 RFC 5780 联邦（单实例 `--alt-listen` 或
  集群 `--alt-peer`）口径。
- 同步 `docs/book/src/{cli,protocol,auth,turn,faq,nat-discovery,rate-limit}.md`、`README.md`、
  `docs/interop-matrix.md`、`script/lab/*` 与后端规格；测试计数 lean **418** / full **446**，
  `check-docs --no-build` 扫描 23 个 markdown / 2 个 help 片段 / 63 个 flag / 20 个指标。

## 26.410.111

### docs/issues 三分区整理

- **目录分区与索引**：将已随 `26.410.109` 发布并闭环的提案
  `docs/issues/feat-turn-udp-cross-instance-return-path.md` 移至
  `docs/issues/closed/feat-turn-udp-cross-instance-return-path.md`（文件名与正文不变）；新增
  `docs/issues/README.md` 与 `docs/issues/RENAME.md`（Open/Active/Closed 清单、统计与旧→新路径索引）；
  `docs/issues/TEMPLATE.md` 补命名与三分区/移动纪律（根目录=open、`active/`=推进中、`closed/`=已闭环，
  附随补丁放 `docs/issues/patches/`）。

### 第五轮 workflow 固定点门禁与预检/docs 契约同步

- **新增 workflow 固定点门禁**：`script/ci/check-workflows.sh` 校验全部
  `.github/workflows/*.{yml,yaml}` 可解析为 mapping、job 级/step 级 `uses:` 必须钉 40 位小写
  SHA（本地 `./` 放行）、`ci.yml`/`docs.yml` 的 mdbook `version`/`sha256` 固定点一致、
  `azure/setup-helm` 在 `ci.yml`/`release-preflight.yml` 的 SHA 与 `with.version` 一致、
  所有 `setup-rust-toolchain` 步骤的 `with.toolchain` 等于 `rust-toolchain.toml` 的 `channel`
  （仅 `qa-scheduled.yml` 的 `fuzz` job 允许 `nightly`）；缺 PyYAML exit 2、断言失败汇总 exit 1。
  `ci.yml` 新增独立必需 `workflows` 作业（ubuntu-24.04，准备 PyYAML 后运行）；顶部静态门禁
  作业说明由「六条」更新为「七条」。
- **release-preflight 静态门禁纳入 workflow 固定点**：段 2b 新增只读 `workflows` 步骤
  （`continue-on-error: true`，自备 PyYAML），Summary env / PASS-FAIL verdict / 表格均纳入
  `WORKFLOWS`（与 `docs`/`helm`/`examples` 一起判定）。
- **发版预检描述同步**：`README.md` 与 `.trellis/spec/backend/release-artifacts.md` 的预检
  链路补上静态门禁（文档漂移 / Helm chart / contrib 示例 / workflow 固定点）；同步
  `.trellis/spec/backend/quality-gates.md`（§5.6 门禁契约、Signatures、错误矩阵、断言点数）。
- **修正 `docs.yml` 触发契约**：`.trellis/spec/backend/distribution.md` 不再要求
  `docs.yml` 的 `paths` 包含 `README.md`（`docs/book` 不 include README，仅外链 GitHub README
  锚点，README 编辑不影响文档站构建）；保留 `docs/book/**`、`CHANGELOG.md`、`docs.yml` 自身
  及发版显式 dispatch 例外。不改 `docs.yml`。

### 第四轮 lab README 门禁与 lab 脚本 help/auth 修正

- **check-docs 纳入 lab README**：`script/ci/check-docs.sh` 扫描范围加入
  `script/lab/README.md`（缺失时显式 fail），扫描 markdown 总数为 23；lab 文档中的
  多实例通配写法改为具体 flag（`--cluster-listen` / `--cluster-peer`），并为 lab 文档里的
  非 rstun flag（`--json`、`--keep`、`--mtu`、`--out`、`--peer-down`、`--profile`、
  `--server-arg`、`--server-b`、`--server-c`、`--sticky`）补 `ALLOW_NON_RSTUN` 理由；
  同步 `README.md` 与 `.trellis/spec/backend/distribution.md`。
- **interop 支持裸 `auth`**：`script/lab/rstun-interop.sh` 顶层支持裸 `auth`（`--item auth`
  仍可用，未知项仍 exit 2）；`script/lab/README.md` 与 `docs/interop-matrix.md`、
  脚本头部用法示例统一为裸 `auth`。
- **lab 脚本 `--help`/`--list` 一致性**：`rstun-abuse.sh`、`rstun-interop.sh`、
  `rstun-load.sh`、`rstun-chaos.sh` 的 `usage()` 改为与 `rstun-turn.sh` 相同的动态 awk
  头部注释读取（`rstun-abuse.sh --help` 不再泄漏 `set -uo pipefail`）；
  `rstun-chaos.sh` 的 `--list` 注释改为「列用例名（`--help` 看说明）」、
  与只输出用例名的实际行为一致。
- **TURN 文档去重**：`docs/book/src/turn.md` 合并重复的「成员必须服务**同一组端口**」
  表述，保留 `--cluster-peer` 完全一致、三个 listen 端口逐项一致、`IP/netns` 区分与
  端口不一致拒绝启动的全部约束语义。

### 发布前文档措辞与 lab/check-docs 小修

- **去发布时点措辞**：`contrib/README.md`、`docs/book/src/nat-discovery.md`、
  `contrib/docker/compose-federation.yaml` 头部注释与 `.trellis/spec/backend/distribution.md`
  中依赖发布时点的 `:latest` 措辞改为发布前后都成立的表述（保留 `--alt-peer` 需要
  `26.410.111+` 或 main 构建的门槛与 `RSTUN_IMAGE` 示例值）。
- **lab 文档校正**：`script/lab/README.md` 将 `rstun-interop.sh` 校正为 9 个可选单项
  （7 个默认矩阵项含 `auth` + `fuzz`/`ci`，`all`/`full` 为组合入口）并补 `auth`；
  `docs/interop-matrix.md` §1.1 用法示例与 `script/lab/rstun-interop.sh` 头部注释同步补
  `auth`/`full`。
- **TURN lean SKIP 枚举补全**：`docs/book/src/turn.md`、`script/lab/README.md` 与
  `script/lab/rstun-turn.sh` 头部注释在 lean SKIP 枚举中补 `multi-instance-tls`/
  `multi-instance-dtls`。
- **提案状态更新**：`docs/issues/closed/feat-turn-udp-cross-instance-return-path.md` 顶部状态改为
  「已实现 · 已随 26.410.109 正式发布」（`3d12c0d` / `876e2fd`）；历史记录不动。
- **check-docs 指标报错提示**：未知 `rstun_*` 报错追加 `ALLOW_NON_METRIC_IDENTIFIERS` 指引
  （校验逻辑与白名单不变）。

### lab 文档、K8s Service 注释与 check-docs 覆盖

- **TURN lab 项数与联邦文档同步**：`docs/book/src/turn.md` 与 `script/lab/README.md` 的
  `rstun-turn.sh` 验收项数从 28 更新为实际 30 项，补齐 `rfc5780-federation`（两实例互指环）与
  `rfc5780-federation-ring`（三实例有向环 a→b→c→a，需 `127.0.0.3` 回环别名否则 SKIP）的项名、
  `--only` 命令与说明；`docs/book/src/nat-discovery.md` 联邦章节补同样 lab 命令入口。
- **K8s Service alt 端口注释**：`contrib/k8s/service.yaml` 补注释态 `stun-alt-udp`（3479/UDP，
  `port: 3479`、`targetPort: stun-alt-udp`），与 `deployment.yaml` 的注释及 `contrib/README.md`
  说明一致；默认不启用，YAML 解析结果不变。
- **check-docs 覆盖扩展**：`script/ci/check-docs.sh` 扫描范围增加 `docs/interop-matrix.md`、
  `docs/browser-acceptance.md`、`docs/perf.md`（共 22 个 markdown）；为这些文档中的非 rstun flag
  （`--fuzz-seconds`、`--item`、`--list`、`--lt-cred-mech`、`--port`、`--concurrency`、`--duration`、
  `--mode`、`--no-build`、`--rate`、`--sources`）补 `ALLOW_NON_RSTUN` 条目与理由；非指标
  `rstun_*` 标识符（历史文档中记录的 CI 作业名 `rstun_matrix`、JSON 字段 `rstun_version`）进
  `ALLOW_NON_METRIC_IDENTIFIERS` 白名单并写理由；同步
  `.trellis/spec/backend/distribution.md` 与 `README.md` 的校验范围说明。

### 发布前门禁与示例校验

- **新增 contrib 示例门禁**：`script/ci/check-examples.sh` 用 PyYAML 解析全部
  `contrib/k8s/*.yaml`（资源结构、`(kind, name)` 唯一、Deployment selector 不命中对方 Pod、
  `hostNetwork` 必须 `strategy.type: Recreate`、plain/联邦示例关键参数/端口/健康监听/密钥注入），
  并用 `docker compose config --format json` 校验 `contrib/docker/compose.yaml` 与
  `compose-federation.yaml`（含 `RSTUN_IMAGE` / `RSTUN_*` 覆盖插值）；缺失工具 exit 2、断言失败
  一次汇总 exit 1。`ci.yml` 新增独立的必需 `examples` 作业，`release-preflight.yml` 新增只读
  `docs` / `helm` / `examples` 静态门禁并纳入 Summary PASS/FAIL 判定。
- **plain K8s 多实例示例修复**：`contrib/k8s/multi-instance.yaml` 两个 Deployment 补
  `strategy: { type: Recreate }`、`--health-listen 0.0.0.0:9100`（头部注释说明 9100 需节点防火墙
  限源）与完整 Pod ports（`stun-udp`/`stun-tcp` 3478、`cluster-udp`/`cluster-tcp` 34970、
  `health` 9100/TCP）；成员表、relay 段与 Secret 契约不变。
- **文档修正**：`docs/book/src/index.md` / `faq.md` / `turn.md` 移除「不做 TCP allocation
  （RFC 6062）」「需要 TCP allocation 不能替代 coturn」「RFC 6062 仅出站」等与实现矛盾的过期
  说法（`--turn-tcp-relay` 已支持出站与被动双向）；安装路径不再写死数量。
- **check-docs 覆盖扩展**：`script/ci/check-docs.sh` 扫描范围加入 `contrib/README.md`，非 rstun
  flag 进 `ALLOW_NON_RSTUN` 并写理由；`contrib/README.md` 的集群参数简写改为具体参数名
  （`--cluster-listen` / `--cluster-peer` / `--cluster-secret`）。
  `.trellis/spec/backend/distribution.md`、`quality-gates.md` 与 README/contrib 文档同步。

### 文档与部署示例

- **清理过期文档**：`README.md` 安装表的 Cargo 行去掉过期的「预发布，dev crate 已 yank，
  `cargo install rstun` 仍拿到旧版」说明（保留「已发布」版本钉死点）；`contrib/README.md`
  的 Helm 镜像说明不再写死当前版本号（以 `contrib/helm/values.yaml` / release-prep 为准）。
- **新增 RFC 5780 联邦部署示例**：
  - `contrib/k8s/multi-instance-federation.yaml`：两成员 Kubernetes 示例（`rstun-fed-a` /
    `rstun-fed-b`，`strategy: Recreate`，`hostNetwork`、
    各自节点具体 IPv4 作 `--listen`、`--alt-peer` 互指、共同 `--alt-port 3479`、同一份
    `--cluster-peer` 成员表、Pod 声明 `stun-alt-udp` 3479/UDP；密钥与 TURN 认证走 `RSTUN_*`
    环境变量，不进 args）。既有非联邦示例 `contrib/k8s/multi-instance.yaml` 仅加交叉引用注释。
  - `contrib/docker/compose-federation.yaml`：同机 loopback 两实例 Compose 示例
    （`network_mode: host`，`127.0.0.2` / `127.0.0.1` 互指、共同 `--alt-port 3479`、分片
    TCP relay 段、`RSTUN_CLUSTER_SECRET` 等环境变量注入）。既有 `contrib/docker/compose.yaml`
    仅加交叉引用注释。
  - 示例注释与文档注明镜像版本门槛（`--alt-peer` 需 `26.410.111+` 或 main 构建；若所用
    `:latest` 尚未包含联邦特性，请 pin 固定 tag 或改用 main 构建）及生产约束（真实 IP / 不同主机、`listen IP == cluster-peer IP`、
    共同 `altPort`、放行 `altPort/udp`）。`contrib/README.md`、`docs/book/src/nat-discovery.md`、
    `README.md` 部署清单与 `.trellis/spec/backend/distribution.md` 同步。

### Helm chart：RFC 5780 集群联邦（`rfc5780.federation`）

- **新能力**：`contrib/helm` 支持集群 RFC 5780 联邦（`--alt-peer` / `--alt-port`）。
  `rfc5780.federation.enabled=true` + 显式 `rfc5780.altPort`（1–65535，所有参与者共用）配合
  `rfc5780.enabled=true` 启用；要求集群模式（`cluster.enabled` 或 `cluster.deployments` 恰好
  其一），与 `rfc5780.altListen` 互斥。单成员模式（`cluster.enabled`）用
  `rfc5780.federation.altPeer` 指定本实例后继；多成员模式（`cluster.deployments`）在每个成员
  条目写 `altPeer`（非参与者留空且不得被指向，参与者至少 2 个并构成有向置换环）。参与者渲染
  `--alt-peer`/`--alt-port`（绝不输出 `--alt-listen`），Pod 与 Service 自动暴露 `stun-alt-udp`
  （UDP，`altPort`），非参与者不暴露；`--cluster-listen`/`--cluster-peer` 等集群参数与
  secret 只进 env 的契约不变。
- **模板期护栏**：缺/非法 `altPort`、非法/自指/缺失目标/非参与者目标/重复目标/环不完整
  （入度非 1）、参与者 `listen` 非具体 IPv4 或 `clusterAddr` IP 与 `listen` 不一致、`altPort`
  与 `listen`/`clusterAddr`/`tlsListen`/`dtlsListen`/`service.port` 冲突、联邦关闭却写 `altPeer`
  等一律 fail；跨 release 完整环与可达性仍由二进制 HELLO v4 启动握手校验。默认 values 渲染与
  改动前逐字节一致，既有非联邦 fixtures 不回归；样例见 `contrib/helm/test/members-federation.yaml`
  与 `single-federation.yaml`，`script/ci/check-helm.sh` 新增联邦正/负例断言
  （188 条断言，helm v3.16.4）。

### RFC 5780 跨实例联邦（集群 `--alt-peer`，HELLO v4）

- **新能力**：多实例集群中每个成员只拥有一个 IP、共享同一 `--listen` 端口（如 EXVlan 三 EIP）
  时，可用 `--alt-peer <ID>` + 显式 `--alt-port <PORT>` 组成有向置换环（2 实例互指、3 实例环），
  在参与成员的 `listen_ipv4:alt_port` 上增加一个只服务 STUN Binding 的 UDP socket；四地址
  `RESPONSE-ORIGIN` / `OTHER-ADDRESS` 与 `CHANGE-REQUEST` 的换端口 / 换 IP / 两者三条路径均从真实
  四地址之一发出（跨成员发射经控制连接 `EMIT_BINDING` 帧，由对端校验目标 socket、发送方 HELLO
  身份、STUN Binding 成功响应与 `RESPONSE-ORIGIN==target` 后 `send_to`）。对端不可达/超时/拒绝时
  入口从本地 socket 回 `500 Server Error`；普通 Binding 与换端口不依赖对端。`--alt-peer` 需要
  非空 `--cluster-secret`，不能与 `--alt-listen` 同用；集群 + `--alt-listen`/单独 `--alt-port`
  明确拒绝并提示改用 `--alt-peer` 或独立单实例端点。`--tcp` 下联邦成员的 TCP Binding 不返回
  RFC 5780 属性；alt socket 上的 TURN 方法按 STUN 路径 `400`。不新增指标名。
- **内部协议（不兼容变更）**：`HELLO_VERSION` 3 → 4，追加 10 字节 RFC 5780 联邦元数据
  （`listen_ipv4 [4]`、`alt_port u16`、`alt_other_ipv4 [4]`）；新增 `EMIT_BINDING` 帧（0x0D）。
  **升级注意**：收到 v3 及更早版本的 HELLO 载荷即被拒绝并给出明确错误
  （`cluster HELLO version N is not supported (expected 4)`；若旧进程不回复直接关闭连接，对端
  只能看到连接关闭），静态成员表需**集群全组同版本重启**；只要任一成员启用联邦，启动握手要求
  **所有成员可达**并完成置换环校验（环非法/端口不一致/重复 IP/指向非参与者/成员不可达均拒绝启动），
  非参与成员启动时若稍后发现联邦成员也会等全员 HELLO 齐全并校验环后才接受链路；重连时若联邦
  元数据与已校验快照不一致会被拒绝且不覆盖缓存。
- **兼容性**：无 `--alt-peer` 的单实例与集群路径行为不变（`frozen` 3×17 不变）；单实例
  `--alt-listen` 四 socket 语义不变。文档（`nat-discovery.md` / `turn.md` / `cli.md` / README）
  与 `.trellis/spec/backend/turn.md` 同步。
- **测试**：`HELLO v4` 往返与旧长度/版本拒绝、`validate_federation_ring` 2/3 环与各类非法形态、
  `FederationPlan` 四路径路由、`EMIT_BINDING` 帧与接收方拒绝、端到端两实例四路径（真实
  `recvfrom` 源）+ 直探 `OTHER-ADDRESS` + 对端宕机 `500` + alt socket 跳过 TURN、`--alt-peer`
  CLI/启动校验单测。

### 修复

- **`--alt-listen` 不再隐式绑定 TCP 监听器**：此前 `bind()` 无条件加入
  `Plan::tcp_listeners()`，未传 `--tcp` 也会占用两个 IP 的 primary 端口 TCP；
  现在仅在 `--tcp` 时绑定（与 CLI 帮助一致），`--alt-listen --tcp` 行为不变。

### 测试与 CI 稳定性

- **preflight 多实例就绪与失败可观测**：`script/lab/rstun-turn.sh` 的 `wait_health_at` 默认
  预算由 5 s 提高到 15 s，健康失败时报告未就绪端点（`127.0.0.1`/`127.0.0.2`）并打印两实例
  日志尾部；`release-preflight.yml` 在 `TURN acceptance`（lean/full）失败时上传
  `turn-lab-logs-<run_id>-<attempt>` artifact（7 天），避免日志随 runner 销毁。
- **多实例跨实例测试确定性**：新增 `mi_owner_b_ports` 预计算 owner-B ring 源端口池，
  UDP/TCP fake LB 支持可重复 `--source-port`；TLS/DTLS 跨实例用例不再依赖 OS 临时端口随机
  落点，消除 `multi-instance-dtls-cross` 假红。
- **共享回环端口探测**：`shared_loopback_port` 改为在 20000–32000 显式轮转扫描并同时占住
  `127.0.0.1`/`127.0.0.2` 的 UDP+TCP 绑定，避免 Windows CI 连续 `bind(0)` 重试全败导致的
  集群单测 panic；规范同步到 `quality-gates.md` §5.4。

## 26.410.110

### 依赖与发布维护

- **依赖补丁升级**：`serde`/`serde_core`/`serde_derive` 1.0.229（已 yanked）→ 1.0.230；
  `socket2` 0.6.5 → 0.6.7、`tokio` 1.54.1 → 1.54.2、`tracing` 0.1.44 → 0.1.45
  （含 `tracing-attributes` 0.1.31 → 0.1.32）、`tracing-subscriber` 0.3.23 → 0.3.24。
  无协议/行为变更；`HELLO_VERSION=3` 与 `26.410.109` 集群兼容。
- **发布自动化**：`release-prep` 在 commit/tag 后显式 dispatch `docs.yml`（`GITHUB_TOKEN`
  push 不触发 push 类 workflow），GitHub Pages 随发版自动刷新，不再停留在上一版。
- **测试稳定性**：加固关闭排空、限流/UDP 洪泛观察窗口与状态轮询上限、TLS reload 半写窗口
  用例，避免 macOS CI 调度抖动假红；写入 `quality-gates.md` §5.4 时序规范。

## 26.410.109

### TURN：多实例明文 UDP TURN 入口回推（`PUSH_CLIENT_UDP`）

- **问题修复**：多实例下明文 UDP TURN 的 peer→client `Data indication` / `ChannelData` 此前由归属
  实例直接用自己的监听 IP 发出；客户端 connected UDP socket 只接受来自发送目标的响应，因此「直连
  入口 IP、owner 是另一实例」（A 形态每实例独立公网 IP、无 LB）时丢回程。
- **入口回推**：归属实例的 `ClientSink::UdpRemote` 把 peer→client 字节经内部控制链路
  `PUSH_CLIENT_UDP`（`0x0C`）推回**创建该 allocation 的入口**；入口校验发送方 ==
  `owner_for(NodeKey(client, Udp, entry_local))` 且本进程确实绑定了该入口监听 socket 后，从该 socket
  `send_to` 客户端（源地址 = 入口）。无持久化入口会话表，不新增指标名。
- **内部协议（不兼容变更）**：`HELLO_VERSION` 2 → 3；`REQUEST`/`PUSH_DATA` 载荷中的
  `listen_port(2)` 改为完整 `entry_local` endpoint；新增 `PUSH_CLIENT_UDP` 帧（`client endpoint |
  entry_local endpoint | bytes`）。**升级注意**：v2 及更早成员在 HELLO 握手即被拒绝
  （`version N is not supported (expected 3)`），静态成员表需**集群全组同时切换/重启**。
- **兼容性**：不写集群参数（无 `--cluster-listen`）的单实例路径逐字节不变（`frozen` 3×17 仍通过）；
  TLS/DTLS/TCP 的 `PUSH_CLIENT`、`dead-owner → 500`、`Refresh(0)` 立即释放、RFC 6062 行为不变。
- **测试**：新增 `cluster_udp_reply_returns_via_the_entry_socket`（connected UDP 跨入口、断言回程源
  地址 = 入口，含 `Data indication` 与 `ChannelData`）、入口发送方/未知 socket 丢弃单测、
  `PUSH_CLIENT_UDP` 帧与 payload 双族往返、HELLO v2/v1 拒绝；lab `multi-instance-udp` 增加 connected
  UDP 跨入口断言（入口 B、owner A）。

## 26.410.108

### TURN：多实例（`--cluster-listen`，默认关闭）

- **归属与转发**：N 个实例在**不要求 5 元组粘性**的负载均衡后仍能正确服务 TURN：确定性成员环
  （FNV-1a + 16 个虚拟点，静态成员表）决定归属，非归属实例把请求转给归属实例执行。
  `Refresh` / `CreatePermission` / `ChannelBind` / `Connect` 不再回 `437`，`Send` / `ChannelData`
  不再静默丢弃；同一 5 元组**并发或重传** `Allocate` 只产生一份 allocation（落败者 `437`，
  同事务 id 重传幂等 `200`）。归属实例不可达 → `500`（不回 `437`、不静默丢）。
- **数据面**：UDP 由归属实例直接回给客户端；TCP/TLS/DTLS 的 peer→client 字节经**入口实例**的
  连接写队列回推（`PUSH_CLIENT`），控制连接断开时立即释放归属实例的 allocation 与 relay socket
  （不等 TTL）。relay 绑定地址按传输类别取归属实例自己的监听地址，同机多 IP 下
  `XOR-RELAYED-ADDRESS` 仍正确。
- **RFC 6062 跨实例**：`ConnectionBind` 落在任意实例都能绑定（按 `CONNECTION-ID` 的实例下标路由，
  绑定后为 `RAW_RELAY` 双向裸字节，半关闭按方向传播、溢出/错误 `ABORT`）；被动模式的
  `ConnectionAttempt` 回推到控制连接所在实例。
- **内部协议**：`--cluster-listen` 同端口 **TCP**（请求/响应/回推/裸字节）+ **UDP**（数据面单向）；
  12 字节帧头 + 可选 HMAC-SHA256；`HELLO v2` 校验 `--listen`/TLS/DTLS 端口、TCP relay 段与**成员表摘要**，
  任一不一致**启动即拒绝**；通配或公网 `--cluster-listen` 必须配 `--cluster-secret`。
- **配置**：新增 `--cluster-listen`、`--cluster-peer <id>@<addr>`（可重复）、`--cluster-secret`、
  `--cluster-instance-id`、`--tcp-relay-ports`（缺省等于 `--relay-ports`；集群 + `--turn-tcp-relay`
  必填，且与 UDP 段、其它成员的段不重叠）。
- **部署前提**：成员间 `--listen`/TLS/DTLS **端口相同、IP 不同**（靠 IP/netns 区分实例）；
  UDP relay 段可共用（bind 失败自动分区），TCP relay 段必须每实例一段；回程源地址必须稳定
  （每实例独立公网 IP / 共享 VIP + DSR / NAT 型 LB）；成员表**静态**，改成员 = 排空重建。
- **零变化**：不写 `--cluster-listen` 时不建任何任务/监听，行为与 `26.410.107` 逐字节一致
  （`frozen` 3 配置 × 17 请求比对）。
- **测试**：新增 34 条单测（305 / `--all-features` 314）与 5 个 lab 项
  （`multi-instance-udp`、`-tcp`、`-tcp-relay`、`-tls`、`-dtls`，含跨实例 relay IP 断言）；
  macOS CI 增加 `lo0` 别名（`127.0.0.2`），无别名时相关单测显式 skip 而非失败。

### Helm / 部署

- **多副本误配护栏**：`contrib/helm` 一个 release 只渲染一个实例 —— `replicaCount > 1`、
  `cluster.enabled` 但 `replicaCount != 1`、缺 `cluster.members`、通配 `--cluster-listen` 缺 secret，
  全部在**模板期** `fail`（此前改成 2 副本只会让多个 Pod 各自建 allocation，TURN 静默坏掉）。
  单成员模式的 `--cluster-listen` 由成员表里本实例那条**推导**（二进制要求两者逐字相等）。
- **一次渲染 N 个成员**：`cluster.deployments` 列表可让一个 release 生成 N 个 Deployment + N 个 Service
  （每成员固定节点、hostNetwork、具体 IP、全组同端口、各自的 relay/TCP 段），`--cluster-peer`
  由同一列表推导，成员表结构上不可能写错；模板期校验重复 id、端口不一致、TCP 段区间重叠、
  同节点、通配/主机名地址、TLS/DTLS 端口不一致等。
- **集群密钥**：新增 `cluster.existingSecret` / `existingSecretKey`（`valueFrom.secretKeyRef` 注入
  `RSTUN_CLUSTER_SECRET`），与明文 `cluster.secret` 互斥、二者必居其一；`envFrom` 只承担
  `RSTUN_AUTH_*`（`env` 优先于 `envFrom`，同名 key 会被忽略）。
- **CI 覆盖**：新增 `script/ci/check-helm.sh`（54 条断言：lint 4 组 values + 正例渲染不变量 +
  6 条负例 + IPv6 四正六负）与独立 `helm` job（helm v3.16.4），模板期护栏从此可回归。
- **修正既有产物**：`contrib/k8s/multi-instance.yaml`（`--cluster-listen 0.0.0.0` 会被二进制拒绝、
  UDP/TCP relay 段重叠）与 `docs/book/src/turn.md` 的多实例示例（缺 `--relay-ports`、TLS 参数重复）
  都已改成能真正启动的形态。

### 文档

- `turn.md` 补 `EVEN-PORT(R=1)` 的容量口径：每个 allocation 会**预留下一个奇数端口 30 秒**
  （RFC 8656 §7.2），一段 N 个端口在 30 秒窗口内约服务 N/2 个带 `EVEN-PORT` 的分配 ——
  紧端口段连续分配撞 `508` 属规范行为，不是泄漏。
### dev.0 之后的修复（正式版独有）

- **安全**：`cargo audit` 新增 `RUSTSEC-2026-0620`（`curve25519-dalek 4.1.3` 的 AVX-512 后端算术缺陷）。
  评估为**不可达**：公告明确 `x25519-dalek` 使用的 x-only 乘法不受影响，且 4.1.3 启用该后端需要
  nightly + `avx512ifma`/`avx512vl`，本项目钉 stable 1.95；`webrtc-dtls 0.12`（最新）仍锁
  `x25519-dalek ^2`，暂无兼容升级路径。已写入 `.cargo/audit.toml` / `deny.toml` 并注明失效条件。
- **依赖**：`sha2 0.11.3`（避开事后被 crates.io 撤回的 0.11.2）、`pin-project-lite 0.2.19`、
  `clap 4.6.10`；CI actions 升级（cosign-installer 4.1.4 / setup-rust-toolchain / setup-go 7）。
- **CI**：`cargo audit` 的 `yanked` 从 warning 改为**硬失败**（锁文件钉撤回版本会让 CI 与
  `cargo install`/下游解析不一致）。
- **测试**：nonce 过期用例改用 2s 寿命 + 2.5s 等待（1s 寿命在秒级取整边界上会让续期 nonce
  出生即过期，Windows CI 必现）。

## 26.410.107

### TURN：RFC 6062 被动模式（`ConnectionAttempt`）

- **入站半条 RFC 6062 打通**：`--turn-tcp-relay` 打开时，peer 主动连入 TCP relay 地址 → 服务器
  accept → **无 permission 立即关闭且不通知客户端**（coturn 实测同行为）→ 有 permission 则在
  **控制连接**上发 `ConnectionAttempt` indication（`CONNECTION-ID` + `XOR-PEER-ADDRESS` +
  `SOFTWARE`；indication 无 `MESSAGE-INTEGRITY`，与 `Data` indication 一致地不带 `FINGERPRINT`），
  客户端在新连接上 `ConnectionBind(该 id)` 后即裸字节双向。**开关关闭时行为逐字节不变**。
- **复用出站状态机**：入站连接直接进 `Pending`，与 `Connect` 共用同一张 `CONNECTION-ID` 表、
  同一 16 条/alloc 上限（超限关连接 + `tcp_quota`）、同一 64 KiB 预绑定缓冲（超限关连接 +
  `tcp_buffer`）与同一个 30s 未 bind 回收；`LIFETIME=0`/过期关连接并 abort accept 任务（端口归还，
  `ss -ltn` 无残留）。accept 失败只记日志并按 20ms 退避重试，不通知客户端。
- **验收**：`turnutils_uclient -T`（隐含 `-y`，此前 `tot_recv=0` 挂到超时）现在 **exit=0 且
  `lost packets 0`**；`turnutils_uclient -P` 判据用「exit=0 + 双向字节 > 0」（coturn 自身 `-P`
  也丢 50%，`lost packets 0` 不可用）。lab 新增 `tcp-relay-passive` 项（探针 14 条断言 + 两个 uclient），
  探针新增 `tcp-relay-passive` 模式可对 coturn 同参跑。
- **测试**：新增 8 条单测（ConnectionAttempt 属性与绑定、无 permission 静默关闭、配额、
  预绑定溢出、30s 回收、`LIFETIME=0` 停 accept、`ClientSink::Udp` 分支、
  indication 送不出去时关掉入站连接并计 `tcp_send`）；`tcp_relay_config()`
  改为**每条测试独占 relay 端口段** —— 之前并发测试共用默认段时，`SO_REUSEPORT` 会让内核把
  peer 轮转投递到别的测试实例上。

## 26.410.106

### 修复：预发布版本的发布链路（dev 演练暴露）

- 版本号含 `-` 的 Release 现在会标 **prerelease**（此前 `/releases/latest` 会被 dev 版本占用，
  Homebrew tap 会同步到预发布）；
- `deb` 资产文件名统一用 `-`（nfpm 产出 `~`；GitHub 会把资产名里的 `~` 改写成 `.`，
  导致 `SHA256SUMS` 与实际下载名不一致、用户 `sha256sum -c` 必失败）。包内 Debian `Version`
  仍是 `~`（预发布排序语义不变）；
- `post-release-verify` 的 deb 断言接受 Debian 化的 `Version`，并把 cosign 安装提前、
  镜像签名依赖安装成功（此前失败链会留下 `exit 127` 的假绿步骤）。

## 26.410.106-dev.0

### 发布产物 keyless 签名（cosign + OIDC）

- Release 资产新增 `SHA256SUMS`（覆盖 13 个核心产物的裸文件名哈希）与 3 个 cosign bundle
  （`SHA256SUMS` + lean/full 两份 SBOM），签名时共 **17** 个资产。签清单而不是逐个签二进制：
  签名数从 10 降到 1，而每个资产的字节仍被清单绑定。**发布产物不再「未签名」**。
- 容器镜像以**同一身份**对 **manifest list digest** 签名（存为 registry 的 OCI 附件，不增加 Release
  资产位）；不使用逐平台递归签名 —— 下游固定的就是 index。
- `release.yml` 新增 `sign` 输入（默认 `true`）与 `id-token: write`；`sign=false` 仅作应急逃生口
  （不产生清单/bundle，发布说明明示「本版未签名」）。签名失败 = 发布失败（不发「声称已签名」的资产）。
- **`sign=true` 只允许从 tag ref 触发**：`prepare` 新增 `Require tag ref when signing` 守卫 ——
  证书身份绑在触发 ref 上（`@refs/tags/rstun-v<version>`），从 `main` dispatch 会得到 `@refs/heads/main`
  并在说明里写出假身份。手工发版请用 `gh workflow run release.yml --ref rstun-v<version> -f version=…`；
  要从分支发版必须显式 `-f sign=false`。
- **预发布自动标 `--prerelease`**：版本号含 `-`（如 `26.410.106-dev.0`）时 `gh release create` 带
  `--prerelease`，已存在的 Release 用 `gh release edit --prerelease=<true|false>` 幂等校正，发布说明
  首行提示「不建议生产使用」。修的是 dev 演练暴露的真实缺陷：漏标让 `/releases/latest` 指向 dev，
  而 tap 的 `sync.yml` 读 latest → `brew install` 会被切到预发布。
- **预发布 deb 的文件名统一用 `-`**：`build-deb.sh` 在 nfpm 打包后把文件名里的 `~` 改成 `-`
  （`rstun_26.410.106-dev.0_amd64.deb`），**包内 Debian `Version:` 仍是 `~`**（`26.410.106~dev.0`）。
  原因：GitHub Release 会把资产名里的 `~` 改写成 `.`，导致 `SHA256SUMS`（按本地名算）与用户下载到的
  名字不一致、`sha256sum -c` 全红；`release.yml` 的暂存步骤另加「不得含 `~`」的断言，
  `post-release-verify` 的 deb 断言同时接受两种 `Version:` 形式。
- `post-release-verify` 新增 `require_signature`（默认 `true`）：逐个 `cosign verify-blob` 把证书身份
  绑定到**本仓 `release.yml` + 该 tag**（issuer = GitHub OIDC），再用 `SHA256SUMS` 校验每个资产的哈希，
  并 `cosign verify <digest>` 校验镜像签名。回看签名上线前的历史版本传 `false` 只告警。
- 新增文档页「验证发布产物（cosign keyless）」（`docs/book/src/verify.md`），README 给出可照抄的三条命令。

### 定时作业可见性（维护者可见）

- 新增 **`schedule-guard`**（每日 06:00 UTC + 每次 push 到 `main` + 手动可调）：检查
  `QA scheduled` / `Verify platforms` 最近一次 `event=schedule` 运行的年龄，超过 **8 天**或
  **从未运行** → 建一条固定标题的 issue（同标题去重，恢复后自动评论并关闭）。背景：本仓实测
  `event=schedule` 运行数为 **0**（两个 workflow 状态都还是 `active`），周度回归可能长期静默未跑。
  `push` 触发是刻意的：cron 整体失效时，只靠 cron 的守卫自己也跑不起来。
  手动 `workflow run` 补跑**不算** schedule 运行，不会清掉告警。

## 26.410.105

### TURN：证书轮询可关闭 / 可调（`--tls-cert-poll`）

- 新增 `--tls-cert-poll <SECONDS>`：默认 **30**（不传时与 .104 逐行为一致）；`0` = **不启动
  轮询任务**，只认 `SIGHUP`；其它正整数 = 轮询间隔（秒）。只用信号轮换的部署（例如侧车写完
  两张文件再发信号）不再在「先写 cert 后写 key」的窗口里收到一次
  `reload_total{result="failed"}` 噪音。
- **半配置仍拒绝启动**：给了该 flag 却没有 `--turn-tls-listen`/`--turn-dtls-listen` →
  启动失败（与 `--tls-cert`/`--tls-key` 同一条规则）；lean 构建给出它同样以
  `` `tls` feature `` 拒绝。Windows 没有 `SIGHUP`，轮询是唯一触发，因此 `0` 启动即被拒绝。
- `RSTUN_TLS_CERT_POLL` 同步映射；指标不变（`rstun_turn_tls_reload_total` /
  `rstun_turn_tls_cert_expires_seconds`）。
- lab 新增 `cert-poll` 项：无 secure 监听 + flag → 拒绝启动；`0` 下改文件 4s **不**重载而
  `SIGHUP` 重载；`2s` 下改文件约 2s 内重载。

### 依赖

- `x509-parser 0.16 → 0.18.1`（证书到期 gauge 的解析器，仅 `tls` 构建）。
  `cert-reload` lab 复验：`expires` 与 `openssl x509 -enddate` **drift 0s**，解析语义未变。

### 发布与回归自动化（维护者可见）

- **发版前预检 `release-preflight`**（只读）：版本钉死点、测试/clippy/fmt、interop 矩阵、
  TURN lean/full、SBOM、deb/brew 渲染、`cargo publish --dry-run` 一次跑完，结论写 step summary。
- **发布后验收 `post-release-verify`**（只读）：13 资产命名、四平台 zip 架构、`--version` 与 tag
  指向一致、两个 deb 的版本/架构、Homebrew formula 类体与 3 个 sha256、镜像 amd64+arm64 manifest。
- **CI 新增 `version-pins` 与 `packaging` 作业**：6 处版本钉死点必须等于 `Cargo.toml`；
  `cargo package` 的清单断言（不含夹具/密钥）与 `cargo publish --dry-run` 提前暴露打包问题。
- **crates.io 自动发布**（`publish-crates`，`release.yml` 内并行作业）：**幂等**（已发布即跳过，
  重跑不红）；版本必须等于检出树的 `Cargo.toml`。
- **`release-prep` 一键发版**：bump `Cargo.toml`/lock、收口 `## Unreleased`、同步 6 处钉死点、
  commit/push、打 tag、dispatch release；`dry_run` 默认 `true`（只出预演，不写远端）。
- **Homebrew tap 自动同步**：`exvlan/homebrew-rstun` 每日 05:30 UTC 反向拉取最新 Release 的
  formula（内容不变则不提交，零 PAT）。

## 26.410.104

### TURN：`turns:` / DTLS 证书热加载（`SIGHUP` + 30s 轮询，免重启）

- **不再重启轮换证书**：把 `--tls-cert`/`--tls-key` 指向的**同一路径**原地覆盖后，
  `kill -HUP <pid>`（Linux/macOS）立即重读；Windows 或不愿发信号时靠 **30s 文件轮询**
  （比对两条路径的 `(mtime,len)`，最坏 30s 生效）。两条触发路径共用同一个
  `load_secure_material`，热载规则与启动规则**逐字相同**。
- **整体原子替换**：一次成功重载重建并替换整个 `rustls::ServerConfig` + `webrtc_dtls::Config`，
  TLS 与 DTLS **同时**生效，不存在「一半新一半旧」。新连接/新 DTLS 会话用新证书；**已建立
  会话保持旧证书**（TLS 1.2/1.3 与 DTLS 均无重协商）。
- **会话恢复**：本实现**从未启用** TLS 会话恢复（`ServerConfig::builder()` 的 rustls 默认是
  `NoServerSessionStorage` + `NeverProducesTickets`），所以重载不影响恢复行为，也不存在
  「首批连接 vs 之后」的差异 —— 每条连接本来就是完整握手。若将来开启恢复，整体替换
  `ServerConfig` 才会清空 TLS 1.2 缓存与 TLS 1.3 ticket key。
- **失败保留旧材料**：不配对、RSA（DTLS 监听下）、非 PKCS#8、截断、空文件等一律拒绝本次重载
  并继续服务旧证书 —— **绝不降级明文、不关闭监听**。失败后 1s 重试一次以跨过「先写证书再写
  私钥」的半写窗口，两次都失败才计一次失败。
- **新指标（固定标签集，仅配了 `turns:`/DTLS 监听时出现）**：
  `rstun_turn_tls_reload_total{result=ok|failed}`、
  `rstun_turn_tls_cert_expires_seconds`（当前 leaf 的 `notAfter − now`，与
  `openssl x509 -enddate` 一致；负值=已过期，`-1`=无法解析）。退出日志同时打印
  `reload_ok`/`reload_failed`/`cert_expires_seconds`。
- **依赖**：新增直接依赖 `x509-parser 0.16`（**optional，仅 `tls` feature**）读证书有效期。
  它本来就在 `Cargo.lock`（`webrtc-dtls` 的传递依赖），**不新增 crate**；lean 构建不受影响。
  unix full 直接依赖 14 → **15**（Windows 13 → 14），`script/ci/gen-sbom.sh` 与 README 同步。
- lab 新增 `cert-reload` 项：SIGHUP 后 TLS/DTLS 新连接指纹同时变化、**已建立的 TLS 会话
  跨重载仍能应答**、轮询路径换第三张证书、坏密钥对保留当前证书且
  `reload_total{result="failed"}` 增长、到期 gauge 与 `openssl` 差 ≤60s。
- **默认路径不变**：全部代码在 `tls` feature 内；不带 `--turn-tls-listen`/`--turn-dtls-listen`
  时没有重载任务、没有新指标，字节冻结（3 配置 × 17 请求）照旧。

### TURN：RFC 6062 出站 TCP allocation（`--turn-tcp-relay`）

- **新开关 `--turn-tcp-relay`（默认关）**：打开后 `Allocate` 的 `REQUESTED-TRANSPORT=6`
  从 `442` 变为真正的 TCP allocation —— 返回一个 TCP relay 地址（无 `CONNECTION-ID`），
  `Connect` 从该地址出站连 `XOR-PEER-ADDRESS`（超时 ≥30s、失败 `447`、重复 `446`、禁用地址
  `403`、每 allocation 上限 16 条 → `508`），`ConnectionBind` 在**新连接**上绑定后该连接变成
  **裸字节**数据面（不再解析 STUN）。**开关关闭时行为逐字节不变**（`Allocate(TCP)` 仍 `442`）。
- **被动模式不做**：`ConnectionAttempt`（peer 主动连入 relay）不在本版范围，因此
  `turnutils_uclient -T`（隐含 `-y`）不能作为验收判据；lab 用自带探针的 `tcp-relay`
  模式跑标准客户端流程（与 coturn 同输出）。
- **语义细节**：UDP/DTLS 控制连接上申请 TCP allocation → `400`；带
  `DONT-FRAGMENT`/`EVEN-PORT`/`RESERVATION-TOKEN` → `400`；`CreatePermission` 正常 `200`
  （`turnutils_uclient -T` 会先发它）；`ChannelBind` → `400`；`Send`/`ChannelData` 丢弃并计
  `tcp_send`；预绑定缓冲上限 64 KiB（超限关连接 + `tcp_buffer`）、pending 30s 未 bind 关闭；
  `LIFETIME=0`/过期关闭全部数据连接而**保留控制连接**（与 coturn 的差异已记录）。
- **`Connect` 成功响应不带 `SOFTWARE`**（coturn 同为 32 字节响应），其余响应照旧。
- **指标**：新增 `rstun_turn_tcp_connections{state=pending|bound}` 与
  `rstun_turn_rejected_total{reason=tcp_connect|tcp_bind|tcp_send|tcp_buffer|tcp_quota}`；
  `--turn` 关闭时仍整体省略。
- **资源口径**：TCP 中继端口用独立端口池（与 UDP 同段但不共享槽位）；数据连接是 accepted
  TCP 连接，占一个 `--max-inflight` 名额；`Connect` 从 relay 地址出站依赖 `SO_REUSEPORT`
  （Windows 回退为临时源端口）。
- `--turn-bandwidth` 不作用于 TCP allocation 的裸字节流（逐包丢弃会破坏流），只统计
  `rstun_turn_bytes_total`；UDP 中继的带宽语义不变。
- lab 新增 `tcprelay` 项；`cleanup` 的残留断言同时检查 UDP（`ss -lun`）与 TCP（`ss -ltn`）。
- **Windows 修正（CI 抓到的两处平台假设）**：TCP Allocate 带 `DONT-FRAGMENT` 不再被 420 gate
  拦成 `420`（RFC 6062 §5.1 步骤 3 要求 `400`，UDP Allocate + DF 的 Windows `420` 不变）；
  「出站源端口 = relay 端口」的断言改由 `RELAY_SOURCE_PORT_BOUND` 控制（Windows 无
  `SO_REUSEPORT`，回退临时源端口），其余双向字节/预绑定/端口归属断言照旧。

### 修复：过期 allocation 被替换时的端口记账错误

- 同一 5 元组在「TTL 已过但 1s 扫描尚未回收」的窗口内重新 `Allocate` 时，旧端口没有归还
  （反而把**新**端口标成空闲）——UDP 与 TCP allocation 都受影响。短 TTL 反复重分配会逐步耗尽
  端口池；TCP 下因 `SO_REUSEPORT` 还可能让两个 allocation 绑到同一端口。
- 已改为归还**被替换项**的端口，并补回归测试 `reallocating_over_an_expired_entry_releases_the_old_port`。
  默认路径的响应字节不变。

## 26.410.103

### TURN：`DONT-FRAGMENT`（0x001A）真实现 + IPv6 relay 回归

- **行为变更**：在**能真的置 DF 的平台**（Linux、macOS/iOS）上，`Allocate` 携带
  `DONT-FRAGMENT` 不再回 `420`（RFC 8656 §7.2 步骤 4 允许的兼容路径），而是在 relay socket
  上**真置 DF**：Linux `IP_MTU_DISCOVER = IP_PMTUDISC_DO`（IPv6 socket 用
  `IPV6_MTU_DISCOVER`），macOS/iOS `IP_DONTFRAG` / `IPV6_DONTFRAG`。置位在 allocation 的
  整个生命周期内有效；`ChannelData` 没有属性位，沿用该设置。`setsockopt` 失败 →
  `500 Server Error` 并计 `rstun_turn_rejected_total{reason="df"}`。
  属性长度 ≠ 0（§18.9 规定无值部分）→ **`400`**。
- **`Send` indication 带 DF（§11.2）**：只对该报文置位、发送后恢复内核默认
  （`IP_PMTUDISC_WANT` / `0`），切换在同一 allocation 的互斥锁内串行化。
  **置位失败 → 丢弃该 indication**（§11.2：置不上 DF 时「按未知 comprehension-required
  属性处理，**因此丢弃该 Send indication**」）：不向 peer 转发、计 `rejected_df`、记日志。
  畸形（长度 ≠ 0）的 DF 属性同样按未知属性语义丢弃并计数。
- **平台口径**：`DONT_FRAGMENT_SUPPORTED = cfg!(any(target_os = "linux", "macos", "ios"))`。
  其它平台（Windows，以及 FreeBSD 等选项名未经验证的 unix）上 `0x001A` 仍是未知
  comprehension-required → `Allocate` 回 `420` + `UNKNOWN-ATTRIBUTES`（§7.2 步骤 4 明文允许），
  同平台的 `Send` 带 DF 走「未知属性 ⇒ 丢弃」的同一语义。
- **新增直接依赖 `libc`**（`[target.'cfg(unix)'.dependencies] libc = "0.2"`）：`socket2 0.6`
  没有 MTU-discover/DF 的 API。它本来就是 tokio/socket2 的传递依赖，**不新增任何 crate**；
  直接依赖计数 unix 口径 9→**10**（lean）/ 13→**14**（full），`gen-sbom.sh` 的断言与
  README「依赖面」已同步；依赖树行数 89→90 / 359→360，二进制体积不变。
- **IPv6 relay 回归**：lab 新增 `ipv6relay` 项（`--listen [::1]` + IPv6 客户端 + IPv6 peer），
  断言 `XOR-RELAYED-ADDRESS` 是 IPv6、`Send`/`Data`/`ChannelData` 双向都有字节 ——
  这条路径此前**完全没有仓内回归**。探针加 `--family inet|inet6`（XOR 编解码按族）。
- **lab 新增 `df` 项**：`turnutils_uclient -g` 从 `error 420` 变成可中继。证据口径：
  `tcpdump -i lo` 的 `flags [DF]` **不是**判别性的（Linux 默认 `IP_PMTUDISC_WANT` 对
  不超过 MTU 的报文本来就置 DF），判别性证据是单测的 `getsockopt` 回读；lab 认领的是
  「`-g` 能中继」+「线上带 DF」两件事，并在输出里说明证据来源。
- 影响面：只有**带** `DONT-FRAGMENT` 的请求字节改变（`uclient -g` 等）。不带它的请求
  与上一版逐字节一致（`plain_response_bytes_are_frozen`、3 配置 × 17 请求冻结对照未变）；
  `raf` 项不再断言 `-g` → `420`。

## 26.410.102

### TURN：`REQUESTED-ADDRESS-FAMILY`（0x0017）不再回 420

- **行为修正（RFC 8656 §7.2 步骤 7 / §18.6）**：`Allocate` 携带
  `REQUESTED-ADDRESS-FAMILY` 时按请求的地址族校验 relay：族一致（IPv4 客户端请求
  IPv4）→ 正常 `200`；请求的族本端提供不了（IPv4 客户端请求 `0x02`，或族值不是
  `0x01`/`0x02`）→ **`440 Address Family not Supported`**；长度 ≠ 4 → `400`；
  保留 24 位忽略。`RESERVATION-TOKEN` 与 `EVEN-PORT`/RAF 互斥 → **`400`**，且该判定
  （§7.2 步骤 5）**先于**族比对（步骤 7）—— 异族 token 也是 `400`（与 coturn 一致）。
- **`Refresh` 按 §8.2（MUST）**：`REQUESTED-ADDRESS-FAMILY` 与 allocation 的 relay 族
  不匹配 → **`443 Peer Address Family Mismatch`**（allocation 存活，含 `LIFETIME=0`
  的异族请求也不释放）；族匹配 → 正常续期；长度 ≠ 4 → `400`；不再回 `420`。
- `DONT-FRAGMENT`（0x001A）**不变**：仍按未知 comprehension-required 属性回 `420`
  —— RFC 8656 §7.2 步骤 4 明确允许「不设 DF 位的服务器」这样做，不是偏差。
- `ADDITIONAL-ADDRESS-FAMILY`（0x8000，comprehension-optional）仍未实现（忽略），
  因此 §7.2 步骤 6（RAF+AAF → `400`）不生效。
- 影响面：只有**带** `REQUESTED-ADDRESS-FAMILY` 的请求字节改变（`turnutils_uclient`
  的 `-e`/`-x`/`-X` 与 aioice 等客户端的显式族请求）；不带该属性的请求与
  `26.410.101` 逐字节一致（`plain_response_bytes_are_frozen`、3 配置 × 17 请求
  冻结对照均未变）。无新增依赖、无新增指标（`rejected_family` 复用）、无 CLI 变化。
- 验收：解析器单测 + 两条 e2e（`Allocate` 7 组断言：匹配 / 440 / 400 / 非法族 /
  保留位 / token 互斥（`0x01` 与 `0x02` 两种族）/ DF 仍 420；`Refresh` 5 组断言：
  异族 443 / 非法族 443 / 异族 `LIFETIME=0` 仍 443 且不释放 / 长度错 400 / 匹配 200）；
  lab 新增 `raf` 项（`uclient -X` 中继、`-x` → `error 440`、`-g` → `error 420`），
  `dtls` 项补 `-S -X`（生产复现形状）。

## 26.410.101

补丁版：依赖升到各自最新 + 上一版积累的功能（T1 TURN、T2 `turns:`/DTLS/REST/带宽、
运维面、鉴权、协议闭环、抗滥用）一并交付。

### TURN：`REQUESTED-ADDRESS-FAMILY`（RFC 8656 §18.6）

- `Allocate` 解析 `0x0017`：族与 relay 一致 → 正常分配；请求异族或族值非 `0x01`/`0x02`
  → `440 Address Family not Supported`；长度 ≠ 4 → `400`；保留 24 位忽略。
- `RESERVATION-TOKEN` 与 `EVEN-PORT`/RAF 互斥 → `400`（§7.2 步骤 5 先于步骤 7）。
- `Refresh` 上族不匹配 → `443 Peer Address Family Mismatch`（§8.2 MUST），且不释放分配。
- `DONT-FRAGMENT (0x001A)` **保持 `420`**：§7.2 步骤 4 明文允许（不是偏差）。
- 影响：`turnutils_uclient` 的 `-e`/`-X`（隐含 RAF）从 `420` 变为可中继；`-x` 得 `440`。
- 不带 RAF 的路径字节不变（`frozen` 3 配置 × 17 请求与上一版逐字节一致）。

### 依赖升级（无协议字节、无 CLI、无指标名变化）

- RustCrypto 栈升到 `digest 0.11` 一代：`hmac 0.12 → 0.13`、`md-5 0.10 → 0.11`、
  `sha1 0.10 → 0.11`、`sha2 0.10 → 0.11`。唯一代码改动是 `src/auth.rs` 里
  `<Hmac<_> as Mac>::new_from_slice` → `<Hmac<_> as KeyInit>::new_from_slice`
  （`digest 0.11` 把 `new_from_slice` 移到了 `KeyInit`）；算法、key 派生（`MD5`/`SHA256`
  长期凭据、`USERHASH` 32 字节、nonce HMAC）与全部 RFC 向量（2202 / 4231 / 1321 /
  5769 §2.4）**逐字节不变**。
- `clap 4.6.8 → 4.6.9`（锁文件里实际变化的唯一 patch）。
  `tokio` / `tokio-rustls` 只把 `Cargo.toml` 的约束文本收紧到 `1.54.1` / `0.26.6`
  （`Cargo.lock` 解析版本未变，运行时行为相同）。CI 门禁与 lab 全绿。
- **`webrtc-util` 保持 0.11**（Dependabot #5 不合并）：`webrtc-dtls` 最新版仍是 `0.12.0`，
  它钉死 `util ^0.11`；把直接依赖升到 `0.17.3` 会让树里出现两份 `webrtc-util`，
  `DTLSConn` 实现的是 0.11 的 `Conn`，`Arc<DTLSConn> → Arc<dyn Conn>` 转换编译失败
  （E0277/E0308）。等上游 `webrtc-dtls` 跟进后再升。
- 直接依赖数不变：`cargo tree -e normal --depth 1` = **9**（lean）/ **13**（full）。
  默认关闭路径的字节冻结（`plain_response_bytes_are_frozen` 与 3 配置 × 17 请求对照）不变。

### TURN（RFC 8656 UDP 中继，`--turn`，T1）

- **`--turn`（默认关闭）**：在现有 STUN socket 上启用 RFC 8656 的 UDP 中继。
  `Allocate` / `Refresh` / `CreatePermission` / `ChannelBind` + `Send`/`Data` indication +
  `ChannelData`（UDP 与 TCP 客户端传输；relay 恒为 UDP）。**强制长期凭据**：缺
  `--realm` / `--auth-secret` / 用户时**启动失败（exit 1）**，不会有匿名开放中继；
  短期凭据同样拒绝。
- **鉴权复用**：TURN 与 Binding 共用同一套 realm/nonce/MESSAGE-INTEGRITY 实现。无 MI → `401` +
  `REALM`/`NONCE`；nonce 过期 → `438` + 新 `NONCE`；错口令/未知用户 → `401`；`401/438` 计入
  同一限速桶。成功响应按请求所用算法签名。
- **生命周期**：默认 **600s**；低于默认的请求按 RFC 8656 §7.2 取默认，高于
  `--allocation-lifetime`（上限 3600s）被截断；`Allocate` 的 `LIFETIME=0` 按默认；**`Refresh`
  缺 `LIFETIME` 按默认续期（§8.2，不再 400）**；`REFRESH LIFETIME=0` 立即释放；permission 5 分钟、
  channel 10 分钟。**同一 transaction id** 的 `Allocate` 重传幂等（同一 relay），**新
  transaction id → 437**；释放后再 `Refresh` → `437`。
- **441 Wrong Credentials**：同一 5 元组、不同用户名 → `441`（RFC 8656 §5/§6.2），三个方法
  （`Refresh` / `CreatePermission` / `ChannelBind`）都拒绝；他人发来的 `LIFETIME=0` 不会删除
  allocation。
- **端口与配额**：`--relay-ports`（默认 49152–65535）耗尽 → `508`；每用户（默认 8）/每 IP
  （默认 16）超限 → `486`；permission 超 `--permission-limit`（默认 10）→ **`508`**（RFC 8656
  §10.2；一条请求带多个 peer 时先校验整条请求，**不做部分生效**）；`ChannelBind` 的隐式
  permission 同样计入；`REQUESTED-TRANSPORT=6` → `442`；族不匹配 → `440`/`443`。
- **`EVEN-PORT`（含 R=1 reservation token）**：coturn 的 `turnutils_uclient` 在每次 Allocate
  都带 `EVEN-PORT`，T1 实现「偶数端口 + 下一个端口保留（30s，`RESERVATION-TOKEN`）」，
  否则标准客户端第一步就 420。`DONT-FRAGMENT` 等未实现的可理解属性仍按 RFC 回 `420`。
- **数据面**：`Send` 只在 permission 覆盖 peer 时转发（否则静默丢弃）；relay 收到 peer 数据时
  命中 channel → `ChannelData`，否则 → `Data` indication；`ChannelData` 不解析 STUN；
  TCP 上的 `ChannelData` 按 4 字节对齐填充。**UDP `ChannelData` 声明长度大于报文 → 静默丢弃**
  （不转发截断内容）；TCP 客户端写队列改为**有界**（64 帧）+ `try_send`，溢出丢 relayed 数据，
  防止已认证客户端用不读连接撑大内存。
- **成功响应带 `SOFTWARE`**（RFC 8656 §14.10 SHOULD，coturn 同样有）；401/438 挑战不带。
- **防护**：拒绝 unspecified / multicast / 本进程监听地址 / 该 allocation 自身 relay /
  **loopback peer**（仅当请求到达的 socket 本身是回环地址时放行，供本地开发与 `-y` 矩阵）→
  `403`（`reason=loopback`）。`--listen 0.0.0.0` 下这条规则才真正堵住
  「peer = 127.0.0.1:<监听端口>」的漏检。同一进程内其它 allocation 的 relay 地址**允许** ——
  这是 `turnutils_uclient -y` 与同 NAT WebRTC 的正常路径。**已知盲区**：宿主自身公网 IP
  需接口枚举才能判定，T1 不引入该依赖，README 已登记。
- **回收**：单一定时扫描任务（1s）清理 allocation/permission/channel；allocation 移除时 abort
  relay 读任务、关闭 socket、端口归还池。验收断言过期后 `ss -lun` 在 relay 段内无监听。
- **观测**：`/metrics` 新增 `rstun_turn_allocations`（gauge）、
  `rstun_turn_bytes_total{direction=in|out}`、`rstun_turn_allocations_total{result=created|expired}`、
  `rstun_turn_rejected_total{reason=quota|ports|family|loopback}`；退出日志打印同一组数字。
  **未开 `--turn` 时这些指标不出现**（与既有的「不输出恒 0」约定一致）。
- **默认关闭零差异**：`--turn` 不在时 TURN 模块不解析、不建表、不生成指标；验收脚本用
  `git archive HEAD` 构建旧二进制，3 组配置 × 17 请求逐字节对照。
- **验收与对照**：新增 `script/lab/rstun-turn.sh`（12 项：启动失败 / uclient 中继 / 401+438 /
  生命周期 / 441 / 通配监听回环 / permission 508 / 486 / 端口 508 / 回收 / 字节冻结 /
  coturn 对照）与 `script/lab/rstun-turn-probe.py`
  （标准库最小 TURN 客户端，同一步骤可对 coturn 与 rstun 各跑一次再 diff）。
  与 coturn 的差异：`LIFETIME=0` 之后再 `Refresh`，本服务按 RFC 8656 §7.2 回 `437`，
  coturn 会「复活」该 allocation（宽松实现）；其余中继步骤逐行一致。
- **无新增运行期依赖**：`cargo tree -e normal --depth 1` 仍是 9 个。

### TURN T2（`turns:` / DTLS / REST 凭据 / 带宽配额）

- **两种构建（feature gate）**：`default = []` → **lean**（STUN + TURN UDP/TCP + REST + 带宽，
  9 个直接依赖、release ~3.6 MB）；`--features full`（=`tls` + `dtls`）→ 再加 `turns:`(TLS) 与
  DTLS（13 个直接依赖、未 strip 的 release 7.9 MB、201 个唯一 crate）。
  TLS/DTLS 的监听、材料解析、连接处理与
  单测全部 `#[cfg(feature = …)]`；四个 flag 仍出现在 `--help`（帮助不随构建变化），lean 下给出
  它们会**拒绝启动**并指明缺哪个 feature（`cargo build --features tls,dtls`）。`--rest-secret`
  与 `--turn-bandwidth` 不 gate：lean 的 UDP/TCP TURN 一样能用。
- **TLS 监听（`--turn-tls-listen` + `--tls-cert`/`--tls-key`，`tls` feature）**：在 T1 的 TCP 分帧之上套
  TLS 1.2/1.3（`tokio-rustls`，provider 固定 ring）。证书/私钥**启动时**解析：路径不可读、
  不配对、有监听没材料 → **启动失败**（不降级明文）；TLS 与明文不共用端口。握手 5s 超时、
  失败计数进退出日志（`handshake_failed`），日志不含证书内容。
- **DTLS 监听（`--turn-dtls-listen`，`dtls` feature）**：`webrtc-dtls` 0.12（纯 Rust）实现 DTLS 1.2；
  **一个 datagram = 一个 STUN/TURN 消息或一个 `ChannelData`**（与 UDP 同构，无 4 字节对齐），
  5 元组的客户端传输记为 `Dtls`。握手在每客户端任务里做（5s），**不阻塞 accept**；
  私钥须 PKCS#8 + ECDSA P-256/Ed25519（上游限制，启动时明确报错）。
- **REST 临时凭据（`--rest-secret`）**：coturn `use-auth-secret` 兼容，
  `username=<expiry>:<label>`、`password=base64(HMAC-SHA1(secret, username))`（标准 base64）。
  过期 → `401`（不是 438）；错 secret → `401`；**与长期凭据并存时 REST 优先**，label 可含 `:`。
  复用 `auth` 的 HMAC 与长期 key 推导，不新增依赖。
- **带宽配额（`--turn-bandwidth`，默认 1 MiB/s、0=不限）**：每 allocation 双向令牌桶，
  容量 1 秒；超限丢包并计数（`rstun_turn_bytes_dropped_total{direction=in|out}`），
  allocation 与通话不受影响。新增退出日志字段 `bytes_dropped_in/out`。
- **依赖与体积（实测）**：full 构建里直接依赖 9 → 13（`tokio-rustls`、`rustls-pemfile`、
  `webrtc-dtls`、`webrtc-util`；最后一个只是把上游同版本传递依赖提升为直接依赖，不新增 crate）、
  唯一 crate 65 → 201、未 strip 的 release 二进制 **3.5 MB → 7.9 MB**
  （LTO+strip 后的发布/镜像二进制：2.35 MB → 4.80 MB）。**默认 lean 构建不受影响**：
  仍是 9 个直接依赖、未 strip release **3.77 MB**（+0.25 MB 来自 REST 与带宽代码）。
  设计估计 +1.2 MB，实测更高 —— 这正是最终选择 feature gate 的原因。
- **`cargo audit`**：`RUSTSEC-2026-0387`（`crypto-bigint 0.5.5` 常量时间时序差异，修复版本与
  `elliptic-curve 0.13` 不兼容）进 `.cargo/audit.toml` 允许清单，附「仅 full 构建、仅
  `--turn-dtls-listen` 可达、每次发版前复查」的说明；`cargo audit` 退出码恢复 0。另有 3 条
  unmaintained 警告（`bincode`/`pin-utils`/`rustls-pemfile`，均在 `tls`/`dtls` 链上），不影响退出码。
- **验收**：`script/lab/rstun-turn.sh` 扩到 **17 项**，新增 `tls` / `dtls` / `rest` / `bandwidth`
  与 `--tls`/`--dtls` 快捷参数（会自动 `--features full` 构建；lean 二进制下 tls/dtls 记 SKIP
  并说明，不是失败）；`coturn` 项扩展为同参数对跑 TLS（`uclient -S -t`）、
  DTLS（`uclient -S`）与 REST（`use-auth-secret` 的独立实例 + 逐行 diff 探针）。
  探针新增 `rest` 模式（有效 / 过期 401 / 错 secret 401 / 含 `:` 的 label），每个用例用
  新的源端口（独立 5 元组），避免「已有 allocation」遮蔽凭据判定。
- **默认关闭零差异**：不配 T2 开关时 TURN 行为与 T1 一致；`frozen` 项仍是 3 配置 × 17 请求
  与 T1 基线逐字节相同（lean 与 full 两种构建都跑）。
- **B1 修复**：DTLS 的密钥规则（PKCS#8 + ECDSA P-256/Ed25519）此前在 full 构建里**无条件**
  应用，导致「只开 `--turn-tls-listen` + Let's Encrypt RSA 证书」被错误拒绝。现在只在该次启动
  真的配了 `--turn-dtls-listen` 时才解析/校验 DTLS 材料（`SecureMaterial.dtls: Option<_>`）；
  RSA 证书可以用于 `turns:`，同时开 DTLS 时仍然报错退出。lab `tls` 项新增该用例，单测
  `full_build_accepts_an_rsa_certificate_when_dtls_is_off` 覆盖两个方向。
- **CI 供应链审计**：Linux `test` 作业加 `cargo audit`（`rustsec/audit-check`，锁 commit SHA，
  ignore 列表与 `.cargo/audit.toml` 同步）。
- **发布/CI**：每个平台产出**两份**（lean `rstun-<platform>-<version>.zip`、full
  `rstun-full-<platform>-<version>.zip`，资产 4 → 8，release 作业断言恰好 8 个）；镜像改为
  `--features full` 构建（容器是 `turns:` 的主要用途）；CI 的 `test` 作业按
  `--no-default-features` / `--all-features` 各跑一次 `cargo test` + `clippy`。

### 运维面（readiness / metrics / `RSTUN_*` / 优雅 drain / 部署清单）

- **`--health-listen <addr>`（默认关闭）**：可选的最小 HTTP/1.1 端点（**手写，未引入
  hyper/axum**，运行期依赖仍是 9 个）。资源维度的两条硬上限：**整条连接 2 秒**（读头与写响应
  共用同一个截止时间 —— 每读重置的超时挡不住「每 1.5s 发 1 字节」的慢速客户端）与
  **并发连接上限 `--health-max-connections`（默认 64，可用 `RSTUN_HEALTH_MAX_CONNECTIONS` 配）**：
  超出上限**不排队**，立刻回 `503 too many concurrent connections` 并关闭（排队会保留洪水想
  耗尽的 fd），超限次数见新指标 `rstun_ops_rejected_total`。请求头（含终止空行）上限 **8192
  字节**：恰好 8192 可服务、8193 起 `400`。`GET /healthz` 只在**每个已配置监听都还在服务**时回
  `200 {"status":"ok","listeners":N}`；任一 listener 任务退出（错误返回 / 被 abort）→
  `503 {"status":"degraded",...,"stale":[...]}`；drain 期间 → `503 {"status":"draining"}`。
  其它方法 `405` + `Allow`，未知路径 `404`，带**非零** `Content-Length`（或 `Transfer-Encoding`）
  的请求 `400` 并关连接（`Content-Length: 0` 视为没有 body）；一个连接只答一个请求、读超时 2s、
  请求头（含终止空行）上限 8192 字节、整条连接 2s 总时限、并发连接上限，不读 body。
  **不给该参数时没有 HTTP 监听、没有额外任务、字节行为不变**。
- **`GET /metrics`（Prometheus 文本）**：`rstun_requests_total{transport,result}`、
  `rstun_rate_limited_total{scope}`、`rstun_inflight_dropped_total`、
  `rstun_reflect_rejected_total`、`rstun_denied_total`、`rstun_allowlisted_total`、
  `rstun_fingerprint_rejected_total`、`rstun_socket_errors_total{transport}`、
  `rstun_auth_total{result}`、`rstun_build_info{version}`、`rstun_start_time_seconds`、
  `rstun_uptime_seconds`、`rstun_health`。与退出统计**同一组 `Counters`**（不双份计数）；
  标签集合固定（三个枚举维度）。`rstun_turn_*` 只在 `--turn` 时输出（见上方 TURN 小节；
  未开启时不是恒 0）。
  为此 `ServerStats` 新增 transport × outcome 桶（`ok/error/ignored/dropped`），退出日志的
  `received/answered/dropped` 语义**未变**（含既有的「反射拒绝会同时记 answered 与 dropped」）。
- **`RSTUN_*` 环境变量映射**：每个 flag 一个同名变量（大写、`-` → `_`），列表用逗号分隔。
  **空字符串视为未设置**（compose 的 `${RSTUN_REALM:-}` 不会把启动打挂）；
  `RSTUN_VERBOSE=1` 与 `--verbose` 等价（环境变量现在在日志初始化**之前**应用）。
  **命令行显式值优先**（`--listen` 与 `RSTUN_LISTEN` 不合并），只补没写的那些；解析失败
  **启动失败并指明来源**（`RSTUN_ALT_PORT: invalid value …`）；启动日志列出实际生效的变量；
  未映射的 `RSTUN_*`（如 `RSTUN_BUILD_VERSION`）被忽略。
- **优雅退出（drain）**：`--drain-timeout`（默认 5s，0 = 立即）。SIGTERM 后 UDP 停 `recv_from`、
  TCP 停 `accept`、已建连接不再读新帧，等在途（datagram / TCP 连接 / 正在处理的帧）完成后
  打印统计并退出 0；超时则 `warn` 并照样退出（退出码仍 0）。**第二个 SIGTERM 立即退出**。
- **部署清单（`contrib/`）**：`systemd/rstun.service`、`docker/compose.yaml`
  （`network_mode: host` + `/dev/tcp` 健康检查）、`k8s/{deployment,service}.yaml`
  （`hostNetwork`、`readinessProbe → /healthz`、只读根文件系统、`externalTrafficPolicy: Local`；
  RFC 5780 的 alt 端口随 `rfc5780.altPort` 一起暴露）、
  `helm/`（最小 chart，values 覆盖 listen/rfc5780/health/abuse，无第三方 chart 依赖）。
- **测试 +28**：`RSTUN_*` 映射与优先级（含空值、连接上限）、HTTP 解析六种结局、
  **慢速客户端被 2s 总时限关闭**、**并发上限立刻 503 且端点仍服务**、**请求头 8192/8193 边界**、
  `/healthz` 200→503（真实 socket）、`/metrics` 固定标签集合与随计数增长、
  `wait_idle` 等在途/到点放弃、`Lifecycle` 订阅。
  回归：`interop all` 42 项、`abuse` 10 组、冻结测试全绿；`cargo tree -e normal --depth 1` 仍 9 个。


### 鉴权（RFC 5389 §10 短期/长期 + RFC 8489 §9.2，**默认关闭**）

- **短期凭据**（`--auth-user` + `--auth-pass`，或 `--auth-file` 多用户）：key = 口令
  （RFC 5389 §15.4），校验 `MESSAGE-INTEGRITY`（HMAC-SHA1）。缺 `USERNAME`/`MESSAGE-INTEGRITY`
  → `400`（§10.1.2）；未知用户/口令不符 → `401`。**没有任何凭据配置时行为与 `26.410.100`
  逐字节一致**（17 请求 × 3 配置对照 + 冻结测试）。
- **长期凭据**（`--realm` + `--auth-secret` + `--auth-file`/`--auth-user`）：无凭据 → `401`
  （`REALM` + `NONCE` + `PASSWORD-ALGORITHMS`）；nonce 过期 → `438` + 新 `NONCE` + `REALM` +
  `PASSWORD-ALGORITHMS`；口令/用户/realm 不符 → `401`。key = `MD5(username:realm:password)`。
  **缺失 ≠ 无效**：缺 `REALM` / `NONCE` / 身份属性（`USERNAME` 与 `USERHASH` 都缺）→ `400`，
  值不对 → `401`（RFC 8489 §9.2.4）。
- **RFC 8489 的 SHA256 / PASSWORD-ALGORITHM(S) / USERHASH**（**不是**「8489 全量」：
  nonce cookie 与 `SECURITY-FEATURE` 位未实现，见 README「未实现（有意）」）：
  `MESSAGE-INTEGRITY-SHA256`（key = `SHA256(user:realm:pass)`）、`PASSWORD-ALGORITHM`
  协商（缺省 MD5，coturn 兼容）、`PASSWORD-ALGORITHMS` 广告、`USERHASH`
  （**§14.4，完整 32 字节** `SHA256(user:realm)`；16 字节截断值按值无效回 401）。
  `--auth-require-sha256` 拒绝 MD5 凭据（401）。
- **无状态 nonce**：`base64url( expiry(5B) | HMAC-SHA256(secret, expiry|client_ip)[..11] )`，
  默认 1 小时（`--nonce-lifetime`）。同一 `--auth-secret` 的实例互认对方的 nonce，
  重启不失效，**没有服务端表**。过期判定严格（设计稿的 ±5 分钟宽限未实现，见 README 说明）。
- **响应也签**：通过鉴权的 **200 / 420 / 400** 都带与请求同算法的 `MESSAGE-INTEGRITY` /
  `MESSAGE-INTEGRITY-SHA256`（RFC 5389 §10.2.2），`stun-types` 的 `validate_integrity`
  可以验签。**`500` 不签名**（在 `decide` 之下的发送/编码失败路径上拿不到 identity）。
- **判定顺序**：准入（限速/反射防护）→ FINGERPRINT → 300 → **鉴权** → 420 → 400 组合 → 应答。
  `300` 先于鉴权（重定向不需凭据），FINGERPRINT 先于鉴权；`401`/`438` 同样先过限速桶。
- **放大面（已登记）**：`401` 与 `438` 都是 **96 字节**（realm `example.org`；对 20B 请求
  4.80×、对 28B 3.43×），带 MI 的 200 = 76 字节。**开鉴权必须同时开限速**；配了凭据但没开
  任何抗滥用开关时启动即 `warn`。开鉴权会打断匿名 ICE（README 明写）。反射防护在开启鉴权时
  按「签名后的成功响应」与「401 挑战」的较大者估算，避免把 96B 的 401 按 76B 估低。
- **依赖 5 → 9**：`hmac` / `sha1` / `sha2` / `md-5`（RustCrypto，纯 Rust、无 C）。
  常量时间比较自写（`auth::ct_eq`），没有引入 `subtle` 作为直接依赖；自写 base64url（22 字符
  nonce），没有引入 `base64`。
- **非法配置启动失败**：`--auth-user` 缺 `--auth-pass`（及反向）、`--realm` 缺 `--auth-secret`
  （及反向）、`--realm` 无用户、`--nonce-lifetime 0`、`--nonce-lifetime` 无 `--realm`、
  `--auth-require-sha256` 无 `--realm`、`--auth-file` 读不到/格式错/空文件。
- **互操作**：新增 `rstun-interop.sh auth` 项（独立 Python 客户端算 key/MAC：401 → MI → 200
  → 验签 → 错口令 401 → 32 字节 `USERHASH` 200 / 16 字节 401，15 条断言，矩阵 41→42 项 /
  191→203 条）；`tests_interop` 新增
  `stun-types` 长凭证请求双向（SHA1 + SHA256）；`auth` 模块用 RFC 5769 §2.4 原文向量
  （`MESSAGE-INTEGRITY = f6702465…`）锁死校验侧公式。

### 协议闭环（`500` / `FINGERPRINT` / `ALTERNATE-SERVER` / RFC 8489 语义）

- **`500 Server Error`**（RFC 5389 §15.6）：`send_to` 失败（除 `ConnectionRefused` /
  `NetworkUnreachable` / `AddrNotAvailable` 这类客户端地址问题）与内部不变量失败时回 `500`，
  不再是只写日志。响应固定 **40 字节**、固定文案 `Server Error`；`io::Error` 只进日志，
  不泄露路径/errno，也不构成放大面。
- **`FINGERPRINT` 校验**（RFC 5389 §15.5）：`--check-fingerprint`（默认关闭）。存在时必须
  **是最后一个属性**且值恰好 4 字节；值 = `CRC32(消息中该属性之前的字节) XOR 0x5354554e`，
  CRC 覆盖范围**包含「Length 已计入该属性」的头部**（§15.5 原文，与 RFC 5769 §2.1–§2.3 的
  标准字节一致）。不匹配 → `400`；`--fingerprint-action drop` 时静默丢弃并计数
  （`fingerprint_rejected`，同时 +1 `dropped`）；结构错误（非末位 / 长度非 4）永远 `400`。
  关闭时 `FINGERPRINT` 照旧被忽略，字节不变。
- **`ALTERNATE-SERVER` / `300 Try Alternate`**（RFC 5389 §15.11）：`--alternate-server <ip:port>`
  （可重复，只取第一个）。配置后**所有** Binding 请求回 `300` + `ALTERNATE-SERVER`
  （明文 `0|family|port|address` 布局），**重定向优先于 RFC 5780**（带 `CHANGE-REQUEST` /
  `RESPONSE-PORT` 也回 300，且从入口 socket 回）；非 Binding 方法仍是 400。
  IPv4 响应 56 字节 / IPv6 68 字节；**裸 Binding 的 300 不在反射防护域**，带 `RESPONSE-PORT` /
  `CHANGE-REQUEST` 的请求仍受防护管辖，且估算的是实发的 300（不是不会被发送的成功响应）。
- **RFC 8489 属性语义**：未开鉴权时 `MESSAGE-INTEGRITY-SHA256` / `PASSWORD-ALGORITHM` /
  `USERHASH` 按「理解但不用」忽略（不触发 420）；鉴权本身见上面「鉴权」一节。
- **CRC-32 自实现**：新增 `src/crc32.rs`（IEEE 查表，`const fn` 建表），本轮零新依赖
  （`cargo tree -e normal --depth 1` 当时仍是 5 个；鉴权带来的 4 个见上面「鉴权」一节）；
  RFC 5769 §2.1 的 `0xe57a3bcf` 作为向量锁死。
- **兼容性**：两个开关都不给时行为/字节与 `26.410.100` 完全一致
  （`plain_response_bytes_are_frozen` + 68 组「旧二进制 vs 新二进制」逐字节对照：
  17 个请求 × 默认 / `--mapped-address` / `--alt-listen` / `--check-fingerprint`）。
- **互操作**：`tests_interop` 新增 `300` / `500` 的 `stun-types` 解码与 RFC 5769 FINGERPRINT
  校验；互操作矩阵 `probe` 新增 `fingerprint` / `fingerprint-drop` / `alternate` 三项，
  共 **42 项子用例 / 203 条断言**。

### 抗滥用（默认全关）

- **每源限速**：`--rate-limit [REQ/S]`（裸写 200，突发 `2×rate`，`--rate-burst` 覆盖）、
  `--rate-limit-port [REQ/S]`（裸写 20）。64 分片 `Mutex<HashMap<…>>` 令牌桶，毫秒级
  `Instant` 精度，条目硬上限 65536（约 4 MiB），10 分钟不活跃回收 + 每 60 秒后台清扫。
- **在途上限**：`--max-inflight N`（`tokio::sync::Semaphore`）。UDP 一个 datagram 一个槽位
  （应答后释放；**只在设置了该参数时**才「每 datagram 一个任务」，否则保持串行），
  TCP 一条连接一个槽位（`accept` 取、关闭释放，挡「握手后不说话」的洪水）；
  满时 UDP 静默丢包并计数、TCP 直接关连接（不回 486 —— 与「不放大」一致）。TCP 的请求级
  限速仍每次查桶，一条连接不能流水绕过。
- **全局限速**：`--global-rate REQ/S`，与源地址无关的最后一道闸。
- **反射防护**（核心，独立成立）：含 `RESPONSE-PORT`（或带 `--alt-listen` 时的
  `CHANGE-REQUEST`）的请求，若小于 `--reflect-min-request`（默认 **20** = STUN 头长）
  或估算响应超过 `max(请求 × --reflect-ratio, 请求 + 32)`（默认 ratio **2.0**），则拒绝。
  32 = 重定向响应必带的固定属性（`XOR-MAPPED-ADDRESS` 12，`--alt-listen` 再加
  `RESPONSE-ORIGIN` + `OTHER-ADDRESS` 24）。**管辖范围内**（UDP 且确实能重定向）且
  < **40 字节**的请求，成功响应**省略可选的 `SOFTWARE`**（RFC 5389 §15.5.1）：
  28 字节探针于是得到 32 字节（无 alt，1.14×）或 56 字节（有 alt，2.00×），
  放大被压到固有下限，比例规则才真的能拒
  （例：`--alt-listen` 下 40 字节的 `CHANGE-REQUEST` + `PADDING 8` 会得到 88 > 80 → 400）。
  省略只发生在**开启防护时**：关闭防护仍是 52 字节（含 `SOFTWARE`），与 `26.410.100` 逐字节一致；
  普通 Binding、TCP 探针、无 `--alt-listen` 的 `CHANGE-REQUEST` 与 ≥ 40 字节的探针
  也照旧带 `SOFTWARE`。
  拒绝时回 `400`（40 字节），**若 400 本身也会放大（严格 `请求 × ratio`）则静默丢弃**；
  `--allow` 命中的源完全豁免反射防护。每源 IP 限速对伪造源无效，这条不依赖源地址。
- **名单**：`--allow CIDR` / `--deny CIDR`（可重复，最长前缀匹配，deny 赢平局，
  支持 IPv6 并把 `::ffff:a.b.c.d` 折叠成 IPv4）。`--allow` 只跳过每源桶**与反射防护**，
  全局限速与在途上限仍生效。判定顺序为 **名单 → 在途 → 速率**（deny 优先，运维直觉）。
- **可观测**：退出时打印 `rate_limited_ip` / `rate_limited_port` / `rate_limited_global` /
  `inflight_dropped` / `denied` / `reflect_rejected` / `allowlisted`；
  `--verbose` 下每个被拒请求带 `reason=` 与 `counter=`。**不新增 HTTP / metrics 端点**。
- **兼容性**：不给任何上述参数时**不建表、不建信号量、不起后台任务**，响应字节与
  `26.410.100` 完全一致（`plain_response_bytes_are_frozen` 与
  `enabled_guard_leaves_plain_answers_byte_identical` 锁住）；非法值（0、负数、
  `--rate-burst` 单独出现、`--reflect-min-request < 20`、`--reflect-ratio <= 0`、
  CIDR 解析失败）一律启动失败。
- 工程：tokio 只多开 `sync` feature（本轮没有新增依赖；鉴权的 4 个 crate 见上面）；新增
  `script/lab/rstun-abuse.sh`（关/开限速、单源洪水、反射防护默认值与严格门槛、
  allow/deny、`--max-inflight`、TCP 洪水的对照矩阵，逐条断言真实字节数与放大比，
  不需要 root/NET_RAW）。

## 26.410.100

- 首次发布到 crates.io：`cargo install rstun`（lean）/ `cargo install rstun --features full`

首个独立发布（仓库 `github.com/exvlan/rstun`，整仓 MPL-2.0）。

### 协议合规（T0）

- **`420 Unknown Attribute`**（RFC 5389 §7.3.1/§15.9）：请求里出现未实现的
  comprehension-required 属性时返回 `0x0111` + `ERROR-CODE 420` +
  `UNKNOWN-ATTRIBUTES`（`0x000A`）。值长度恰为 `2×N`（N=1/2/3 → 2/4/6 字节），
  不足 4 字节由通用 TLV padding 补齐且**不计入** Length —— **不重复末项**
  （那是 RFC 3489 的写法，5389 已删除该规则）。
- **「已知属性」表**：显式收录鉴权簇（`USERNAME` / `MESSAGE-INTEGRITY` /
  `MESSAGE-INTEGRITY-SHA256` / `REALM` / `NONCE` / `PASSWORD-ALGORITHM` / `USERHASH`）
  与 ICE 簇（`PRIORITY` / `USE-CANDIDATE` / `ICE-CONTROLLED` / `ICE-CONTROLLING`），
  它们**不**触发 420 —— 否则正常 ICE 客户端会被打死。
- **`MAPPED-ADDRESS`**（RFC 5389 §15.1）新增 `--mapped-address` 开关，**默认关闭**；
  关闭时响应字节与拆分前**逐字节一致**（`plain_response_bytes_are_frozen` 冻结测试锁住）。
- **`RESPONSE-PORT`**（RFC 5780 §7.5）：按**目的端口**语义实现 —— 响应发往
  「请求的源 IP + 指定端口」，**源 IP / 源端口不变**；仅 UDP。
- **`PADDING`**（RFC 5780 §7.6）：回显且**永不放大**。
  有意偏离 §6 对响应侧 PADDING 的 SHOULD（「按出接口 MTU 补齐」）：我们回显请求长度，
  理由是「无放大风险 / 行为确定 / 易测」，详见 README「有意偏离」。
- **`PADDING` + `RESPONSE-PORT` 同时出现 → `400 Bad Request`**（RFC 5780 §10 MUST）。

### 多地址 / IPv6 共存

- `--alt-listen` **不再要求「恰好一个地址」**：`--listen` / `--listen-v6` 均可重复，
  **primary = 命令行顺序里第一个 IPv4 `--listen`**（不排序、不猜），其余 v4 地址与
  全部 `--listen-v6` 只做普通 Binding：不带 `RESPONSE-ORIGIN` / `OTHER-ADDRESS`，
  收到 `CHANGE-REQUEST` 按 §5 忽略（仍从原 socket 回包）。
- `--listen-v6` 以 **v6-only** 绑定，可与 `--listen` 同端口共存，且**不参与** primary 选择。
- `--tcp` 与 `--alt-listen` 可同时开启（TCP 上 `CHANGE-REQUEST` / `RESPONSE-PORT` 被忽略）。

### 互操作验证（T1）

- **四方矩阵全绿**：coturn `turnutils_stunclient` 4.6.1、pion/stun v3.1.7、
  webrtc-rs `stun` 0.17.3、`stun-types` 2.0.5，双向（他们发 → 我们答；我们发 → 他们答），
  共 38 项子用例 / 176 条断言。
- **RFC 5769 §2.1–§2.4** 四段标准字节全部通过（§2.2/§2.3 的 `XOR-MAPPED-ADDRESS`
  可逐字节重建）。
- **`cargo-fuzz` 解析路径 600 s**：`Done 84319569 runs in 601 second(s)`，零 panic、零挂死。
- 报告与原始输出摘录见 [`docs/interop-matrix.md`](docs/interop-matrix.md)。

### 工程

- 仓库独立：无 workspace、无 path 依赖，`cargo tree -e normal` 只有
  `clap` / `socket2` / `tokio` / `tracing` / `tracing-subscriber`（`stun-types` 仅测试用）。
- `Cargo.lock` 随源码提交；`rust-toolchain.toml` 固定 1.95（rustfmt + clippy）。
- 构建版本注入统一用 **`RSTUN_BUILD_VERSION`**（`<version>+<sha6>`）；
  `EXVLAN_BUILD_VERSION` 仅作为旧构建链路的兼容回落保留。
- CI：三平台单测 + fmt/clippy + UDP/TCP 冒烟 + IPv6 冒烟；
  发布：四平台 zip + `ghcr.io/<owner>/rstun` 双架构（amd64/arm64）镜像。
