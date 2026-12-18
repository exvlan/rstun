# 发布证据：26.410.109（多实例明文 UDP TURN 入口回推）

| 项 | 值 |
| --- | --- |
| 版本 | `26.410.109`（正式版，`prerelease=false`）|
| Release | `rstun-v26.410.109`，17 资产（13 核心 + `SHA256SUMS` + 3 bundle）|
| 镜像 | `ghcr.io/exvlan/rstun@sha256:f16690d7d7dec28efa7025172a1981fcf18024bf90aba78e82a4836bbcdeeb6f`（`26.410.109` / `latest` 同 digest）|
| crates.io | `26.410.109`（`yanked=false`）|
| Homebrew tap | `version "26.410.109"`（sync run 50254465986 success）|
| `/releases/latest` | `rstun-v26.410.109` |
| release-prep | run 50253378506（dry_run=true success）、50253498115（dry_run=false success）；commit `8b90bb2` |
| release.yml | run 50253560148 success（含签名/镜像/crates.io）|
| post-release-verify | run 50254540365：**14/14 steps success**（require_tap=true, require_signature=true）|
| 特性 commit | `3d12c0d` feat(turn): 多实例明文 UDP TURN 经入口回推（PUSH_CLIENT_UDP，HELLO v3）|

## 升级注意（集群）

`HELLO_VERSION` 2 → 3 与内部 payload 变化使 `26.410.109` 与 `.108` 及更早实例**不能混跑**：
混版本在 HELLO 握手即被拒绝。集群升级需**全组成员同时切换/重启**（静态成员表、排空重建），
没有滚动升级；不写 `--cluster-*` 的单实例路径逐字节不变，可正常按 digest 重建。

## EXVlan 生产切换回执（2026-12-18 16:20 CST）

生产已完成 `.108 → .109` 三实例一次性切换（EXVlan 回执，collab thread `t_mxsja7yj_7awl`）：

- **切换**：仅更新 `deploy.yaml` / `compose.deploy.yaml` 各 3 处 digest 为
  `sha256:f16690d7d7dec28efa7025172a1981fcf18024bf90aba78e82a4836bbcdeeb6f`
  （deploy 仓 sync 自动提交 `dfe9288e`）；一次 `podman play kube --replace` exvlan Pod（不滚动）；
  三实例 stun-a/b/c `StartedAt` 16:20:37/38、`Restart=0`；`std-x` Pod Created 未变；
  备份 `/root/deploy/backup/rstun-109-20261218-162015-rstun-109/`（回滚 = 三处 digest 同时回
  `sha256:8d9cd579…` 并整体 replace，参数/DNS/watchdog/cert-watch 不变）。
- **切换后检查**：healthz 6/4/4；`rstun_build_info=26.410.109+8b90bb`；三实例日志
  `TURN multi-instance ownership enabled`、成员表一致、无 HELLO/配置错误；三处 `/metrics` 正常；
  cert-watch 三目标 SIGHUP 热载 `reload_total{ok}=1/failed=0` 且容器未重启。
- **回归**：三 EIP STUN UDP/TCP `0x0111`；IPv6 TCP 4/4（UDP 偶发 timeout 与旧基线一致）；
  TLS1.3/DTLS1.2 三 EIP:5349 Verify OK；`turnutils_uclient -y` 三 EIP 均 40/40 0% loss
  （`.211.50` 首轮 38/40 瞬时，重测两轮 40/40；allocations 分布 9101=3 / 9102=5，owner≠entry
  跨入口回程修复生效）；`-S -y` 95–100%；watchdog 21/21、expected-containers 21/21、
  manifest sync 21/21；staging 与窗口标记已清理、deploy 仓干净。
- **回滚预案**：保留未执行（三实例同时切回 `.108` digest，HELLO v2↔v3 互斥）。
- **EXVlan 侧证据**：`exvlan` 仓 `docs/rules/workflow/upstream-debt.md` P-014
  （commit `df237b08`）与 `.trellis/tasks/archive/2026-12/12-18-rstun-109-prod-cutover/research/acceptance-2026-12-18.md`。
