# 执行计划：workflow 固定点门禁与预检/docs 契约同步

## 1. 有序清单

1. **H1**：修正 `.trellis/spec/backend/distribution.md` 的「文档站触发」规则（移除 README.md 要求，
   说明 README 仅外链；保留 docs/book/**、CHANGELOG.md、docs.yml 与发版显式 dispatch）。
2. **H3 脚本**：新增 `script/ci/check-workflows.sh`（755），按 `design.md` §2 实现 5 类检查、
   断言计数、exit 0/1/2 语义。
3. **H3 接入**：
   - `.github/workflows/ci.yml`：顶部七条作业说明 + 新增 `workflows` job。
   - `.github/workflows/release-preflight.yml`：静态门禁新增 `workflows` 步骤（id=workflows，
     `continue-on-error: true`，自备 PyYAML）、Summary env/verdict/表格纳入 WORKFLOWS、注释更新。
4. **H2**：同步 `README.md` 预检链路描述与 `.trellis/spec/backend/release-artifacts.md`
   的预检行/流程图（含 docs/helm/examples/workflows 静态门禁）。
5. **H3 规范/CHANGELOG**：更新 `.trellis/spec/backend/quality-gates.md`（Scope/Trigger、
   Signatures、错误矩阵、Tests Required 含实际断言计数与反证）与 `CHANGELOG.md` `## Unreleased`。
6. 本地验证 + 临时副本反证（见下）；冷复核后按显式清单提交、推送，等 CI/Docs 全绿后归档。

## 2. 验证命令

```bash
cd /data/project/rstun
bash script/ci/check-workflows.sh
bash script/ci/check-docs.sh --no-build
bash script/ci/check-examples.sh
bash script/ci/check-version-pins.sh
HELM=/tmp/opencode/helm-v3.16.4/linux-amd64/helm bash script/ci/check-helm.sh
bash -n script/ci/check-workflows.sh
python3 - <<'PY'
import pathlib, yaml, re
for f in ['.github/workflows/ci.yml', '.github/workflows/release-preflight.yml']:
    yaml.safe_load(pathlib.Path(f).read_text())
print('yaml ok')
PY
git diff --check
```

反证（`/tmp/opencode` 临时副本）：
- 坏 YAML / 未钉 SHA action / mdbook 版本或 sha 不一致 / setup-helm 不一致 /
  toolchain 偏离 / qa-scheduled 非 fuzz job 用 nightly → exit 1 并定位；
- 仅 qa-scheduled fuzz job nightly 仍 exit 0；缺 PyYAML → exit 2。
- 确认 `release-preflight.yml` Summary 的 env/verdict/表格包含 WORKFLOWS（静态文本与 YAML 解析双检）。

## 3. 风险与回滚

- 新门禁若对现有 workflow 发现历史不一致：以真实契约为准修复（当前已核对 10 个 workflow
  的 action SHA、mdbook 0.5.4/sha、setup-helm v3.16.4、toolchain 1.95 均一致，仅 qa fuzz
  nightly 为合法特例）。
- 不改 `src/**`、`contrib/helm/**`、`Cargo.*`、版本钉死点、docs.yml 触发；按显式文件清单回退，
  禁 `git restore .`/`reset --hard`。
