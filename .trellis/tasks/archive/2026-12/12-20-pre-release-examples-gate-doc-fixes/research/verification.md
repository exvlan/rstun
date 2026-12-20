# 验证证据：发布前收尾：示例校验门禁与文档/K8s 示例修正

日期：2026-12-20

## 本地关键命令（主会话/实现子代理/冷复核复核）

```text
$ bash script/ci/check-examples.sh
✓ check-examples: 279 条断言全部通过（contrib/k8s/*.yaml 4 个文件 + docker compose config）

$ bash script/ci/check-docs.sh --no-build
check-docs: 扫描 19 个 markdown（含 contrib/README.md）、2 个 help 片段、52 个 flag、20 个指标
✓ 文档与实现一致（help 片段 / 参数名 / 指标名 / 链接）

$ bash script/ci/check-version-pins.sh
check-version-pins: 6 处钉死点全部 = 26.410.110

$ HELM=/tmp/opencode/helm-v3.16.4/linux-amd64/helm bash script/ci/check-helm.sh
✓ check-helm: 188 assertions（lint 6 组 + 正例不变量 + 联邦正/负例矩阵 + IPv6 四正六负）

$ PyYAML 解析 ci.yml / release-preflight.yml + 全 uses: 40 位 SHA 检查
workflow yaml + action SHA ok
```

## `check-examples.sh` 反证（临时副本，不保留坏文件）

- 删 `strategy: Recreate` → exit 1，`FAIL ... hostNetwork Deployment 必须 strategy.type == Recreate`
- 改 `--alt-peer`（`b` → `a`）→ exit 1，`FAIL ... --alt-peer 应为 b（实际 'a'）`
- 重复 Deployment 名 → exit 1，`FAIL ... 资源 Deployment/rstun-a 重复定义`
- selector 重叠 → exit 1，`FAIL ... selector.matchLabels 重叠`
- compose command 注入明文 `--auth-secret=change-me` → exit 1，4 条 FAIL（含 command 不得出现 `--auth-secret`）
- 破坏 `RSTUN_CLUSTER_SECRET` 插值 → exit 1，`FAIL ... RSTUN_CLUSTER_SECRET 插值未生效`
- YAML 文档缺 `kind` → exit 1，`FAIL ... 缺少 apiVersion/kind/metadata.name`
- 缺 `python3` / PyYAML / `docker` → exit 2（明确安装/检查提示，不静默 SKIP）
- `check-docs` 临时副本改 `contrib/README.md` 的 flag 或链接 → exit 1，定位到对应 flag/链接

## 冷上下文复核（trellis-check）

- 第一轮结论：无 Blocking / 无 Should-fix；仅 Nit：
  1. `--format` 白名单理由未提 `docker compose config --format json`（已补）；
  2. `contrib/README.md` 缺失时曾静默跳过（已改为显式 fail 并输出实际缺失提示）；
  3. 流程提示：补写本文件。
- 复核独立重跑 `check-examples.sh`（279 条断言）、`check-docs.sh --no-build`、
  `check-version-pins.sh`、`check-helm.sh`（188 条断言）与全部反证矩阵，均符合预期；
  workflow YAML 可解析、所有 action SHA 40 位、`azure/setup-helm` 版本 v3.16.4 与 ci.yml 一致、
  `release-preflight` Summary verdict 包含 docs/helm/examples。

## 改动范围

- 新增 `script/ci/check-examples.sh`
- 修改 `.github/workflows/ci.yml`、`.github/workflows/release-preflight.yml`、`script/ci/check-docs.sh`
- 修改 `contrib/k8s/multi-instance.yaml`、`contrib/README.md`、`README.md`
- 修改 `docs/book/src/{index,faq,turn}.md`
- 修改 `.trellis/spec/backend/{distribution,quality-gates}.md`、`CHANGELOG.md`
- 未改 `src/**`、`contrib/helm/**`、`Cargo.toml`/`Cargo.lock`、6 处版本钉死点取值；
  未执行任何正式发布动作。

## 远端 CI（提交 `8fc2327`）

- CI run `50569031622`（https://github.com/exvlan/rstun/actions/runs/50569031622）：success；
  其中新增 `contrib examples (k8s yaml + compose)` job success，`docs`/`helm`/`version pins`/
  `test` 矩阵/`smoke`/`packaging` 等全部 success。
- Docs run `50569031610`（https://github.com/exvlan/rstun/actions/runs/50569031610）：success。
