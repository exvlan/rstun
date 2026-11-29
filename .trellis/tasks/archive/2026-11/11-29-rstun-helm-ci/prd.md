# helm chart CI 冒烟 + IPv6 字面量收紧

## 背景

`contrib/helm` 现在有很重的**模板期校验**（`replicaCount>1`、实例 id、成员端口一致、TCP 段不重叠、
secret 互斥、通配地址、`hostNetwork`、`service.externalTrafficPolicy` 等），但：

- **没有任何 CI 覆盖**（CI 环境没装 helm，全靠本地手动跑）；
- 谁改模板都可能**静默**让这些护栏失效，直到用户部署时才炸。

另有一处已知缺口：`listen`/`clusterAddr` 的 IPv6 校验只做字符集（`^[0-9a-fA-F:]+$`），
`[1:2:3]`、`[::1::2]` 这类非法地址能过模板，要到二进制启动才被拒（可见，但不早）。

## Goal

1. 所有 helm 模板期校验在 CI 上**可回归**：正例渲染成功、关键负例必须失败。
2. IPv6 字面量在**模板期**就能判断合法/非法（分组数、每组 1-4 位十六进制、`::` 至多一次）。

## Requirements

- R1 CI 新增 helm 作业：`helm lint --strict` + 默认渲染 + 成员模式渲染 + `existingSecret` 渲染。
- R2 CI 断言关键不变量（grep/AWK 即可）：成员模式 2 Deployment + 2 Service；两成员 `--cluster-peer`
  列表完全相同；`--cluster-listen` 各自等于自己的 `clusterAddr`；**明文 secret 不出现在 args**；
  `existingSecret` 渲染成 `valueFrom.secretKeyRef` 且无明文。
- R3 CI 断言负例**必须失败**（至少）：`replicaCount=2`、成员端口不一致、`tcpRelayPorts` 区间重叠、
  通配 `listen`、`secret` 与 `existingSecret` 同给、缺 `instanceId`。
- R4 IPv6 校验：`[::1]`、`[2001:db8::1]`、`[2001:db8:0:0:0:0:0:1]` 通过；
  `[1:2:3]`、`[::1::2]`、`[12345::1]`、`[:::]` 拒绝。
- R5 默认渲染与改动前**逐字节一致**（单实例路径零变化）。
- R6 不引入 chart 依赖；不改变已发布行为；helm 版本在 CI 里钉死（同时验证 v3 兼容性）。

## 非目标

- 不做 kubeconform/kubeval 的 schema 校验（需要额外工具链，另议）
- 不改任何 Rust 代码

## 验收

- [ ] `helm lint --strict contrib/helm` 与三种 values 均 0 failed（本地 + CI）
- [ ] 负例在本地与 CI 都失败（贴每条 `Error:` 首行）
- [ ] IPv6 四正四负
- [ ] 默认渲染 diff 为空
- [ ] CI 的 helm job 在 PR/推送时运行且耗时 < 2 分钟
