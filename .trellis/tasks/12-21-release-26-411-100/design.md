# 设计：26.411.100 发布前准备

## 1. 目标与边界

本任务只做发布前**文档/变更记录准备**，把可逆的本地修改与不可逆的正式发布彻底分开：

- **本任务内**：编辑 `CHANGELOG.md` 的 `## Unreleased`；校正发布流程文档/规格；产出
  `research/release-checklist.md` 与 `research/verification.md`；运行只读门禁。
- **本任务外（后续单独确认）**：`release-prep` 的 `dry_run=false`、tag 推送、`release.yml` 构建/镜像/
  crates.io 发布、`docs.yml` 重建 Pages、tap 同步、`post-release-verify`。

版本真源保持不动：`Cargo.toml` / `Cargo.lock` / 6 处版本钉死点继续是 `26.410.111`；目标 `26.411.100`
只出现在计划、changelog 标题的 `## Unreleased`（尚未收口）与发布清单中。直到正式 `release-prep`
才由自动化一次性 bump 并把 `## Unreleased` 改成 `## 26.411.100`。

## 2. 发布流程事实（据现有 workflow 与历史运行）

1. **preflight 是当前树的自检，不是目标版本的自检**
   - `.github/workflows/release-preflight.yml` 的输入说明要求 `version` 必须等于 `Cargo.toml` 的
     `version`；第一步 `bash script/ci/check-version-pins.sh --version "$VERSION"` 会断言
     `WANT == manifest_version`（`script/ci/check-version-pins.sh`）。
   - 因此对 `26.410.111 → 26.411.100`：preflight 必须用 `version=26.410.111` 在当前 main 上跑全绿；
     此时 `Cargo.toml` 还是 `26.410.111`。
   - 证据：上一版发布前 preflight run `50581382317` 以 `26.410.110` 成功（当时 tag 尚未生成、
     `Cargo.toml` 仍为 `.110`）；随后 `release-prep` 才把版本升到 `26.410.111` 并生成 tag
     `c1db73e`。
2. **release-prep 接收目标新版本**
   - 输入 `version=26.411.100` 必须严格大于当前 `Cargo.toml` 的 `26.410.111`；`dry_run` 默认 `true`，
     只改临时 runner 工作树并打印 diff/计划；`dry_run=false` 才 commit + push + tag
     `rstun-v26.411.100` + dispatch `release.yml --ref rstun-v26.411.100` + dispatch `docs.yml`。
   - `release-prep` 要求 `CHANGELOG.md` 存在 `## Unreleased` 且尚未出现 `## 26.411.100`；它负责把
     `## Unreleased` 收口为 `## 26.411.100` 并同步 6 处版本钉死点与 `Cargo.lock`。
3. **发布与验收**
   - `release.yml` 从 tag 的树构建四平台 lean/full、镜像双架构、SBOM/deb/formula 与 crates.io；
     签名默认开启，身份绑定 `@refs/tags/rstun-v26.411.100`。
   - `post-release-verify` 默认要求签名与 tap 同步；tag 一旦发布不移动；失败不自动回退，补发走单独
     逃生口。

## 3. 文档改动点

### 3.1 `CHANGELOG.md` `## Unreleased`

- 保留 `## Unreleased` 标题及原有版本线说明；删除占位行，添加按主题分组的小节（用 `###`），风格与
  `## 26.410.111` 一致（粗体关键词 + 简明要点）。
- 建议分组（可合并/调整命名，但内容不得漏）：
  1. STUN 合规与兼容：P1（严格 300/`--alternate-allow-anonymous`、RFC 5780、MI 后属性）、RFC 8489
     鉴权（MI-SHA256、单一完整性属性、nonce cookie/源 IP:port 绑定、bid-down、检查顺序、OpaqueString
     口径）、RFC SHOULD/边缘兼容（`--rfc3489-compat`、DTLS 无 cookie 500、属性长度/UTF-8 边界、
     `USERHASH`/MI-SHA256 边缘、已知偏离）。
  2. STUN 响应与安全监听：P2（`--fingerprint`、`--no-software-attribute`、TURN TLS/DTLS Binding 测试）、
     独立 STUN over TLS/DTLS（`--stun-tls-listen` / `--stun-dtls-listen`、ALPN、共享 cert/key 热载、
     条件指标）。
  3. 运维模式与 coturn 对等：`--allow-anonymous-stun`、`--no-stun`、`--no-udp` 及 env、启动校验、
     默认关闭与 `ignored`/DTLS 例外口径。
  4. 兼容性与升级注意：默认路径/响应字节/监听/指标不变；需要显式开关；鉴权 nonce 变更（升级后旧
     nonce 失效 → 401 重试）；RFC 3489 仅显式开关且仅限明文 UDP；coturn 映射说明。
  5. 发布/文档：Release 说明开场白修正、测试/门禁计数按实测（lean 418 / full 446、
     `check-docs --no-build` 23 markdown / 2 help / 63 flags / 20 metrics）。
- 不写内部任务编号/规划提交/归档记录，不重复 `.111` 已发布内容；不把用户未要求的新 flag 或不存在
  的变更写入。

### 3.2 发布流程文档

- `README.md` 发版章节第 1 段：
  - 当前：`Actions → Release preflight → Run workflow，version 填同一个号`。
  - 改为明确：**`version` 填当前 `Cargo.toml` 的版本（bump 之前，本次是 `26.410.111`）**；预检只读
    且不改版本，全绿后再用 `release-prep` 填目标版本（`26.411.100`），先 `dry_run=true` 看 diff，
    确认后 `dry_run=false`。保留「任何一段没绿就先修，别发」。
- `.trellis/spec/backend/release-artifacts.md`：
  - 「发版前只读预检」/「标准发版顺序」处补充版本输入语义：preflight 输入必须等于当前
    `Cargo.toml`；release-prep 输入必须是严格大于当前值的目标版本。
  - 错误矩阵增加/明确一条：`release-preflight` 传入 bump 后的目标新版本 → `check-version-pins` 因
    `version != Cargo.toml` 退 1（应先按当前版本跑预检，或用 prep 升级后再看结果——但标准顺序是
    bump 前预检，避免跳过对发布前代码的检查）。
- `.trellis/spec/guides/release-split-checklist.md`：
  - 「发版前」清单第 1 条明确 `preflight` 的 `version` = 当前 `Cargo.toml` 版本，`release-prep` 的
    `version` = 目标新版本且 `dry_run=true` 先预演、需显式确认才 `dry_run=false`。
- 只改文档描述，不改 workflow/脚本逻辑。

### 3.3 发布核对范围

- 检查所有 `26.410.111` 引用：区分「当前版本钉死点」（README 已发布版本、docs docker、k8s、compose、
  helm Chart/values，保持 `.111` 直到 prep）与「历史版本门槛」（`--alt-peer` 需 `26.410.111+`、
  Helm values 注释、contrib 文档/示例注释、docs nat-discovery）——后者是历史事实，**不要**改成
  `26.411.100+`。
- 检查新开关/count：`--allow-anonymous-stun`/`--no-stun`/`--no-udp`/`--rfc3489-compat`/`--fingerprint`/
  `--no-software-attribute`/`--stun-tls-listen`/`--stun-dtls-listen`/`--alternate-allow-anonymous`
  的 env 名、默认值与互斥说明；测试计数 418/446 与 `check-docs` 输出 23/2/63/20 一致。
- 不改 `Cargo.toml` / `Cargo.lock` / `check-version-pins` 的当前版本状态；不存在 `rstun-v26.411.100`
  tag（本地与远端）且 crates.io 404 的查询结果记入 `research/release-audit.md`。

## 4. 执行清单与验收记录

- `research/release-audit.md`：记录基线、自 `.111` 变更清单、tag/crate 占用查询、preflight 版本语义
  证据与发现的文档偏差。
- `research/release-checklist.md`：面向执行者的后续发版命令序列（preflight 当前版本 → prep 目标版本
  dry_run → 确认门 → prep `dry_run=false` → release/docs → tap → post-release-verify → 发版后补回
  `## Unreleased`），含失败逃生口与验收值（17 资产、签名、双架构 digest、crate、tap hash）。
- `research/verification.md`：本地门禁原始输出摘要、冷复核结论、提交后 CI/Docs/Schedule guard 结果。

## 5. 风险与回滚

- 风险：误改版本钉死点/把 `# Unreleased` 提前改名 → 正式 `release-prep` 失败或提前发布错误版本。
  防护：PRD 明确 out-of-scope，验收命令断言 `git diff` 不含 `Cargo.toml`/`Cargo.lock`/版本钉死点
  与 workflow/源码；冷复核逐项核对。
- 风险：文档继续写错 preflight 输入 → 下次发版在第一步假红/误判。防护：README + release-artifacts +
  release-split-checklist 三处一致更新，并以 workflow 脚本逻辑和上一版运行记录为证据。
- 回滚：只按显式文件清单 `git restore -- <files>`；禁止工作区级破坏命令。
