# 跟进消息：rstun `26.410.108` 正式版已发布（给 EXVlan）

> 出具时间：2026-12-18 ｜ 上游仓库：`exvlan/rstun`

可直接转发：

---

Hi，rstun `26.410.108` 正式版已发布（此前给你们的 `26.410.108-dev.0` 是预发布，正式版另外包含
依赖与 CI 修复，集群路径行为一致）。要点如下：

- **Release**：https://github.com/exvlan/rstun/releases/tag/rstun-v26.410.108
  （17 个资产，含 `SHA256SUMS` 与 cosign keyless 签名 bundle）
- **镜像**：`ghcr.io/exvlan/rstun@sha256:8d9cd5797400c7a722e3d9ce9c429f006a2c9f5d49efc0e508192dd691f33ddf`
  （`26.410.108` / `latest` 均已同步；生产请钉 digest）
- **升级说明（`.105 → .108`，含切换/验证/回滚步骤）**：
  https://github.com/exvlan/rstun/blob/main/.trellis/tasks/archive/2026-12/11-19-rstun-maintenance/research/upgrade-note-26.410.105-to-108.md
- **默认行为零变化**：不写 `--cluster-*` 时与 `26.410.107` 逐字节一致；`contrib/helm` 在
  `replicaCount > 1` 时会模板期 fail，避免误配成多副本。

想和你们确认两件事：

1. **生产切换窗口**：`.105 → .108` 随时可配合，需要你们定一个维护窗口（`Recreate` + hostNetwork
   会有短暂断流）。
2. **是否启用多实例 / RFC 6062**：默认建议都先不启。若有多实例需求，请先答一下之前 brief 里的
   5 个问题（客户端怎么解析 TURN 地址 / LB 形态 / 能否多 IP 同端口且回程源地址稳定 /
   是否真需要多实例 / 是否需要 RFC 6062）；关键前提是回程源地址稳定（独立 IP / DSR / NAT 型 LB）。

如果 dev 试用中已经发现任何问题，也请把现象、配置和 `/metrics` 发我们，我们按版本对比排查。

---
