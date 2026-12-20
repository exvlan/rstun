# 修正 lab 文档与补 Service alt 注释并扩展 check-docs

## Goal

完成第二轮盘点的 D1–D3：同步 TURN lab 实际 30 项与联邦项文档；为 `contrib/k8s/service.yaml`
补 RFC 5780 alt 端口注释；把 `docs/interop-matrix.md`、`docs/browser-acceptance.md`、
`docs/perf.md` 纳入 `check-docs.sh` 扫描范围并补齐非 rstun flag 白名单。

## Requirements

- **D1 lab 项数与联邦文档同步**
  - `docs/book/src/turn.md` 与 `script/lab/README.md` 中 `rstun-turn.sh` 验收项数从**28 项**更新为
    实际 **30 项**（`ALL_ITEMS` 当前 30 项）。
  - 补出 `rfc5780-federation` 与 `rfc5780-federation-ring` 项名/说明（`script/lab/README.md`
    项名列表、TURN 验收说明/命令、`docs/book/src/nat-discovery.md` 联邦章节的 lab 命令入口）。
  - 说明需准确：2 实例互指环与 3 实例环；`--only rfc5780-federation` /
    `--only rfc5780-federation-ring`；`script/lab/rstun-turn.sh --help` 现有文案可核对但不必改，
    除非有 stale。

- **D2 K8s Service alt 端口注释**
  - `contrib/k8s/service.yaml` 补注释掉的 `stun-alt-udp` 端口块（3479/UDP，port 3479、
    targetPort `stun-alt-udp`），与 `contrib/k8s/deployment.yaml` 注释的 `stun-alt-udp` 及
    `contrib/README.md:171-172` 的“deployment 与 Service 对应端口以注释给出”一致；不启用默认端口。

- **D3 扩展 check-docs 覆盖 `docs/*.md`**
  - `script/ci/check-docs.sh` 扫描范围增加：
    `docs/interop-matrix.md`、`docs/browser-acceptance.md`、`docs/perf.md`（用户可见 GitHub 文档，已从
    README/book 引用）；仍保持 `docs/book/src/**/*.md`、仓库根 `*.md`、`contrib/README.md`。
  - 为这三个文档中出现的非 rstun CLI flag 增加 `ALLOW_NON_RSTUN` 条目并写理由（至少包括：
    `--fuzz-seconds`、`--item`、`--list`、`--lt-cred-mech`、`--port`、`--concurrency`、
    `--duration`、`--mode`、`--no-build`、`--rate`、`--sources`；以实际扫描结果为准，不放宽 rstun
    定义的 flag 校验、不做通配）。
  - 修正扫描中新暴露的链接/锚点/flag 漂移（如确有），保持检查项注释与最终输出真实（扫描数更新）。
  - 同步 `.trellis/spec/backend/distribution.md` 的 `check-docs.sh` 扫描范围/测试要求、
    `CHANGELOG.md` `## Unreleased` 增加 D1–D3 条目；若 `README.md`/`contrib/README.md` 需提及
    `docs/*.md` 校验范围可小幅同步。

## Out of Scope

- 不修改 `src/**`、`contrib/helm/**`、`Cargo.toml`/`Cargo.lock` 版本、6 处版本钉死点取值。
- 不改 `script/lab/rstun-turn.sh` 行为（除非仅修正帮助文案 stale），不执行正式发布动作。

## Acceptance Criteria

- [ ] `docs/book/src/turn.md`、`script/lab/README.md` 不再写 28 项；30 项及
      `rfc5780-federation` / `rfc5780-federation-ring` 项名/命令准确一致。
- [ ] `contrib/k8s/service.yaml` 有注释态 `stun-alt-udp` 3479/UDP 端口块；YAML 仍可解析，
      `check-examples.sh` 通过（注释不改变解析结果）。
- [ ] `check-docs.sh` 扫描 22 个 markdown（含新增 3 个 `docs/*.md`）；这些文档中的
      flag/链接/锚点全部通过；非 rstun flag 白名单每条有理由。
- [ ] `bash script/ci/check-examples.sh`、`bash script/ci/check-version-pins.sh`、
      `HELM=/tmp/opencode/helm-v3.16.4/linux-amd64/helm bash script/ci/check-helm.sh` 通过。
- [ ] 冷上下文复核无 Blocking/Should-fix；提交推送后 CI/Docs 全绿；任务归档并推送归档 commit。
