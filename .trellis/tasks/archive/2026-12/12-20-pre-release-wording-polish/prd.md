# 第三轮发布前文档措辞与 lab/check-docs 小修

## Goal

完成第三轮盘点的 E1–E5：去除发布时点相关措辞、修正 `rstun-interop.sh` 项数与 `auth`
遗漏、更新跨工作区提案状态、补全 TURN lean SKIP 枚举、补强 `check-docs` 指标报错提示。

## Requirements

- **E2 去发布时点措辞（优先）**
  - 以下位置的「`26.410.111` 尚未发布 / 发布前 `:latest` 可能仍是不支持联邦的旧版」在正式发布
    后会立刻过期，改为发布前后都成立的表述（保留 `--alt-peer` 需要 `26.410.111+` 或 main 构建
    的门槛）：`contrib/README.md`、`docs/book/src/nat-discovery.md`、
    `contrib/docker/compose-federation.yaml` 注释、`.trellis/spec/backend/distribution.md`。
  - 不改版本钉死点、不改示例有效配置/参数/镜像 tag 取值。

- **E1 修正 lab interop 项数与 auth**
  - `script/lab/README.md` 表格中 `rstun-interop.sh` 的「8 个项」与 `--list` 不一致；按实际
    `--list` 校正为 9 个可选单项（7 个默认矩阵项 `probe`/`pion`/`webrtc-stun`/`coturn`/
    `stun-types`/`rfc5769`/`auth` + `fuzz`/`ci`；`all`/`full` 是组合入口）。
  - `script/lab/README.md` 单项列表补 `auth`；核对 `docs/interop-matrix.md` §1.1 用法示例与
    `script/lab/rstun-interop.sh` 头部 `all` 说明是否漏 `auth`，一并校正（仅文档/注释，
    不改脚本行为）。

- **E4 更新跨工作区提案状态**
  - `docs/issues/feat-turn-udp-cross-instance-return-path.md` 顶部状态行仍写「工作区改动，待
    rstun owner 复核提交」，与文末「已随 26.410.109 正式发布（post-release-verify 14/14）」矛盾；
    更新状态行为「已实现 · 已随 26.410.109 正式发布」，并引用提交 `3d12c0d` / `876e2fd`。
  - 保留文末历史复核与实施记录，不改写历史结论。

- **E3 补全 lean SKIP 项枚举**
  - `docs/book/src/turn.md` 与 `script/lab/README.md` 的 lean SKIP 枚举只写
    `tls/dtls/cert-reload/cert-poll`，实际 `multi-instance-tls`/`multi-instance-dtls` 在 lean
    下也 SKIP；补全枚举，并核对 `script/lab/rstun-turn.sh` 头部说明必要时同步（不改行为）。

- **E5 check-docs 指标报错提示**
  - `script/ci/check-docs.sh` 遇到未知 `rstun_*` 的失败信息补一句与非 rstun flag 类似的指引：
    若非指标标识符（CI job 名、JSON 字段等），加入 `ALLOW_NON_METRIC_IDENTIFIERS` 并写理由；
    不改校验逻辑、不放宽白名单。

- **规范与 CHANGELOG**
  - `.trellis/spec/backend/distribution.md` 同步 E2 措辞（若 E1/E3 涉及文档契约也同步）；
    `CHANGELOG.md` `## Unreleased` 增加本轮简短条目。

## Out of Scope

- 不修改 `src/**`、`contrib/helm/**` 模板与默认值、`Cargo.toml`/`Cargo.lock`、6 处版本钉死点取值。
- 不执行任何预检/预演/正式发布动作；不改 `script/lab/*.sh` 运行行为。

## Acceptance Criteria

- [ ] 仓库文档/注释/规范中不再有「26.410.111 尚未发布」「发布前 `:latest` 可能仍……」这类
      发布后即过期的表述（`--alt-peer` 的 `26.410.111+` 门槛仍保留）。
- [ ] `script/lab/README.md` 的 interop 项数/单项列表与 `--list` 一致（含 `auth`），
      `docs/interop-matrix.md`/脚本头部 `all` 描述同步；无行为改动。
- [ ] `docs/issues/feat-turn-udp-cross-instance-return-path.md` 顶部状态与文末发布事实一致。
- [ ] TURN 文档 lean SKIP 枚举包含 `multi-instance-tls`/`multi-instance-dtls`（及相关头部说明）。
- [ ] `check-docs.sh` 未知 `rstun_*` 报错包含 `ALLOW_NON_METRIC_IDENTIFIERS` 指引，验证原校验仍红。
- [ ] `bash script/ci/check-docs.sh --no-build`、`bash script/ci/check-examples.sh`、
      `bash script/ci/check-version-pins.sh`、`HELM=/tmp/opencode/helm-v3.16.4/linux-amd64/helm bash script/ci/check-helm.sh`、
      `git diff --check` 全绿；冷复核 0 Blocking/Should-fix；提交推送后 CI/Docs 全绿并归档。
