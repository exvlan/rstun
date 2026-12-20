# 修正 Release 说明开场白的过期 STUN/RFC 5780 描述

## Goal

修正 `.github/workflows/release.yml` 的 Render release notes 开场白，使下一次 Release 说明与当前
STUN/TURN 能力及 `--alt-listen` / 集群 `--alt-peer` 联邦事实一致。

## Requirements

- 修改 `.github/workflows/release.yml:603` 的 Release notes 开场白：
  - 不再写「独立 STUN 服务器」；改为当前定位（独立 STUN/TURN 服务器，可选 RFC 5780 / RFC 8656
    中继；或不逐一枚举，但必须含 STUN/TURN 与 RFC 5389 Binding）。
  - RFC 5780 不再写成「需 `--alt-listen`」；改为支持单实例 `--alt-listen` 或集群
    `--alt-peer` 联邦（`--alt-port` 显式）。
- 只改这句用户可见文案；不改发布流程逻辑、不改已发布的 tag/Release 资产。
- 同步清理 `/tmp/opencode/rstun-turn`、`/tmp/opencode/rstun-lean-lto`、
  `/tmp/opencode/rstun-full-lto`（用户已确认；先确认均非软链、显式路径删除，不影响仓库/生产）。

## Out of Scope

- 不改 `src/**`、`contrib/**`、`Cargo.toml`/`Cargo.lock`、版本钉死点、其他 workflow 逻辑。
- 不修改已发布的 `rstun-v26.410.111` Release notes 或资产。
- 不执行新版本发布。

## Acceptance Criteria

- [ ] `.github/workflows/release.yml` 的 Render release notes 不再含「独立 STUN 服务器」与
  「RFC 5780 需 `--alt-listen`」的过期表述；新文案准确覆盖 STUN/TURN 与 `--alt-listen`/`--alt-peer`。
- [ ] `bash script/ci/check-workflows.sh`、`bash script/ci/check-docs.sh --no-build`、
  `bash script/ci/check-examples.sh`、`bash script/ci/check-version-pins.sh`、`git diff --check`、
  YAML 解析全绿；提交推送后 CI 成功并归档任务（Docs 按 paths 契约评估）。
- [ ] 三处 `/tmp/opencode` 临时文件/目录删除后不存在，仓库与生产未受影响。
