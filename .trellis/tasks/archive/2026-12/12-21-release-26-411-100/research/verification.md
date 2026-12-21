# 验证记录：26.411.100 发布前准备

- 日期：2026-12-21（复核与收尾 2026-12-22）
- 任务：`.trellis/tasks/12-21-release-26-411-100`
- 基线提交：`HEAD=origin/main=d85676a`（开工前）
- 目标版本：`26.411.100`；当前版本保持 `26.410.111`（未 bump）

## 1. 实现摘要

- **`CHANGELOG.md` `## Unreleased`**：替换占位说明，按主题写入自 `26.410.111` 以来的用户可见变更：
  P1 STUN 合规修复（严格 300 / `--alternate-allow-anonymous`、RFC 5780、MI 后属性）、P2 STUN 对等小项
  （`--fingerprint` / `--no-software-attribute`、TURN TLS/DTLS Binding 测试）、RFC 8489 鉴权合规
  （短期 MI-SHA256、单一完整性属性、nonce cookie/源 IP:port 绑定、bid-down、检查顺序）、独立 STUN
  over TLS/DTLS 与 ALPN、RFC SHOULD/边缘兼容（`--rfc3489-compat`、DTLS 无 cookie 500、属性长度/UTF-8
  边界、已知偏离与未实现边界）、coturn 运维对等（`--allow-anonymous-stun` / `--no-stun` /
  `--no-udp`）、兼容性与升级注意、Release 说明开场白修正及测试/门禁计数（lean 418 / full 446；
  `check-docs --no-build` 23 markdown / 2 help 片段 / 63 flags / 20 metrics）。保留 `## Unreleased`
  标题，未提前改成 `## 26.411.100`，未重复 `26.410.111` 已发布段落。
- **`README.md` 发版章节**：明确 `Release preflight` 的 `version` 是**当前** `Cargo.toml` 版本
  （bump 前、与 manifest 一致、预检不改版本）；`Release prep` 的 `version` 是严格大于当前值的
  `YY.QMM.Mmpp` 目标新版本，默认 `dry_run=true` 先看 diff、确认后才 `dry_run=false`。不写死版本号
  示例，避免 `release-prep` 只替换版本钉死点后留下过期说明。
- **发布规格同步**：`.trellis/spec/backend/release-artifacts.md` 与
  `.trellis/spec/guides/release-split-checklist.md` 同步 preflight/prep 版本输入、标准顺序、错误矩阵
  （preflight 输入目标新版本会被 `check-version-pins` 拒绝）与确认门；未改 workflow/脚本逻辑。
- **任务研究/清单**：
  - `research/release-audit.md`：目标版本 tag（本地/远端 404）与 crates.io（404）占用检查、自
    `.111` 变更范围、上一版 preflight run `50581382317`（`preflight (26.410.110)`）证据、文档偏差。
  - `research/release-checklist.md`：`26.411.100` 后续正式发版命令与门槛（当前版本 preflight →
    目标版本 prep dry_run → 用户明确确认 → prep dry_run=false → release/docs → tap 同步 →
    post-release-verify → 补回 `## Unreleased`），含 9 文件 diff 清单、17 资产/签名/双架构 digest/
    crate 验收、失败逃生口与 `sign=false` 应急边界；明确本任务不执行任何 dispatch/tag/publish。

## 2. 范围核对

```text
$ git diff --name-only
.trellis/spec/backend/release-artifacts.md
.trellis/spec/guides/release-split-checklist.md
CHANGELOG.md
README.md

$ git status --short
 M .trellis/spec/backend/release-artifacts.md
 M .trellis/spec/guides/release-split-checklist.md
 M CHANGELOG.md
 M README.md
?? .trellis/tasks/12-21-release-26-411-100/

$ git tag -l 'rstun-v26.411.100' | wc -l
0
```

- `Cargo.toml`、`Cargo.lock`、6 处版本钉死点（`README.md` 已发布行、`docs/book/src/docker.md`、
  `contrib/k8s/deployment.yaml`、`contrib/docker/compose.yaml`、`contrib/helm/Chart.yaml`、
  `contrib/helm/values.yaml`）、`.github/workflows/**`、`src/**` 与已归档任务均未改动。
- 历史门槛 `26.410.111+`（RFC 5780 联邦相关文档/示例）保持不变，未误改 `26.411.100+`。
- 未执行 `release-preflight` / `release-prep` / `release.yml` / `docs.yml` / `publish-crates.yml` /
  `post-release-verify.yml` 的任何 dispatch；未打 tag、未创建 Release、未推镜像/发布 crate。

## 3. 本地只读门禁（最终轮原始输出）

```text
$ bash script/ci/check-version-pins.sh
check-version-pins: 6 处钉死点全部 = 26.410.111
EXIT:0

$ bash script/ci/check-docs.sh --no-build
check-docs: 扫描 23 个 markdown（含 contrib/README.md、含 script/lab/README.md）、2 个 help 片段、63 个 flag、20 个指标
✓ 文档与实现一致（help 片段 / 参数名 / 指标名 / 链接）
EXIT:0

$ bash script/ci/check-workflows.sh
✓ check-workflows: 416 条断言全部通过（10 个 workflow / 78 个 uses / mdbook / setup-helm / toolchain 固定点）
EXIT:0

$ bash script/ci/check-examples.sh
✓ check-examples: 279 条断言全部通过（contrib/k8s/*.yaml 4 个文件 + docker compose config）
EXIT:0

$ bash script/ci/check-helm.sh
check-helm: SKIP —— 没找到 helm（bash script/ci/check-helm.sh 需要 helm 3 或 4，
            或用 HELM=/path/to/helm 指定）。CI 的 helm job 里 helm 由 azure/setup-helm 提供。
EXIT:0

$ git diff --check
EXIT:0
```

说明：本机未安装 helm，按脚本既定规则 SKIP（exit 0）；CI 的 `helm` 作业与 release-preflight 的
helm 段会在 Ubuntu + helm v3.16.4 下实际执行该门禁。本任务未改 Helm chart/模板/values，不需要
为文档/CHANGELOG 改动重跑全量 Rust/lab 门禁。

## 4. 独立冷复核

- 复核者：独立 `trellis-check` 只读子代理（不改文件、不执行 git 写操作；首轮另派 `expert-review`
  因环境 API key 过期未运行，随后由 `trellis-check` 完成）。
- **第一轮**：**0 Blocking / 2 Should-fix / 4 Nit**。
  - Should-fix 1：`README.md` 写死本版/目标版本号示例，release-prep 版本钉死点替换不会更新示例，
    发版后会过期 → 已改为通用表述（当前 `Cargo.toml` 版本 / 严格大于当前值的 `YY.QMM.Mmpp`）。
  - Should-fix 2：`research/release-checklist.md` §0 缺“独立只读复核”项 → 已补充并写入
    `research/verification.md` / 变更后重新复核要求。
  - Nit 1：CHANGELOG 经典响应「复制 cookie/txid」措辞矛盾 → 改为原样复制 `bytes[4..8]` 并回显
    `bytes[8..20]`（经典 transaction id），与 `protocol.md` 一致。
  - Nit 2：把已知偏离（非 Binding 400）与未实现边界（OpaqueString/PRECIS、domain ALTERNATE）
    分开表述 → 已拆分。
  - Nit 3：清单顶部不降级校验与 §7 `sign=false` 逃生口语气冲突 → §7 明确仅在用户确认后的应急
    场景使用、发布说明写未签名且不视为默认验收通过。
  - Nit 4：`research/verification.md` 尚未创建 → 即本文件。
- **第二轮**：上一轮 Should-fix 与 3 个 Nit 全部闭环，**0 Blocking / 0 Should-fix**；仅剩
  `research/verification.md` 待写入的 Nit，已由本文件闭环。

## 5. 提交后 CI / Docs / Schedule guard

- 实现/验证提交：`0982ff3 docs(release): 准备 26.411.100 发布`（`HEAD=origin/main=0982ff3`）。
- 第一轮 CI run `50856549663`：首轮 `smoke ipv6 (macos-latest)` 在 15 分钟后 `cancelled` 且
  steps 为空（GitHub hosted runner 供给失败，非代码/文档失败）；按 `quality-gates.md` §4 既有规程
  `gh run rerun --failed` 后**全绿**（macOS IPv6 冒烟 50s 通过），所有作业 success。
- 第一轮 Docs run `50856549644`：success；Schedule guard run `50856549668`：success。
- 验证文档/勾选提交：`76c7243 docs(task): 记录 26.411.100 发布准备验证`。
  - CI run `50859726072`：前两次 `test (macos-latest)` 均在 15 分钟后被 runner 取消（steps 为空，
    同一 hosted runner 供给失败）；按既有规程重跑失败作业，第 3 次全绿（macOS 测试 1m27s）。
  - 该提交仅改 `.trellis/tasks/**`，Docs 按 paths 契约不触发；Schedule guard run `50859726001`：
    success。

## 6. 待后续（不属于本任务）

- 正式发版必须由后续单独任务/明确确认执行，按 `research/release-checklist.md` 顺序：
  先用当前版本 `26.410.111` 跑只读 `release-preflight`，再用目标 `26.411.100` 跑
  `release-prep dry_run=true`，**用户明确确认后**才 `dry_run=false`；随后等 `release.yml` /
  `docs.yml`、tap 同步、`post-release-verify`，最后补回 `## Unreleased`。
- 发布后记录 tag 指向 commit、manifest list digest、Release 链接与 post-release-verify 结果。
