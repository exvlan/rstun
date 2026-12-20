# 执行计划：第三轮发布前文档措辞与 lab/check-docs 小修

## 1. 变更清单

1. **E2 去发布时点措辞**
   - `contrib/README.md`：三处（「镜像门槛」、Compose `RSTUN_IMAGE` 提示、K8s 提示）改为
     「若 `:latest` 尚未包含联邦特性，请用 `26.410.111+` 固定 tag 或 main 构建镜像」等不依赖
     发布时点的表述；保留 `26.410.111+` 与 `RSTUN_IMAGE=...:26.410.111` 示例值。
   - `docs/book/src/nat-discovery.md`：镜像门槛 bullet 同步。
   - `contrib/docker/compose-federation.yaml`：头部镜像门槛注释同步（不改有效 YAML）。
   - `.trellis/spec/backend/distribution.md`：示例契约中的「（发布前 `:latest` 可能仍是旧版）」
     改为发布后仍成立的口径。
2. **E1**
   - `script/lab/README.md`：表格行改「9 个可选单项（7 个默认矩阵项 + `fuzz`/`ci`）」；
     单项列表补 `auth`。
   - `docs/interop-matrix.md` §1.1 用法示例补 `auth`、`full`（已有 `all` 注明含 auth）。
   - `script/lab/rstun-interop.sh` 头部注释 `all` 补 `+ auth`（仅注释；`usage()` 会打印，保持
     与 `--list` 一致）。
3. **E4**
   - `docs/issues/feat-turn-udp-cross-instance-return-path.md` 顶部状态行改为
     「已实现 · 已随 26.410.109 正式发布（2026-12-18 合入：`3d12c0d` / `876e2fd`；
     post-release-verify 14/14）」，其余历史内容不动。
4. **E3**
   - `docs/book/src/turn.md` lean SKIP 枚举补 `multi-instance-tls`/`multi-instance-dtls`。
   - `script/lab/README.md` 两处 lean SKIP 说明同步。
   - 核对 `script/lab/rstun-turn.sh` 头部注释；若写死枚举则同步（不改逻辑）。
5. **E5**
   - `script/ci/check-docs.sh` 未知 `rstun_*` 报错追加 `ALLOW_NON_METRIC_IDENTIFIERS` 指引。
6. **规范/CHANGELOG**
   - `.trellis/spec/backend/distribution.md` 如涉及 lab/check-docs 条款同步。
   - `CHANGELOG.md` `## Unreleased` 顶部增加本轮条目。

## 2. 验证命令

```bash
cd /data/project/rstun
bash script/ci/check-docs.sh --no-build
bash script/ci/check-examples.sh
bash script/ci/check-version-pins.sh
HELM=/tmp/opencode/helm-v3.16.4/linux-amd64/helm bash script/ci/check-helm.sh
bash -n script/lab/rstun-interop.sh script/lab/rstun-turn.sh script/ci/check-docs.sh
git diff --check
```

反证：
- 临时副本里在 docs 中加 `rstun_bogus_metric`，确认 `check-docs.sh` exit 1 且报错含
  `ALLOW_NON_METRIC_IDENTIFIERS` 指引；不加白名单仍不能通过。
- PyYAML 解析 `contrib/docker/compose-federation.yaml`，确认注释改动不改变有效配置；
  `docker compose -f contrib/docker/compose-federation.yaml config --format json` 可解析。
- `bash script/lab/rstun-interop.sh --list` 项数与 README 表格/单项列表一致（9 个单项）。

## 3. 风险与回滚

- 仅文档/注释/单行报错提示；风险低。
- 若 check-docs 扫描暴露意外链接/flag 问题，按真实目标修正，不删内容、不放宽校验。
- 按显式文件清单回退，禁 `git restore .`/`reset --hard`。
