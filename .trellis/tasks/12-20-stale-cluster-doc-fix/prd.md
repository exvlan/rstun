# 第八轮：修正多实例/RFC 6062 说明与 Cargo 注释旧事实

## Goal

把仍停留在「没有集群能力」时期的用户/安全文档，以及 `Cargo.toml` 中的旧体积/依赖注释，
同步到当前实现与上一轮实测数字，避免发布前读者按过期描述判断多实例、RFC 6062 与构建大小。

## Requirements

- **多实例说明同步到 `--cluster-listen` 现状**：
  - `SECURITY.md`「已知不算漏洞」的多实例条目：不再只说「靠 LB 源地址亲和」；写明默认单进程
    allocation 独立，启用 `--cluster-listen` 后按静态成员表 + 一致性哈希定归属并跨实例转发，
    allocation 仍在归属实例内存（不复制/不持久化）；`--auth-secret`/`--rest-secret` 可共享
    （nonce 与 REST 凭据无状态）。
  - `docs/book/src/protocol.md`「未实现（有意）」的多实例条目：同样区分「未启用集群」与
    「启用 `--cluster-listen`」两种情况，并链接 `turn.md` 多实例章节。
  - `docs/book/src/turn.md` 部署注意的多实例条目：补 `--cluster-listen` 的归属/转发语义，
    并保留「未启用集群时靠 LB 一致性哈希/源地址亲和」与 REST 无状态的说明。
- **`protocol.md` 的 RFC 6062 不再列在「未实现（有意）」下**：
  - 把 RFC 6062 双向（`--turn-tcp-relay`，默认关）写进「TURN 侧能做的都已经做了」的已实现清单；
  - 删除「未实现」列表里的 RFC 6062 条目，保留 `turn.md` 的详细契约链接。
- **`Cargo.toml` 注释同步（只改注释，不改版本/依赖/feature/lock）**：
  - 文件头两种构建注释：未 strip 体积由 `~3.5 MB` / `~8.0 MB` 更新为实测 `4.66 MB` /
    `9.13 MB`（注明未 strip）；
  - 鉴权注释的直接依赖说明由「从 5 个变成 9 个」补全为 5 → 9 再加 unix `libc` 共 10
    （Windows 9），与同文件上方及 README 依赖面一致；
  - 依赖树行数注释由 `89 行` 更新为当前实测 `87 行`；
  - `Cargo.toml` 的 `version = "26.410.110"` 与 `Cargo.lock` 必须保持不变。

## Out of Scope

- 不改 `src/**`、`contrib/helm/**`、`Dockerfile`、workflow、脚本逻辑、issue 模板。
- 不改 `docs/perf.md` 的 `.104` 历史测量快照；不改 `CHANGELOG.md` 历史条目。
- 不改 `Cargo.lock`，不改 `Cargo.toml` 的版本、依赖、feature、元数据字段。
- 不执行正式发布（tag/Release/镜像/crate）。

## Acceptance Criteria

- [ ] `SECURITY.md`、`docs/book/src/protocol.md`、`docs/book/src/turn.md` 不再有
  「多实例只靠 LB 源地址亲和 / allocation 不共享即止步」的过期表述；三处都覆盖
  `--cluster-listen` 与非集群两种形态。
- [ ] `protocol.md` 的「未实现（有意）」列表不含 RFC 6062；已实现清单/正文仍能指到
  `turn.md` 的双向 RFC 6062 契约。
- [ ] `Cargo.toml` 注释中不再出现 `~3.5 MB`、`~8.0 MB`、`89 行`、裸「从 5 个变成 9 个」；
  `Cargo.toml` 版本仍为 `26.410.110`，`Cargo.lock` 无 diff。
- [ ] 旧值/旧说法扫描（上述文件与活文档）清零（历史快照/CHANGELOG 除外）；
  `git diff` 只触及 `Cargo.toml` 注释与三份文档/任务文件。
- [ ] `check-docs --no-build`、`check-workflows`、`check-examples`、`check-version-pins`、
  `git diff --check`、YAML/TOML 解析全绿；提交推送后 CI/Docs/归档 CI 全绿。
