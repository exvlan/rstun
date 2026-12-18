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
