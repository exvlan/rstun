# 执行计划：26.411.100 发布前准备

开工前状态：`planning`；须 review 通过并 `task.py start` 后才修改文件。
总原则：**只做可逆的发布前文档/变更记录准备；不 bump 版本、不打 tag、不触发/执行正式发布。**

## 0. 开工准备

- [x] review 通过后 `python3 ./.trellis/scripts/task.py start release-26-411-100`；确认当前
      `git status --short` 只含任务自身未提交变更（main 为 base 分支时归档用
      `--skip-branch-validation`）。
- [x] 读 `prd.md` / `design.md`、`implement.jsonl` 所列规格与 `research/release-audit.md`；
      只改任务相关文档/CHANGELOG；不新增依赖；不改 `src/**`、workflow 逻辑、版本钉死点或已发布资产。
- [x] 提交只显式 `git add -- <paths>`；回滚按显式文件清单，禁止工作区级破坏命令。

## 1. 编制 `CHANGELOG.md` `## Unreleased`

- [x] 保留 `## Unreleased` 标题；移除占位说明；按 design §3.1 分组写入自 `26.410.111` 以来的用户
      可见变更：P1 STUN 合规、P2 STUN 对等、RFC 8489 鉴权合规、独立 STUN TLS/DTLS + ALPN、
      RFC SHOULD/边缘兼容、coturn 运维对等、Release 说明开场白修正。
- [x] 逐项核对 flag/env/默认值/行为措辞与实现/文档一致；补充兼容性与升级注意（默认路径字节冻结；
      `--rfc3489-compat` 仅显式明文 UDP；nonce 升级后旧 nonce 失效需 401 重试；安全监听 ALPN 等）。
- [x] 写入测试/门禁计数（lean 418 / full 446；`check-docs --no-build` 23/2/63/20；以实测为准）。
- [x] 确认没有把内部任务编号/规划提交写进 changelog，没有重复 `.111` 已发布段落。

## 2. 校正发布流程文档

- [x] `README.md` 发版章节明确：`Release preflight` 的 `version` 填**当前** `Cargo.toml` 版本
      （bump 前，本次 `26.410.111`）；预检全绿后用 `release-prep` 填目标 `26.411.100`，先
      `dry_run=true` 看 diff、确认后才 `dry_run=false`。
- [x] `.trellis/spec/backend/release-artifacts.md` 同步 preflight 当前版本输入 vs prep 目标版本输入、
      错误矩阵（preflight 传目标新版本会被 `check-version-pins` 拒绝）与标准顺序。
- [x] `.trellis/spec/guides/release-split-checklist.md` 同步两阶段版本输入与 dry_run 确认门。
- [x] 不改 workflow/脚本逻辑；核对上述表述与 `.github/workflows/release-preflight.yml`、
      `.github/workflows/release-prep.yml`、`script/ci/check-version-pins.sh` 实际断言一致。

## 3. 产出发布审计与执行清单

- [x] `research/release-audit.md` 已包含：基线 commit/版本、目标 `26.411.100` 的 tag/crate 未占用证据、
      自 `.111` 变更清单、上一版 preflight run `50581382317` 证据、发现的文档偏差。
- [x] 写 `research/release-checklist.md`，至少包含：
  - [x] 本地只读门禁与独立复核；
  - [x] preflight 命令（当前版本）：`gh workflow run release-preflight.yml -R exvlan/rstun --ref main -f version=26.410.111`，等待 13 段全绿；
  - [x] prep 预演命令（目标版本）：`gh workflow run release-prep.yml -R exvlan/rstun --ref main -f version=26.411.100 -f dry_run=true`，核对 9 文件 diff（Cargo.toml/lock、CHANGELOG、README、docs docker、k8s、compose、helm Chart/values）与计划；
  - [x] 高风险确认门：用户明确确认后才执行 `dry_run=false`（commit+push、tag `rstun-v26.411.100`、dispatch `release.yml --ref rstun-v26.411.100`、dispatch `docs.yml`、自动 crates.io 发布）；
  - [x] 等待 `release.yml` / `docs.yml` 成功，等待/触发 tap 同步，运行 `gh workflow run post-release-verify.yml -R exvlan/rstun -f version=26.411.100`（默认 `require_tap=true`、`require_signature=true`），核对 17 资产/签名/双架构 digest/crate/tap hash；
  - [x] 发版后开新任务补回 `## Unreleased`；记录失败逃生口（tag 已存在时不要重跑 prep，按 tag 手工触发 `release.yml`；不移动 tag；不自动回退）。
- [x] 明确标注：本任务执行期间**不得**运行上述 dispatch/tag/publish 动作。

## 4. 文档与计数核对

- [x] 核对 `docs/book/src/{cli,protocol,auth,turn,faq,nat-discovery,rate-limit}.md`、`README.md`、
      `docs/interop-matrix.md`、`contrib/README.md`、`contrib/k8s/*.yaml`、`contrib/docker/compose*.yaml`、
      `script/lab/README.md` 与实现/测试计数一致。
- [x] 核对 `26.410.111` 引用：6 处版本钉死点保持 `.111`；历史门槛 `26.410.111+` 不被误改。
- [x] 如需修正纯文档漂移，只做与本次发布准备直接相关的最小改动，记录理由；不扩大范围改源码/协议。

## 5. 本地只读门禁

- [x] 运行并保存原始输出到 `research/verification.md`：
  - `bash script/ci/check-version-pins.sh`
  - `bash script/ci/check-docs.sh --no-build`
  - `bash script/ci/check-workflows.sh`
  - `bash script/ci/check-examples.sh`
  - `bash script/ci/check-helm.sh`（若本地缺 helm，记录脚本的 SKIP 语义并说明发布 preflight 会在
    Ubuntu + helm v3.16.4 覆盖）
  - `git diff --check`
- [x] 额外断言：`git diff --name-only` 不含 `Cargo.toml`、`Cargo.lock`、6 处版本钉死点、`.github/workflows/**`、
      `src/**`；`CHANGELOG.md` 仍有且仅有 `## Unreleased` 作为下一版标题，未出现 `## 26.411.100`。

## 6. 冷复核、提交与归档

- [x] 派独立冷复核（`trellis-check` 或等价只读子代理）核对 changelog 完整性/准确性、发布文档校正与
      workflow 实际行为一致、无越界改动；发现问题退回修复，直至 `0 Blocking / 0 Should-fix`。
- [x] 写 `research/verification.md`，更新 PRD/implement 勾选。
- [x] 显式文件清单提交并推送 `main`；等待 CI、Docs（按 paths 契约评估）、Schedule guard 成功。
- [ ] `python3 ./.trellis/scripts/task.py archive release-26-411-100 --skip-branch-validation`，推送并
      验证 `HEAD=origin/main` 与归档提交 CI；不要执行任何正式发版命令。

## 验证命令清单

```bash
bash script/ci/check-version-pins.sh
bash script/ci/check-docs.sh --no-build
bash script/ci/check-workflows.sh
bash script/ci/check-examples.sh
bash script/ci/check-helm.sh
git diff --check
git diff --name-only
# 以下仅供后续正式发版（本任务不执行）：
# gh workflow run release-preflight.yml -R exvlan/rstun --ref main -f version=26.410.111
# gh workflow run release-prep.yml -R exvlan/rstun --ref main -f version=26.411.100 -f dry_run=true
# gh workflow run post-release-verify.yml -R exvlan/rstun -f version=26.411.100
```
