# 支持 Helm chart RFC 5780 联邦（`--alt-peer` / `--alt-port`）

## Goal

`contrib/helm` 目前只支持单实例 `--alt-listen` 四 socket 形态，且 `cluster.deployments` 明确拒绝
`rfc5780.enabled`；二进制已完成集群跨实例联邦（`--alt-peer` / `--alt-port`，HELLO v4）后，Helm
用户仍无法通过 chart 启用该能力。本任务补齐 Helm chart 的集群 RFC 5780 联邦支持：渲染联邦参数、
在模板期校验联邦拓扑与端口/IP/secret 约束、暴露参与成员的 alt UDP 端口，并补正/负向测试与文档。

## Requirements

- **R1 Values 与模式**
  - `rfc5780.federation.enabled` 开关（默认 false）与 `rfc5780.enabled` 联动：联邦开启时要求
    `rfc5780.enabled=true`，且仅允许集群模式（`cluster.enabled` 或 `cluster.deployments` 之一，
    不能是独立单实例）。
  - `rfc5780.altPort` 在联邦模式下**必填、显式**（不回退 `listen+1`），数值 1–65535，所有参与成员共用。
  - `rfc5780.altListen` 与联邦互斥；单实例 `rfc5780.enabled + altListen` 既有行为不变。
  - 单成员集群模式（`cluster.enabled`，每个成员一份 release）：`rfc5780.federation.altPeer` 必填，
    值为本实例的联邦后继成员 id，必须存在于 `cluster.members`、不能等于 `cluster.instanceId`。
  - 多成员模式（`cluster.deployments`）：每个成员条目新增可选 `altPeer`；有 `altPeer` 的成员为联邦
    参与者，非参与者留空且不得被任何参与者指向；`rfc5780.federation.altPeer` 在该模式下必须为空。
- **R2 参数渲染**
  - 联邦参与者渲染 `--alt-peer=<id>` 与 `--alt-port=<规范化十进制端口>`，**不得**渲染 `--alt-listen`；
    非参与者不渲染 `--alt-peer`/`--alt-port`。
  - 集群联邦仍保留既有 `--cluster-listen` / `--cluster-peer` / `--cluster-instance-id` 与 secret
    env 注入契约；secret 仍只进 env，不进 args。
  - 参与者的 Pod `ports` 增加 `stun-alt-udp`（UDP，`containerPort = altPort`）；开启 Service 时为
    参与者 Service 增加 `stun-alt-udp`（`port/targetPort = altPort`）。非参与者不暴露 alt 端口。
- **R3 模板期校验（fail-fast）**
  - 通用：联邦开启但 `rfc5780.enabled=false`、不在集群模式、同时设置 `altListen`、缺/非法
    `altPort`、`altPort` 与参与者的 `listen` / `clusterAddr` / `tlsListen` / `dtlsListen` 端口冲突
    （以及 `service.enabled` 时与 `service.port` 冲突）均在模板期失败并给出明确关键字。
  - 单成员模式：缺 `federation.altPeer`、自指、目标不在 `cluster.members`、`listen.addresses` 不是
    唯一 concrete IPv4、本成员 `cluster.members` 地址主 IP 与 `listen` 主 IP 不一致，均失败。
  - 多成员模式：成员条目在联邦关闭时写了 `altPeer` 失败；联邦开启时至少 2 个参与者；参与者
    `listen` 必须是 concrete IPv4 且 `clusterAddr` 的 IP 必须与 `listen` 的 IP 一致；目标必须存在
    且是参与者、不能自指、不能重复指向同一目标（入度恰为 1）；环不完整/非置换失败。
  - 模板期不校验地址可达性与跨 release 的完整环（单成员模式由二进制启动握手校验）。
- **R4 兼容与文档**
  - 默认 values（`rfc5780.enabled=false`，无 cluster）渲染产物与改动前**逐字节一致**；既有
    `members.yaml` 非联邦集群渲染不回归。
  - 更新 `.trellis/spec/backend/distribution.md`、`contrib/README.md`、`contrib/helm/values.yaml`
    注释、`docs/book/src/nat-discovery.md`（Helm 联邦用法）与 `CHANGELOG.md` Unreleased。
  - `script/ci/check-helm.sh` 增加联邦正例断言与负例矩阵；新增 `contrib/helm/test/` 联邦 fixtures
    （多成员环 + 单成员集群模式）。

## Out of Scope

- 不修改 rstun 二进制协议/实现（联邦二进制能力已完成并归档）。
- 不改变 `rfc5780.enabled + altListen` 单实例形态、既有 cluster 非联邦形态、k8s/compose/systemd 清单。
- 不做版本 bump、tag、Release、镜像、crates.io、Pages、Homebrew tap 或 EXVlan 通知（发布仍暂缓，
  待本任务完成后再确认）。

## Acceptance Criteria

- [ ] `rfc5780.federation.enabled=true` + `cluster.deployments` 3 成员环 fixture 渲染成功：每个成员
      有正确的 `--alt-peer`/`--alt-port`、无 `--alt-listen`，Pod 与 Service 均有 `stun-alt-udp` 端口。
- [ ] `cluster.enabled` 单成员集群 fixture 渲染 `--alt-peer`/`--alt-port` 与 alt 端口，secret 不进 args。
- [ ] R3 列出的全部负例在 `helm template` 模板期非零退出且错误信息含预期关键字。
- [ ] 默认渲染与改动前逐字节一致；既有 `members.yaml`、`members-existing-secret.yaml`、
      `single-existing-secret.yaml` 断言保持通过。
- [ ] `bash script/ci/check-helm.sh` 通过（本地无 helm 时记录 SKIP；CI 的 helm job 必须绿）；
      `cargo fmt/clippy/test`、`bash script/ci/check-docs.sh --no-build` 无回归；CI 全绿。
- [ ] 文档/规范/CHANGELOG 与实现一致，无未登记 flag 或断链。
