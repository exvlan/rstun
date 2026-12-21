# 26.411.100 发布执行清单

> 本文件只是**后续正式发布**的执行清单，准备任务不执行其中任何 dispatch、tag、push 或发布动作。
> 正式发版前必须再次获得用户明确确认（高风险确认门）；任何命令都不得跳步或自行降级签名/tap 校验。

- 目标版本：`26.411.100`
- 当前版本（正式 bump 前）：`26.410.111`
- 标准顺序：preflight（当前版本，只读）→ release-prep（dry_run=true 预演）→ **用户明确确认** →
  release-prep（dry_run=false）→ release.yml / docs.yml → tap 同步 → post-release-verify → 补回
  `## Unreleased`

## 0. 前置条件（准备提交已推送 main 后）

- [ ] `git status --porcelain` 为空，`HEAD=origin/main`，CI / Docs / Schedule guard 为 `success`。
- [ ] `CHANGELOG.md` 顶部存在 `## Unreleased` 且已填本版条目；尚无 `## 26.411.100`。
- [ ] `Cargo.toml` 仍为 `26.410.111`；`bash script/ci/check-version-pins.sh` 输出 6 处均等于
      `26.410.111`。
- [ ] 本地/远端不存在 `rstun-v26.411.100` tag；crates.io 查询 `26.411.100` 返回 404（若期间已
      被占用则停止并重新确认目标版本）。
- [ ] 本地只读门禁（若自准备提交后还有代码变更，先重新跑对应测试/lab）：
      `bash script/ci/check-docs.sh --no-build`、`bash script/ci/check-workflows.sh`、
      `bash script/ci/check-examples.sh`、`bash script/ci/check-helm.sh`、
      `bash script/ci/check-version-pins.sh`、`git diff --check`。
- [ ] **独立只读复核**：由未参与实现的复核者核对 changelog 是否完整、准确，发布流程文档是否与
      workflow/脚本一致，是否存在越界改动，并亲自运行上述门禁；复核结论与原始输出写入
      `research/verification.md`。正式发版前如果又改了代码或发布文档，必须重新复核。

## 1. 只读预检（当前版本，不是目标新版本）

```bash
gh workflow run release-preflight.yml -R exvlan/rstun --ref main -f version=26.410.111
gh run list -R exvlan/rstun --workflow release-preflight.yml --limit 3
```

- 等该 run 完成且 **Summary = PASS**；逐段确认：版本钉死点、tests/clippy/fmt（lean/full）、docs、
  helm、examples、workflows、interop all、TURN lean、TURN full、SBOM、deb、brew、publish dry-run
  全部 `success`。
- 说明：`release-preflight.yml` 第一步 `check-version-pins --version` 要求输入等于当前 `Cargo.toml`
  （`26.410.111`），且预检不改版本。不要填 `26.411.100`。

## 2. release-prep 预演（目标版本，dry_run=true）

```bash
gh workflow run release-prep.yml -R exvlan/rstun --ref main \
  -f version=26.411.100 -f dry_run=true
gh run list -R exvlan/rstun --workflow release-prep.yml --limit 3
```

- 核对 run Summary：模式 `dry_run`，版本 `26.410.111 → 26.411.100`，`tag=rstun-v26.411.100`；
  commit/tag/dispatch/docs 步骤均为 skipped；远端无变化。
- 逐项核对 Preview 的 diff 只涉及以下 9 个文件（且内容符合预期）：
  1. `Cargo.toml`（`version = "26.410.111"` → `"26.411.100"`）
  2. `Cargo.lock`（根包 `rstun` 版本同步）
  3. `CHANGELOG.md`（`## Unreleased` → `## 26.411.100`）
  4. `README.md`（「已发布 `26.410.111`」→「已发布 `26.411.100`」）
  5. `docs/book/src/docker.md`（镜像示例版本）
  6. `contrib/k8s/deployment.yaml`（镜像 tag）
  7. `contrib/docker/compose.yaml`（镜像 tag）
  8. `contrib/helm/Chart.yaml`（`appVersion`）
  9. `contrib/helm/values.yaml`（`tag`）
- 核对 diff 没有夹带其它文件、没有改动历史版本门槛（如 `26.410.111+` 联邦门槛）或 workflow 逻辑。

## 3. 高风险确认门（硬门）

- [ ] 把第 1/2 步的 run 链接、预演 diff 与目标版本 `26.411.100` 提交给用户，并**取得明确确认**
      （例如用户明确回复“确认正式发布 26.411.100”）。
- [ ] 未取得确认前，禁止执行 `dry_run=false`；不得代替用户确认。
- [ ] 确认后再次确认目标 tag / crates.io 未被他人占用。

## 4. 正式 release-prep（dry_run=false，仅在确认后）

```bash
gh workflow run release-prep.yml -R exvlan/rstun --ref main \
  -f version=26.411.100 -f dry_run=false
gh run list -R exvlan/rstun --workflow release-prep.yml --limit 3
```

- 等待成功；确认产生提交 `chore(release): 26.411.100`、tag `rstun-v26.411.100`（annotated，
  **不移动**），并自动 dispatch `release.yml --ref rstun-v26.411.100` 与 `docs.yml --ref main`。
- 若 push 到受保护分支被拒：失败即停，改走 PR/临时放开等明确决策，不绕过保护。
- 若 tag 已存在：按 fail-fast 停下换版本/排查，**绝不 force 移动 tag**。

## 5. 等待 release / docs 并核对产物

```bash
gh run list -R exvlan/rstun --workflow release.yml --limit 5
gh run list -R exvlan/rstun --workflow docs.yml --limit 5
gh release view rstun-v26.411.100 -R exvlan/rstun --json assets --jq '.assets[] | {name,size}'
docker buildx imagetools inspect ghcr.io/exvlan/rstun:26.411.100
```

- `release.yml` 全绿：四平台 lean/full 构建、镜像双架构 manifest 与镜像 digest 签名、crates.io
  `rstun 26.411.100` 发布（幂等作业）成功；Release 资产 17 个（8 zip + 2 SBOM + `rstun.rb` + 2 deb
  = 13 核心，加 `SHA256SUMS` + 3 个 `.bundle`；`sign=true` 默认）。
- 确认 Release 说明为已修正的 STUN/TURN + RFC 5780 `--alt-listen`/`--alt-peer` 开场白；若
  release run 有失败，按逃生口处理，见 §7。
- `docs.yml` 成功：GitHub Pages 的 changelog / docker 页显示 `26.411.100`。
- 检查 Release 不是 prerelease（版本不含 `-`，应为正式版 / `latest`）。

## 6. tap 同步与 post-release-verify

```bash
# 等每日 05:30 UTC 自动同步，或显式触发 tap sync
gh workflow run sync.yml -R exvlan/homebrew-rstun

# tap 同步后运行只读验收（默认 require_signature=true, require_tap=true）
gh workflow run post-release-verify.yml -R exvlan/rstun --ref main -f version=26.411.100
gh run list -R exvlan/rstun --workflow post-release-verify.yml --limit 3
```

- 等待全绿，逐项核对：资产数量 17、四平台 zip 架构、二进制 `--version` = `26.411.100+<sha6>` 且
  sha6 与 tag `rstun-v26.411.100` 指向提交一致、两个 deb 的 `Version`/`Architecture`、tap formula
  类体与 3 个 sha256、镜像 manifest amd64+arm64、3 个 bundle 的证书身份（
  `https://github.com/exvlan/rstun/.github/workflows/release.yml@refs/tags/rstun-v26.411.100`）+
  `SHA256SUMS` 的 13 个哈希 + 镜像 digest 签名。
- 记录最终结果：tag 指向 commit、manifest list digest、Release 链接、post-release-verify run。

## 7. 失败与逃生口

- 任一 workflow 失败不自动回退已完成步骤；先读 run summary/失败日志定位，再决定重跑还是新版本修复。
- 若 `release-prep` 在 tag 已推送后 dispatch 失败：**不要重跑 prep**（会因版本/tag 已存在失败），
  直接手工补发：
  `gh workflow run release.yml -R exvlan/rstun --ref rstun-v26.411.100 -f version=26.411.100`。
- 不要为了补 crate 而重跑 `release.yml`（会重建镜像改变 digest）；补发 crate 单独 dispatch
  `publish-crates.yml`（带 `--ref rstun-v26.411.100`）。
- 资产坏了可用 `--clobber` 重发但不得移动 tag；crate 不可删除，错误只能 yank 并发新版本。
- 签名失败不得宣称已签名；`sign=false` 只在用户明确确认后的应急场景使用，发布说明必须写明
  未签名，且不视为 `post-release-verify` 默认验收通过。

## 8. 发版后收尾

- [ ] 开新的后续任务/提交：在 `CHANGELOG.md` 顶部补回 `## Unreleased`（供下一版 `release-prep` 使用；
      缺失会导致下一次 prep fail-fast）。
- [ ] 更新任务 `research/` 记录 tag、commit、manifest digest、post-release-verify 结果与已知事项。
- [ ] 如实际运行偏离本清单，回写对应规格/清单文档，避免下次继续漂移。
