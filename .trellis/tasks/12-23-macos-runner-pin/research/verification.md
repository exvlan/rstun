# 验证记录：固定 macOS runner 标签并治理平台取消

- 日期：2026-12-23
- 任务：`.trellis/tasks/12-23-macos-runner-pin`
- 基线：`origin/main=8148363`（提交 `chore(trellis): update to 26.412.706-beta.4`）
- worktree：`/tmp/opencode/rstun-macos-runner`（分支 `fix/macos-runner-pin`）

## 1. 事件证据与选型

- CI run `51115210091`（`5886a0c`）：`test (macos-latest)` attempts 1–6 全部 `runnerName=null` / `steps=[]` / 约 15 分钟后 cancelled；attempt 1 另含 `smoke ipv6 (macos-latest)`。其余 16 作业全绿。
- Release run `51136596348`（`rstun-v26.411.100`）：`Build (macos-x86_64)` attempts 1–2 同样被取消，attempt 3 才成功。
- 更早 CI `50856549663` / `50859726072` 亦记录同现象。
- GitHub 官方文档（2026-12-23 fetch）：`macos-latest` 当前为 `macos-26` arm64；`macos-15` 仍为 arm64 受支持镜像；runner-images README 公告：macos-15 自 2027-08-02 开始弃用、2027-11-29 完全停止支持。官方说明高需求期 macOS 作业启动可能延迟。
- 选型：固定 `macos-15`（arm64），保持 `release.yml` 交叉编 `x86_64-apple-darwin` 与 `verify-platforms.yml` arm64+Rosetta 契约；不切 Intel、不保留 `macos-latest`。

## 2. 改动范围

6 个跟踪文件 + 本任务目录：

- `.github/workflows/ci.yml`：test/smoke/smoke-ipv6 matrix `macos-latest` → `macos-15`，顶部注释记录原因。
- `.github/workflows/release.yml`：build matrix macOS `os` → `macos-15`，注释同步。
- `.github/workflows/verify-platforms.yml`：`runs-on` → `macos-15`，注释同步；两处硬编码 `26.410` 版本线改为 `version_line="$(printf '%s\n' "$manifest_version" | cut -d. -f1-2)"` 动态派生并保留完整版本断言。
- `script/ci/check-workflows.sh`：新增 macOS runner 固定点检查（白名单 `macos-15`；覆盖 `runs-on` 字符串/列表、`matrix.os` 字符串/列表、`matrix.include[].os`/`runs-on`；大小写不敏感识别 `macos-` 前缀并拒绝非法大小写；至少 1 处；禁止 `macos-latest`/未批准 `macos-*`）。
- `.trellis/spec/backend/quality-gates.md`：更新取消判据/事件与固定标签决策；`check-workflows` 契约/失败矩阵/反证与断言计数 416 → 422。
- `.trellis/spec/backend/release-artifacts.md`：新增 macOS runner 固定点契约与取消处置行。

未改 `src/**`、版本号、已发布 tag/Release、工作流权限/触发/产物语义、历史归档任务。

## 3. 本地验证

```text
$ bash -n script/ci/check-workflows.sh
EXIT 0

$ bash script/ci/check-workflows.sh
✓ check-workflows: 422 条断言全部通过（10 个 workflow / 78 个 uses / mdbook / setup-helm / toolchain / macOS runner 固定点）
EXIT 0

$ bash script/ci/check-docs.sh --no-build --bin /data/project/rstun/target/debug/rstun
check-docs: 扫描 23 个 markdown（含 contrib/README.md、含 script/lab/README.md）、2 个 help 片段、63 个 flag、20 个指标
✓ 文档与实现一致（help 片段 / 参数名 / 指标名 / 链接）
EXIT 0

$ git diff --check
EXIT 0
```

反证（`/tmp/opencode/cw-neg*` 临时副本，已清理）：

- `ci.yml` matrix 改 `macos-latest` → exit 1，3 条 FAIL 定位到 `job test/smoke/smoke-ipv6（matrix.os[2]）`
- `ci.yml` matrix 改 `macos-14` → exit 1，3 条 FAIL 同上
- `release.yml` include 改 `macos-15-intel` → exit 1，定位 `job build（matrix.include[4].os）`
- `verify-platforms.yml` runs-on 改 `macos-latest` → exit 1，定位 `job macos-x86_64（runs-on）`
- 移除全部 macOS 固定点（改 ubuntu）→ exit 1，`未找到任何 macOS runner 固定点`
- `matrix.os` 标量 `MacOS-15` → exit 1，定位 `job macos-x86_64（matrix.os）`
- `runs-on: [self-hosted, linux, arm64]` 列表形式不误报 → exit 0

版本线模拟：

```text
manifest=26.411.100 line=26.411 -> PASS
rstun 26.411.100 / 26.411.100+abc123 -> PASS；rstun 26.410.111 -> reject
prerelease 26.412.0-beta.1 -> line=26.412（cut -d. -f1-2）
```

冷复核逐条修补后已重跑 `check-workflows`、`check-docs`、`bash -n`、`git diff --check` 全绿。

## 4. 独立冷复核

- 复核者：独立 `trellis-check` 只读子代理（不改文件、不做 git 写操作）。
- 结论：**0 Blocking / 0 Should-fix / 4 Nit**。
  - Nit 1：`check-workflows.sh` 头注释反证清单未提 macOS runner → 已补。
  - Nit 2：`matrix.os` 标量未覆盖、`macos-` 大小写匹配不够收紧 → 已支持标量并大小写不敏感识别、非法大小写拒绝。
  - Nit 3：`${manifest_version%.*}` 预发布时派生错 → 改为 `cut -d. -f1-2`（`YY.QMM` 前两段），设计/实现计划同步。
  - Nit 4：设计文档变量名单复数不一致 → 已改为 `ALLOWED_MACOS_RUNNERS = {"macos-15"}`。
- 修正后 Nit 反证通过；无阻塞项。

## 5. 推送后真实 CI / verify-platforms

（待提交推送后补充 CI run、macOS 作业 runner 名称与 `verify-platforms` dispatch 结果。）

## 6. 范围外

- 未触发任何 release / 版本 bump / tag / crates.io / 镜像发布。
- `docs/interop-matrix.md` 中的 `macos-latest` 为外部私有仓历史记录，不在本仓 workflow 门禁范围，未改。
