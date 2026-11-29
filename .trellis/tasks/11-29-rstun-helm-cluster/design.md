# 设计：helm 多副本护栏（M1）与成员列表渲染（M2）

## 1. M1：为什么在模板期 fail

| 位置 | 做法 | 理由 |
| --- | --- | --- |
| `templates/deployment.yaml` 顶部 | 4 条 `fail`（R1.1–R1.4） | 模板期失败会在 `helm install/template/lint` 全部暴露；放到运行期只能靠人发现「TURN 偶尔 437」 |
| args 段 | `cluster.enabled` 时追加 `--cluster-listen` / `--cluster-peer`×N / `--cluster-instance-id` / `--tcp-relay-ports` | 与 `docs/book/src/turn.md`「多实例」的 flag 用法逐字对应 |
| env 段 | `RSTUN_CLUSTER_SECRET`（来自 `cluster.secret`） | 密钥不进 `args`（`kubectl describe` 更醒目）；同时保留既有 `env` 映射 |
| `values.yaml` | 新增带注释的 `cluster.*` 段 | 让「不知道怎么配」的人在 values 里就能看到正确形态与前提 |

**为什么不改二进制**：`--cluster-*` 已经拒绝了「成员端口不一致 / 成员表不一致 / 通配无 secret」，
但二进制无从知道「这个 Pod 是 3 副本中的一个」。副本数与部署形态只有 chart 知道 → 护栏只能在 chart。

**为什么 `cluster.enabled=true` 要求 `replicaCount == 1`**：一个 release 的 N 个副本会渲染出**同一份**
`--cluster-instance-id` 与同一份成员表，等于让 N 个进程冒充同一个成员 —— 归属哈希会指向自己，
请求全部落到「自己」，其余 Pod 永远空转。这是比「没开 cluster」更隐蔽的坏法，必须一并拒绝。

## 2. M2：成员列表渲染（评估结论）

**结论**：可以做，但形态是「一个 release 渲染 N 个 Deployment」，**不是** `replicaCount>1`。

数据流：

```
values.cluster.deployments:
  - id: a, node: node-a, listen: 10.0.0.11:3478, relayPorts: 51000-51099, tcpRelayPorts: 51100-51199
  - id: b, node: node-b, listen: 10.0.0.12:3478, relayPorts: 51000-51099, tcpRelayPorts: 51200-51299
        │
        ├─ 每个成员一个 Deployment（replicaCount: 1，nodeSelector: kubernetes.io/hostname=<node>）
        ├─ --cluster-peer 由**同一份列表**推导（N 个成员的列表完全一致，天然满足 HELLO 摘要）
        └─ Service：每个成员一个（externalTrafficPolicy: Local）或用共享 VIP + DSR
```

**为什么不用 StatefulSet**：C1 要求每个实例有**独立的外部 IP**（或 DSR 共享 VIP），
而 hostNetwork 下的「按序号绑不同节点」无法在单个 StatefulSet 里表达；Deployment + 显式
`nodeSelector` 是唯一能同时满足「固定节点 / 固定 IP / 固定端口」的形态。这也正是
`contrib/k8s/multi-instance.yaml` 现在手工做的事 —— M2 只是把它模板化。

**M2 的护栏**（与 M1 同源）：

- `cluster.deployments` 与 `replicaCount` 互斥（同时出现 → fail）；
- 每个成员的 `tcpRelayPorts` 必须填且两两不重叠（模板期校验，相当于把二进制的启动校验前移）；
- 每个成员的 `listen` 必须是具体 IP（不允许 `0.0.0.0`），否则回程地址不确定；
- 成员 id 必须两两不同。

## 3. 兼容与回滚

- 默认渲染（不写 `cluster.*`）与改动前一致；`replicaCount: 1` 是唯一合法默认。
- M1 单 commit 可回滚；M2 是新增分支（`cluster.deployments` 非空才生效），默认路径零变化。

## 4. 风险

| R | 缓解 |
| --- | --- |
| 用户把 `cluster.secret` 明文提交到仓库 | values 注释写明「生产用 Secret 注入」；M2 可加 `cluster.secretName` |
| `helm lint` 对 `fail` 的呈现 | 四种负例都实测（error 文本含文档链接）|
| 成员表手工写错（少一个成员） | 二进制启动时用摘要拒绝；M2 从单一列表推导，结构上不可能不一致 |
| chart 无 CI 覆盖 | 本任务先本地验证；「CI 加 helm template 冒烟」单列后续任务（需装 helm） |
