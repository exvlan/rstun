# 执行计划：helm 多副本护栏（M1）→ 成员列表渲染（M2）

## M1 · 误配护栏（本轮）

| # | 事项 | 位置 | 验证 |
| --- | --- | --- | --- |
| 1.1 | `replicaCount > 1` → `fail`（含原因 + 文档链接） | `contrib/helm/templates/deployment.yaml` | `--set replicaCount=2` → error |
| 1.2 | `cluster.enabled` + `replicaCount != 1` → `fail` | 同上 | 负例 |
| 1.3 | `cluster.enabled` 无 `members` → `fail` | 同上 | 负例 |
| 1.4 | 通配 `cluster.listen` 无 `secret` → `fail` | 同上 | 负例（`0.0.0.0` 与 `::`）|
| 1.5 | 渲染 cluster flags + `RSTUN_CLUSTER_SECRET` | args / env 段 | 正例，逐行 grep |
| 1.6 | `values.yaml` 增 `cluster.*` 注释段；`contrib/README.md` 两种用法 + 前提 | values / README | 人工读 + `check-docs` |

### 验证命令

```bash
H=./helm   # 或 PATH 里的 helm
$H template t contrib/helm >/dev/null && echo default-ok
$H template t contrib/helm --set replicaCount=2 2>&1 | grep -o "Error:.*"
$H template t contrib/helm --set replicaCount=2 --set cluster.enabled=true 2>&1 | grep -o "Error:.*"
$H template t contrib/helm --set cluster.enabled=true --set cluster.secret=s 2>&1 | grep -o "Error:.*"
$H template t contrib/helm --set cluster.enabled=true \
  --set 'cluster.members={a@10.0.0.11:34970,b@10.0.0.12:34970}' 2>&1 | grep -o "Error:.*"
$H template t contrib/helm --set cluster.enabled=true --set cluster.secret=s \
  --set cluster.instanceId=a --set cluster.tcpRelayPorts=51100-51199 \
  --set 'cluster.members={a@10.0.0.11:34970,b@10.0.0.12:34970}' \
  | grep -E "cluster-|RSTUN_CLUSTER_SECRET"
bash script/ci/check-docs.sh --no-build
```

## M2 · 成员列表渲染（下一轮，需 review gate）

| # | 事项 | 验证 |
| --- | --- | --- |
| 2.1 | `values.cluster.deployments[]`（id / node / listen / tlsListen / dtlsListen / relayPorts / tcpRelayPorts） | 结构文档 + 示例 |
| 2.2 | 每个成员渲染一个 Deployment（`replicaCount: 1` + `nodeSelector`），`--cluster-peer` 由同一列表推导 | `helm template` 出 N 个 Deployment，args 交叉核对 |
| 2.3 | 模板期校验：与 `replicaCount` 互斥、`tcpRelayPorts` 两两不重叠、`listen` 不允许通配、id 不重复 | 4 个负例 |
| 2.4 | Service（每成员一个 `externalTrafficPolicy: Local`）与 docs 补充 | `kubectl --dry-run=client` |
| 2.5 | 默认路径零变化 | 默认渲染 diff 为空 |

## 进度

| 阶段 | 状态 | 证据 |
| --- | --- | --- |
| M1 | **完成** | `helm lint` 0 failed；默认渲染与改动前**逐字节一致**；4 负例全部 fail（`replicaCount=2`、`+cluster`、缺 `members`、通配 `0.0.0.0`/`[::]` 缺 secret）；`[::1]` 不误伤；正例渲染 4 类 flag + `RSTUN_CLUSTER_SECRET`（密钥不在 args）；`check-docs` 绿 |
| M2 | **完成**（含复验收口） | `cluster.deployments` 渲染 2 个 Deployment + 2 个 Service；两成员 peer 列表一致、instance-id 不同、nodeSelector 各自节点、relay/tcp 段按成员；8 负例全 fail（互斥/重复 id/端口不一致/通配/段重复/缺 node/缺 clusterAddr/缺 secret）；`helm lint` 0 failed；默认渲染仍逐字节一致 |

## 回滚

- M1：单 commit revert（三个文件：`values.yaml`、`templates/deployment.yaml`、`contrib/README.md`）。
- M2：`cluster.deployments` 为空时不生效，可单独 revert。

## 冷复核修复（2026-11-29）：自成员地址 + 可运行性 + 模板期校验

复核判定的阻塞项：二进制要求「`--cluster-peer` 中 id == `--cluster-instance-id` 的那条 addr **逐字等于**
`--cluster-listen`」（`src/cluster.rs:818`），而模板与 `contrib/k8s/multi-instance.yaml` 都写了
`--cluster-listen 0.0.0.0:34970` + 自成员 `a@NODE_A:34970` → **启动即被拒**（进程负例：
`--cluster-peer "a" names this instance but 127.0.0.1:34971 does not match --cluster-listen 0.0.0.0:34971`）。

| 项 | 改法 | 证据 |
| --- | --- | --- |
| **B1.1** 成员模式 | `_podspec.tpl` 成员分支 `--cluster-listen={{ $m.clusterAddr }}`（不再用全局 `cluster.listen`）| 渲染出 `--cluster-listen=127.0.0.1:34970` / `127.0.0.2:34970` |
| **B1.2** 单成员模式 | `deployment.yaml`：`cluster.instanceId` **必填**且必须出现在 `members`；`--cluster-listen` 由该成员地址推导；显式 `cluster.listen` 与推导值不同 → 模板期 fail | N10a/b/c 负例 + N10d 正例（渲染 `--cluster-listen=127.0.0.1:34970`）|
| **B1.3** values | `cluster.listen` 默认改为 `""`，标注「已弃用/仅作显式覆盖」；`instanceId` 标注必填 | `contrib/helm/values.yaml` |
| **B1.4** k8s 示例 | `--cluster-listen NODE_A:34970` / `NODE_B:34970`；`--relay-ports 49152-50999`（与 TCP 段不重叠）；`--auth-file` → `--auth-user/--auth-pass`（无 volumes 也能启动）；头部注明自成员地址语义与镜像 tag | `contrib/k8s/multi-instance.yaml` |
| **B2** 示例可运行 | README + values 注释补：`extraArgs` 里的 `--turn/--realm/--auth-*`、用了 `tcpRelayPorts` 必须给 `--turn-tcp-relay`、chart **不支持 volumes**（`--auth-file`/证书需自定义镜像）、默认镜像 tag `26.410.107` **不认 `--cluster-*`**（需 `.108+`/main）| `contrib/README.md`、`values.yaml` |
| **B3** check-docs | `CHANGELOG.md` 的 `不写 --cluster-* 时` → `不写 --cluster-listen 时`（不扩白名单）| `check-docs` rc=0（完整输出，未截断）|
| **N1** `listen` 必须是 IP 字面量 | `rstun.requireAddr`：IPv4 逐段 ≤255；IPv6 必须 `[addr]:port`；拒绝 `:3478`、`localhost`、`0.0.0.0`、`[::]`；接受 `10.0.0.11:3478` / `[::1]:3478` | N1a–N1e |
| **N2** TCP 段不重叠 | 解析 `lo-hi` 后**区间比较**：成员间两两不重叠 + 与本成员 `relayPorts` 不重叠（UDP 段之间允许重叠）| N2a/N2b |
| **N3** TLS/DTLS 端口一致 | 写了就要全组成员都写且端口相同；只写一部分 → fail | N3a/N3b |
| **N4** listen IP 互不相同 | `uniq` 后数量必须等于成员数 | N4 |
| **N5** id 长度 | `fullname-id ≤ 63`，`id` 上限按 prefix 动态算 | N5（60 字符 id 失败）|
| **N6** 与 rfc5780 互斥 | `cluster.deployments` 非空 + `rfc5780.enabled` → fail | N6 |
| **N7** Service | 尊重 `service.enabled`（false 不出 Service）；`externalTrafficPolicy` 用 values 渲染并校验为 `Local` | `service.enabled=false` → 0 Service；N7 |
| **N8** envFrom | `values.envFrom` + `_podspec.tpl` 渲染 `envFrom`；`env` 不再在无内容时输出空 `env:`；注释改为「用 envFrom 挂 Secret」| 渲染出 `envFrom: - secretRef` |
| **N10** instanceId | 见 B1.2 | N10a–N10d |
| **N12** hostNetwork | `cluster.deployments` 非空时要求 `hostNetwork: true` | N12 |

（任务文本只给出 N1–N8、N10、N12；N9/N11 未定义，未实现。）

决定性验收：用 `helm template` 渲染出的 args **真启动两个二进制**（a=`127.0.0.1`、b=`127.0.0.2`，
仅把 b 的 `--health-listen` 改为 `127.0.0.2:9100`）—— 两侧 `healthz=200`、进程存活，日志
`TURN multi-instance ownership enabled instance="a"/"b" listen=127.0.0.1:34970/127.0.0.2:34970`。

默认渲染与 HEAD（`1a31ba3`）**逐字节一致**（`diff` 无输出）；`helm lint` 默认与成员 fixture 均 0 failed。

## 复验修复（2026-11-29，A–G）：secret/envFrom 契约 + 模板边界

| 项 | 改法 | 证据 |
| --- | --- | --- |
| **A** secret/envFrom 契约 | `values.cluster` 增 `existingSecret` / `existingSecretKey`；`_podspec.tpl` 集群模式下 `existingSecret` → `valueFrom.secretKeyRef`（key 默认 `RSTUN_CLUSTER_SECRET`）且**不再渲染明文**，`secret` → 明文 env，两者都空 → fail（chart 比二进制更严：所有集群模式都强制），两者同给 → fail；`deployment.yaml` / `cluster-members.yaml` 同一套校验与文案 | 单成员/成员模式各 4 组：都空 fail、仅 secret 明文、仅 existingSecret `valueFrom`、同给 fail；渲染无明文 `value` |
| **A.4** README 示例 | 「能直接跑」版本用真实字面量（`change-me` / `turnuser`），集群密钥走 `cluster.existingSecret`（附 `kubectl create secret`）；生产版本用 `envFrom` + `RSTUN_AUTH_SECRET`/`RSTUN_AUTH_USER`/`RSTUN_AUTH_PASS`，args 里**去掉**同名 flag，并写明「`RSTUN_*` 只在同名 flag 缺席时生效」 | `check-docs` rc=0；无 `$(AUTH_SECRET)` 一类无来源变量 |
| **B** 地址/端口解析 | IPv4 段拒绝前导零（`010`）；IPv6 全零（`[0:0:0:0:0:0:0:0]`）按通配拒绝；新增 `rstun.dec`（去前导零再 `int`，避开 Helm `int` 的八进制语义），端口与 `lo-hi` 都走它；`maxIdLen < 1` 给出「前缀已占满 63 字符，请缩短 fullnameOverride」 | `010.0.0.11` / `[0:0:…:0]` fail；`049152-050999` 正确解析为 49152–50999（rc=0）；`050000-049000` 报区间错误；63 字符 `fullnameOverride` 给可读错误 |
| **C** 单成员成员表全量校验 | `rstun.validateMembers`：每条 `id@host:port` + 具体 IP + id 唯一；`deployment.yaml` 在取自己那条之前先跑 | `b@10.0.0.12`（缺端口）/`b@node-b:34970`/重复 `b`/`b@0.0.0.0`/`b@010.0.0.12` 全部 fail；正例 rc=0 |
| **D** `tcpRelayPorts` 可选 | spec 与 values 注释改为「可选；启用 `--turn-tcp-relay` 时才需要，且与 relay 段/其它成员不重叠（二进制兜底）」 | 未设置 `tcpRelayPorts` 的成员模式仍可渲染；设置时区间校验保留 |
| **E** `turn.md` 示例 | 补 `--relay-ports 49152-50999`；**另发现** 原示例重复给了 `--tls-cert/--tls-key`（DTLS 与 TLS 共用材料），clap 直接拒绝 → 删除第二份 | 整条命令（路径换成临时自签证书/用户文件）真启动：UDP 3478/5350/34970、TCP 5349/34970 监听，日志 `TURN multi-instance ownership enabled` + TLS/DTLS listener ready |
| **F** `clusterAddr` 唯一 | `uniq` 后数量必须等于成员数 | 两个成员同 `clusterAddr` → fail |
| **G** 互斥检查前置 | `deployment.yaml` 顶部（`replicaCount` 检查之前）先判 `cluster.deployments` 与 `cluster.enabled` 互斥 | 两者同给 → 直接报互斥，而不是 members 类错误 |

`RSTUN_AUTH_*` 机制核实：`ENV_FLAGS` 含 `auth_user` / `auth_pass` / `auth_secret` / `realm`，且 `RSTUN_*` 只在同名 flag 缺席时生效（`ops.rs:1130-1132`）；README 已按此写「生产版 args 不写 auth flag」。

真启动证据（沿用渲染 args）：
- 成员模式（`cluster.existingSecret`，进程环境 `RSTUN_CLUSTER_SECRET=test-cluster-secret` 模拟 `secretKeyRef`）：两实例 `healthz=200`、`ownership enabled`；
- 单成员模式（推导 `--cluster-listen=127.0.0.1:34970` + `valueFrom`）：`healthz=200`；
- env 生效反证：公网 peer 无 env → `needs --cluster-secret` 退出；`RSTUN_CLUSTER_SECRET=env-secret` → 启动并打印 ownership。

默认渲染与 HEAD 仍逐字节一致；`helm lint --strict`（默认 + 成员 fixture）0 failed；`check-docs` rc=0。

## 复验收口（第三轮）

- `existingSecret` / `existingSecretKey`：`valueFrom.secretKeyRef` 注入，`existingSecretKey` 空值回落
  `RSTUN_CLUSTER_SECRET`；与明文 `secret` 互斥（同给 fail），两者都空 → fail。
- 端口渲染统一走 `rstun.dec`（十进制）：`listen: 10.0.0.11:03478` 渲染出 `containerPort/targetPort: 3478`
  （此前 Helm `int` 按 base-0 解析成 `0`）；跨成员端口比较也按解析值（`03478` 与 `3478` 视为相同）。
- 文档措辞：`values.yaml` 明确「认证材料走 envFrom；集群密钥走 `cluster.existingSecret`，
  不要塞进 envFrom（env 优先于 envFrom）」。

已知未修（另开 follow-up，均非静默坏）：IPv6 字面量正则偏浅（`[1:2:3]` 能过模板，二进制启动拒绝）。
