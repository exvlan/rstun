# 验证证据：第三轮发布前文档措辞与 lab/check-docs 小修

日期：2026-12-20

## 本地关键命令（主会话与冷复核分别重跑）

```text
$ bash script/ci/check-docs.sh --no-build
check-docs: 扫描 22 个 markdown（含 contrib/README.md）、2 个 help 片段、52 个 flag、20 个指标
✓ 文档与实现一致（help 片段 / 参数名 / 指标名 / 链接）

$ bash script/ci/check-examples.sh
✓ check-examples: 279 条断言全部通过（contrib/k8s/*.yaml 4 个文件 + docker compose config）

$ bash script/ci/check-version-pins.sh
check-version-pins: 6 处钉死点全部 = 26.410.110

$ HELM=/tmp/opencode/helm-v3.16.4/linux-amd64/helm bash script/ci/check-helm.sh
✓ check-helm: 188 assertions（lint 6 组 + 正例不变量 + 联邦正/负例矩阵 + IPv6 四正六负）

$ bash -n script/lab/rstun-interop.sh script/lab/rstun-turn.sh script/ci/check-docs.sh
bash -n OK

$ git diff --check
（无输出，exit 0）
```

## E2 去发布时点措辞

- 更新位置：`contrib/README.md`（三处）、`docs/book/src/nat-discovery.md`、
  `contrib/docker/compose-federation.yaml` 注释、`contrib/k8s/multi-instance-federation.yaml` 注释、
  `.trellis/spec/backend/distribution.md`、`CHANGELOG.md` Unreleased 旧条目。
- 保留 `--alt-peer` 需要 `26.410.111+` 或 main 构建的门槛与 `RSTUN_IMAGE=...:26.410.111` 示例值；
  改为「若所用 `:latest` 尚未包含联邦特性，请 pin 固定 tag 或 build main」等发布前后都成立的表述。
- 冷复核全仓 grep（排除归档/生成物）无残留「尚未发布 / 发布前 `:latest` / until that release is published」。
- PyYAML HEAD vs 工作区语义对比：两个联邦示例 YAML 均 `True`（仅注释改动）。

## E1 interop 项数与 auth

- `script/lab/rstun-interop.sh` `ALL_ITEMS` 7 项（含 `auth`）+ `fuzz`/`ci` = 9 个可选单项；
  `script/lab/README.md` 表格改为 9 个可选单项，单项列表补 `auth` 并注明目前需 `--item auth`。
- `docs/interop-matrix.md` §1.1 用法示例补 `--item auth` / `full`，§12 单项复现块补 `--item auth`；
  `script/lab/rstun-interop.sh` 头部 `all` 注释补 `+ auth`，`usage()` `sed` 范围 2–40 覆盖完整头部。
- 实测 `bash script/lab/rstun-interop.sh --item auth --no-build` 通过（冷复核）；
  `--list` 输出 9 个单项与 README 一致；未改脚本运行行为。

## E3 TURN lean SKIP 枚举

- `docs/book/src/turn.md`、`script/lab/README.md`、`script/lab/rstun-turn.sh` 头部注释与
  `.trellis/spec/backend/turn.md` item 10 均补 `multi-instance-tls`/`multi-instance-dtls`，
  `--only` 自动 full 构建枚举同步；冷复核对照 `needs_secure_build()` 与各 `run_*` 的
  `HAVE_SECURE != true` skip 分支确认一致。脚本 diff 仅注释行。

## E4 提案状态

- `docs/issues/feat-turn-udp-cross-instance-return-path.md` 顶部状态改为
  「已实现 · 已随 26.410.109 正式发布（2026-12-18 合入：`3d12c0d` / `876e2fd`；post-release-verify 14/14）」；
  冷复核核对 tag `rstun-v26.410.109` 与 `research/release-26.410.109.md` 证据一致，历史记录未动。

## E5 check-docs 指标报错提示与反证

- `script/ci/check-docs.sh` 未知 `rstun_*` 报错追加 `ALLOW_NON_METRIC_IDENTIFIERS` 指引；
  校验逻辑与白名单未改。
- 冷复核临时副本注入 `rstun_bogus_metric`：exit 1 且输出包含新指引；
  未放行白名单外标识符（前轮已证 `rstun_matrix_total` 等仍红）。

## 冷上下文复核（trellis-check）

- 第一轮：1 Blocking / 2 Should-fix / 1 Nit（`contrib/k8s/multi-instance-federation.yaml` 注释、
  `CHANGELOG.md` Unreleased 旧条目、`.trellis/spec/backend/turn.md` 旧枚举、README `auth` 用法提示）。
- 第二轮复验：**0 Blocking / 0 Should-fix / 无剩余 Nit**，四项修复与验收命令全部复验通过。

## 改动范围

- 修改 14 个文件：`.trellis/spec/backend/{distribution,turn}.md`、`CHANGELOG.md`、
  `contrib/README.md`、`contrib/docker/compose-federation.yaml`、
  `contrib/k8s/multi-instance-federation.yaml`、`docs/book/src/{nat-discovery,turn}.md`、
  `docs/interop-matrix.md`、`docs/issues/feat-turn-udp-cross-instance-return-path.md`、
  `script/ci/check-docs.sh`、`script/lab/{README.md,rstun-interop.sh,rstun-turn.sh}`。
- 未改 `src/**`、`contrib/helm/**`、`Cargo.toml`/`Cargo.lock`、6 处版本钉死点取值、`.github/**`；
  未执行预检/预演/正式发布动作。

## 远端 CI（提交 `f5df811`）

- CI run `50572116147`（https://github.com/exvlan/rstun/actions/runs/50572116147）：success；
  `docs`、`contrib examples`、`helm chart`、`version pins`、`test` 矩阵、`packaging`、`deny` 等全部 success。
- Docs run `50572116190`（https://github.com/exvlan/rstun/actions/runs/50572116190）：success。
