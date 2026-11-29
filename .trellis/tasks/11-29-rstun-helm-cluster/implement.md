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
| M2 | 未开始 | 设计已定（成员列表渲染，不做 replicaCount 自动扩展）|

## 回滚

- M1：单 commit revert（三个文件：`values.yaml`、`templates/deployment.yaml`、`contrib/README.md`）。
- M2：`cluster.deployments` 为空时不生效，可单独 revert。
