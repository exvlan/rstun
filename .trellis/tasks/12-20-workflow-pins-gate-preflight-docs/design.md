# 设计：workflow 固定点门禁与预检/docs 契约同步

## 1. 范围与边界

- 纯 CI/文档/规范变更：新增静态检查脚本与两个 workflow 接入，修正文档契约。
- 不触碰 Rust 源码、Helm chart、版本钉死点取值与发布动作。

## 2. `script/ci/check-workflows.sh` 契约

### 入口与依赖

- bash 脚本，定位仓库根（`dirname $0/../..`）；先检查 `python3` 与 `import yaml`，缺失时
  打印明确安装提示并 **exit 2**（与 `check-examples.sh` 一致，不 SKIP）。
- Python 内嵌实现，读取 repo root 参数。

### 检查项（逐条收集失败，成功打印断言计数）

1. **文件与 YAML**
   - 发现 `.github/workflows/*.yml` 与 `*.yaml`；至少 1 个。
   - 每个文件 `yaml.safe_load` 必须是 mapping；解析失败列出文件与异常。
2. **actions SHA 固定**
   - 遍历 `jobs.<id>`：
     - job 级 `uses`（可复用 workflow，如 release.yml 调 `./.github/workflows/publish-crates.yml`）；
     - `jobs.<id>.steps[]` 的 `uses`。
   - `./` 开头本地路径放行；其余必须匹配 `^[^@\s]+@[0-9a-f]{40}$`（repo 可为
     `owner/repo` 或 `owner/repo/path`；不接受 tag/分支/短 SHA/大写）。
   - 排除 `docker://` 不现实：当前无；如出现按未固定失败即可。
3. **mdbook 固定点**
   - 在 `ci.yml` 与 `docs.yml` 的 `jobs.*.steps` 中找 `name` 含 `Install mdbook` 的步骤，
     各必须恰有 1 个。
   - 从 `run` 文本提取 `(?m)^\s*version=(\S+)\s*$` 与
     `(?m)^\s*sha256=([0-9a-f]{64})\s*$`，必须在且格式合法。
   - 两文件 `version` 与 `sha256` 完全一致。
4. **setup-helm 固定点**
   - 扫描全部 workflow 的 steps 中 `uses` 以 `azure/setup-helm@` 开头者。
   - 必须至少出现在 `ci.yml` 与 `release-preflight.yml`；取其 `@` 后 ref（同时由第 2 条
     保证 40 位）与 `with.version`（必须非空）；全部出现处的 ref 与 version 必须一致。
5. **Rust toolchain 固定点**
   - 解析 `rust-toolchain.toml` 的 `channel = "..."`（要求非空）。
   - 扫描全部 workflow 的 steps 中 `uses` 以 `actions-rust-lang/setup-rust-toolchain@` 开头者；
     取 `with.toolchain`（必须非空）。
   - 等于 channel 通过；不等于时仅允许 `workflow == qa-scheduled.yml` 且所属 job id == `fuzz`
     且 toolchain == `nightly`；其它一律失败并打印文件/ job / step 定位。
   - 至少存在一处 setup-rust-toolchain 步骤。

### 输出与退出

- 成功：`✓ check-workflows: N assertions（10 workflows / M 个 uses / mdbook / setup-helm / toolchain 固定点）`。
- 失败：stderr 汇总所有问题并 `exit 1`。
- 缺工具：`exit 2`。

## 3. CI / preflight 接入

### `ci.yml`

- 顶部注释「另有六条」→「另有七条」，加 `workflows` 行说明。
- 新增独立 job `workflows`（名称 `workflow pins (actions SHA + tool pins)`，ubuntu-24.04）：
  checkout（固定 SHA）→ `Ensure python3-yaml`（与 examples 同款 apt 安装/校验）→
  `bash script/ci/check-workflows.sh`。
- 不依赖 test 矩阵；不合并进 examples job（保持 job 语义清晰）。

### `release-preflight.yml`

- 静态门禁段新增步骤（在 examples 之后即可）：
  id `workflows`、`continue-on-error: true`，自备 PyYAML 安装/校验后运行
  `bash script/ci/check-workflows.sh`。
- Summary env 增 `WORKFLOWS: ${{ steps.workflows.outcome || 'skipped' }}`；
  verdict for 列表加入 `"$WORKFLOWS"`；Summary 表在静态门禁三行后加一行
  `| 2. 门禁 | Workflow 固定点（check-workflows） | ${WORKFLOWS} |`。
- 顶部静态门禁注释补 workflow 固定点。

## 4. 文档/规范同步

- H1：`.trellis/spec/backend/distribution.md:32` 更新「文档站触发」规则：paths 必须含
  `docs/book/**`、`CHANGELOG.md`、自身；README 仅外链不影响文档站构建，不要求触发；
  保留发版显式 dispatch 说明。
- H2：`README.md` 预检链路描述补「文档/Helm/contrib 示例/workflow 固定点静态门禁」；
  `.trellis/spec/backend/release-artifacts.md` 的「发版前预检」行与 §3.1 流程图同步。
- H3：`.trellis/spec/backend/quality-gates.md`：
  - Scope/Trigger 加入修改 `script/ci/check-workflows.sh`、workflow jobs/preflight workflows step；
  - Signatures 表新增 `check-workflows.sh`、`ci.yml` 的 `workflows` job、更新 preflight 静态门禁行
    （四步：docs/helm/examples/workflows 纳入 Summary verdict）；
  - 错误矩阵补缺 PyYAML exit 2 / 断言失败 exit 1；
  - Tests Required 补 check-workflows 正例、断言计数与反证矩阵。
- `CHANGELOG.md` `## Unreleased` 顶部增加 H1–H3 条目。

## 5. 验证与反证

本地：

```bash
bash script/ci/check-workflows.sh
bash script/ci/check-docs.sh --no-build
bash script/ci/check-examples.sh
bash script/ci/check-version-pins.sh
HELM=/tmp/opencode/helm-v3.16.4/linux-amd64/helm bash script/ci/check-helm.sh
bash -n script/ci/check-workflows.sh
git diff --check
```

反证用 `/tmp/opencode` 临时副本（复制 `script/ci/check-workflows.sh`、
`.github/workflows/*.yml`、`rust-toolchain.toml` 到对应相对路径后运行）：
- 破坏一个 workflow YAML → exit 1；
- 一个 action 的 `@sha` 改为 `@v1` → exit 1；
- `docs.yml` mdbook `version=` 或 `sha256=` 改一位 → exit 1；
- `release-preflight.yml` setup-helm version 改为 `v3.15.0` → exit 1；
- `ci.yml` 某 toolchain 改为 `1.94` → exit 1；
- `qa-scheduled.yml` `bench` job 的 toolchain 改为 `nightly` → exit 1（仅 fuzz job 允许 nightly）；
- 缺 PyYAML（临时 PATH 中 python3 无 yaml）→ exit 2。

范围：不改 `src/**`、`contrib/helm/**`、`Cargo.*`、版本钉死点；不改 `docs.yml` 触发路径。
