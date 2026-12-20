# 第四轮 lab README 门禁与 lab 脚本 help/auth 修正

## Goal

完成第四轮盘点的 F1–F4：将 `script/lab/README.md` 纳入 `check-docs.sh` 扫描范围；
`rstun-interop.sh` 支持裸 `auth`；统一 lab 脚本 `--help`/`--list` 自述与实际输出；
合并 `docs/book/src/turn.md` 中重复的端口约束句。

## Requirements

- **F2 check-docs 纳入 lab README（优先）**
  - `script/ci/check-docs.sh` 扫描范围加入 `script/lab/README.md`（文件缺失时显式 fail，
    与 `contrib/README.md` / `docs/*.md` 一致）；扫描 markdown 总数 22 → **23**。
  - `script/lab/README.md` 中的 `--cluster-*` 改为具体 flag（如 `--cluster-listen` /
    `--cluster-peer`），不保留通配写法。
  - 为 lab 文档中出现的非 rstun flag 补 `ALLOW_NON_RSTUN` 条目并逐条写理由（无通配；
    以实际扫描为准，至少覆盖 `--json`、`--keep`、`--mtu`、`--out`、`--peer-down`、
    `--profile`、`--server-arg`、`--server-b`、`--server-c`、`--sticky`）。
  - 同步 `.trellis/spec/backend/distribution.md`（扫描范围、23 个 markdown、反证说明）、
    `README.md` 的校验范围说明、`CHANGELOG.md` `## Unreleased` 条目。

- **F1 interop 支持裸 auth**
  - `script/lab/rstun-interop.sh` 顶层参数解析支持裸 `auth`（与其它单项一致，仍分发到
    `item_auth`）；`--item auth` 保持可用。
  - `script/lab/README.md` 去掉「`auth`（目前需用 `--item auth` 指定）」的临时限制说明；
    相关用法示例可统一为裸 `auth`（保留 `--item` 用法说明即可）。
  - 未知项仍 exit 2；不改变任何子项行为。

- **F4 lab 脚本 help/list 一致性**
  - `script/lab/rstun-abuse.sh` 的 `--help` 当前会泄漏 `set -uo pipefail`；与
    `rstun-interop.sh` / `rstun-load.sh` / `rstun-chaos.sh` 的硬编码 `sed` 行范围一起改为
    与 `rstun-turn.sh` 相同的动态 awk 头部注释读取（只输出 `set` 之前 `#` 注释块）。
  - `script/lab/rstun-chaos.sh` 头部 `--list` 说明写「列用例名 + 说明」但实际只输出用例名；
    统一注释或输出（建议注释改为「列用例名（`--help` 看说明）」并保持输出仅名字）。
  - 不改脚本运行逻辑/退出码。

- **F3 TURN 文档重复句**
  - `docs/book/src/turn.md:191` 合并重复的「成员必须服务**同一组端口**」表述，保留
    `--cluster-peer` 完全一致、`--listen`/`--turn-tls-listen`/`--turn-dtls-listen` 逐端口一致、
    `IP/netns` 区分与拒绝启动等全部约束语义。

## Out of Scope

- 不修改 `src/**`、`contrib/helm/**`、`Cargo.toml`/`Cargo.lock`、6 处版本钉死点取值、`.github/**`。
- 不执行预检/预演/正式发布动作；不放宽 `check-docs` 对 rstun 自身 flag/指标/链接的校验。

## Acceptance Criteria

- [ ] `check-docs.sh` 扫描 23 个 markdown（含 `script/lab/README.md`），正例全绿；
      临时副本在该文件改坏 flag/链接 → exit 1 并定位；缺失该文件 → 显式失败。
- [ ] `script/lab/README.md` 无 `--cluster-*` 通配；新增白名单条目均有真实出处与理由、无通配，
      且不覆盖 rstun 已定义 flag 的校验。
- [ ] `bash script/lab/rstun-interop.sh auth --no-build` 与 `--item auth` 均通过；
      未知单项仍 exit 2；README 不再写 `auth` 需 `--item` 的限制。
- [ ] 四个 lab 脚本 `--help` 不再泄漏 `set -uo pipefail`、输出完整头部；`--list` 说明/输出一致；
      `bash -n` 通过。
- [ ] `docs/book/src/turn.md` 不再重复同一端口句，语义完整。
- [ ] `check-docs.sh --no-build`、`check-examples.sh`、`check-version-pins.sh`、`check-helm.sh`、
      `git diff --check` 全绿；冷复核 0 Blocking/Should-fix；提交推送后 CI/Docs 全绿并归档。
