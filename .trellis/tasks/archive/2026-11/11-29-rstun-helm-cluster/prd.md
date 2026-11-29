# helm 多副本：误配护栏（M1）+ chart 集群支持（M2）

## 背景

`contrib/helm` 是一个「一个 release = 一个 rstun 实例」的最小 chart。它的 `values.yaml` 暴露了
`replicaCount`，但 chart 完全不认 `--cluster-*`。把 `replicaCount` 改成 2 时：

- 两个 Pod 各自持有独立的 allocation 表；
- 同一个客户端被负载均衡到不同 Pod → `Refresh`/`Send` 等返回 `437` 或被静默丢弃；
- 没有报错、没有告警，**TURN 静默坏掉**。

多实例的正确形态已在 `11-28-rstun-turn-multi-instance` 交付（`--cluster-*`），
`contrib/k8s/multi-instance.yaml` 给了两实例示例，但 helm 用户没有任何护栏。

## Goal

**M1（本次必做）**：误配在**模板期**就失败，并把正确做法摆在 values 注释与 `contrib/README.md` 里。

**M2（本次评估后实现）**：让 chart 能从一个**显式成员列表**渲染 N 个实例（每个成员独立的
nodeSelector/IP/`instanceId`/TCP relay 段），而不是靠 `replicaCount` 复制。

## M1 需求

- R1.1 `replicaCount > 1` 且未启用 cluster → `helm template` 直接 `fail`，错误信息说明原因并指向
  `contrib/k8s/multi-instance.yaml` 与 `docs/book/src/turn.md`「多实例」。
- R1.2 `cluster.enabled=true` 且 `replicaCount != 1` → `fail`（一个 release 只代表一个成员）。
- R1.3 `cluster.enabled=true` 但 `cluster.members` 为空 → `fail`。
- R1.4 `cluster.listen` 是通配地址（`0.0.0.0` / `::`）且没有 `cluster.secret` → `fail`
  （与二进制启动校验一致，避免部署到线上才被拒）。
- R1.5 `cluster.enabled=true` 时正确渲染 `--cluster-listen` / `--cluster-peer`×N /
  `--cluster-instance-id` / `--tcp-relay-ports`，`cluster.secret` 以 `RSTUN_CLUSTER_SECRET` 环境变量注入。
- R1.6 `values.yaml` 增加带注释的 `cluster.*` 段；`contrib/README.md` 的 helm 段给出单实例与
  多成员两种用法，并说明回程源地址前提。

## M1 验收

- [ ] `helm template contrib/helm` 默认渲染成功（与改动前逐字节一致，除了新增的 values 注释）
- [ ] `--set replicaCount=2` → 失败，错误含「多副本会让每个 Pod 各自建 allocation」与文档链接
- [ ] `--set replicaCount=2 --set cluster.enabled=true` → 失败，提示「replicaCount 必须为 1」
- [ ] `cluster.enabled=true` 无 `members` → 失败
- [ ] `cluster.enabled=true` + `0.0.0.0` + 无 secret → 失败
- [ ] 完整集群参数 → 渲染出 4 类 cluster flag + `RSTUN_CLUSTER_SECRET`（不出现明文在 args 里）
- [ ] `script/ci/check-docs.sh --no-build` 绿

## M2 需求与边界

- R2.1 从 `cluster.deployments[]`（显式列表：`id` / `nodeSelector` / `listen` / `tlsListen` /
  `dtlsListen` / `relayPorts` / `tcpRelayPorts`）渲染 N 个 Deployment，每个 `replicaCount: 1`，
  `--cluster-peer` 由同一份列表推导（保证成员表完全一致）。
- R2.2 **不提供**「`replicaCount>1` 自动变多实例」的路径：C1（回程源地址必须稳定）要求每实例有
  独立外部 IP，Deployment 无法按副本分配 IP/节点。
- R2.3 默认（`cluster.deployments` 为空）渲染与 M1 完全一致。

## 非目标

- 不把 `--turn` / relay 端口规划做进 chart（仍用 `extraArgs` 或 M2 的成员字段）
- 不做 StatefulSet 自动发现（hostNetwork + 按序节点亲和无法在单个 StatefulSet 里表达）
- 不改二进制侧的任何校验

## 约束

- chart 保持**无第三方依赖**、`values.yaml` 保持可读；
- 不引入 helm 之外的校验工具；CI 是否加 `helm template` 冒烟单列后续（本任务先本地验证）。
