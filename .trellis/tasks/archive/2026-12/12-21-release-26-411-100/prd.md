# 准备 26.411.100 发布

## Goal

在不执行任何不可逆发版动作的前提下，把 `26.411.100` 的发布前准备做完并形成可复核的发布执行清单：
把自 `26.410.111` 以来的用户可见变更写入 `CHANGELOG.md` 的 `## Unreleased` 段，校正发布流程文档中
关于 preflight 版本输入的偏差，核对文档/计数/发布说明一致性，并运行本地只读门禁。

目标版本已由用户选定为 **`26.411.100`**（`Cargo.toml` 当前为 `26.410.111`，`26.411.100` 严格大于
当前值，且本地/远端均无同名 tag，crates.io 查询为 404）。

## Background

- `rstun-v26.410.111`（提交 `c1db73e`）之后完成了多项用户可见能力：P1 STUN 合规修复、P2 STUN 对等小项、
  RFC 8489 鉴权合规、独立 STUN over TLS/DTLS 与 ALPN、RFC SHOULD/边缘兼容、coturn 运维对等开关；
  同时补回了 `CHANGELOG.md` 的 `## Unreleased` 占位段并修正了 Release 说明开场白。
- 当前 `CHANGELOG.md` 的 `## Unreleased` 仍是占位注释，未记录上述变更；`release-prep` 会把它收口为
  `## 26.411.100`，因此必须在正式发版前填好。
- 核对上一版真实运行记录发现：`release-preflight.yml` 的输入 `version` 必须等于**当前** `Cargo.toml`
  版本（`check-version-pins.sh` 断言二者一致，preflight 只读、不 bump）；预检应在 bump 之前用当前
  `26.410.111` 跑，随后 `release-prep` 才把版本升到目标 `26.411.100`。README 中「`version` 填同一个号」
  的表述会误导为填目标版本，可能导致预检第一步失败。
- 正式发版动作（`release-prep` 的 `dry_run=false`、tag、GitHub Release、GHCR 镜像、crates.io 发布、
  Homebrew tap 同步、`post-release-verify`）不在本任务实施范围；它们需要后续单独明确确认。

## Requirements

### R1 发布内容汇总（`CHANGELOG.md` `## Unreleased`）

- 保留 `## Unreleased` 标题不动（由 `release-prep` 自动改成目标版本段），去掉占位注释，写入
  `26.411.100` 的用户可见变更：
  - P1 STUN 合规修复（严格 300 / `--alternate-allow-anonymous`、RFC 5780 `MAPPED-ADDRESS` 与
    无 plan `CHANGE-REQUEST` 420、TCP 四地址、MI 后属性忽略等）；
  - P2 STUN 对等小项（`--fingerprint` / `--no-software-attribute` 及 env、TURN TLS/DTLS Binding 测试）；
  - RFC 8489 鉴权合规（短期 `MI-SHA256`、单一完整性属性、nonce cookie/安全特性位/IP:port 绑定、
    bid-down、检查顺序、OpaqueString 文档口径等）；
  - 独立 STUN over TLS/DTLS listener（`--stun-tls-listen` / `--stun-dtls-listen`、共享 cert/key 与
    热载、ALPN `stun.nat-discovery` / `stun.turn`、条件指标）；
  - RFC SHOULD/边缘兼容（`--rfc3489-compat`、DTLS 无 cookie 500、认证属性长度/UTF-8 边界、
    `USERHASH`/MI-SHA256 边缘、已知偏离登记）；
  - coturn 运维对等（`--allow-anonymous-stun` / `--no-stun` / `--no-udp` 及 env、互斥校验与语义）；
  - 发布说明开场白修正（Release 说明改为 STUN/TURN 与 RFC 5780 `--alt-listen`/`--alt-peer` 联邦口径）。
- 写清兼容性与升级注意：所有新行为默认关闭/默认路径响应字节冻结；需要显式开关的项列明 flag/env；
  鉴权 nonce 升级后旧 nonce 失效并要求 401 重试；不兼容的集群/内部协议变更有明确说明（若本版无则写无）。
- 条目按功能分组，简洁可读，不把内部任务规划/归档提交或纯 `.trellis` 记录写进 changelog；不重复
  `26.410.111` 已发布段落内容。
- 同步核对测试/门禁计数（当前 lean **418**、full **446**；`check-docs --no-build` 输出
  23 markdown / 2 help 片段 / 63 flags / 20 metrics；若实际校验不同则按实测更新或保持文档既定口径）。

### R2 发布流程文档校正

- 修正 `README.md` 发版章节中关于 `Release preflight` 的 `version` 输入说明：明确它必须等于**当前**
  `Cargo.toml` 版本（bump 之前的值，本次为 `26.410.111`）；`release-prep` 才接收严格大于当前值的
  目标版本（本次为 `26.411.100`），并保留 `dry_run=true` 预演 → 明确确认后才 `dry_run=false` 的顺序。
- 同步 `.trellis/spec/backend/release-artifacts.md` 与 `.trellis/spec/guides/release-split-checklist.md`
  的版本输入/顺序描述，避免同一处矛盾继续误导后续发布。
- 不改 `.github/workflows/release-preflight.yml` / `release-prep.yml` / `release.yml` 的逻辑、输入或权限；
  不改变现有 preflight 只读承诺与 release-prep 版本单调/tag 防重语义。

### R3 发布执行清单（只出清单，不执行）

- 在任务 `research/release-checklist.md` 记录 `26.411.100` 的后续正式发布步骤、命令与门槛，至少包括：
  - 本地只读门禁与独立复核；
  - `release-preflight`：在 bump 前对当前 `Cargo.toml` 版本 `26.410.111` 运行只读预检并等待全绿；
  - `release-prep`：先 `dry_run=true` 填目标 `26.411.100`，核对 9 个文件 diff（`Cargo.toml`/`Cargo.lock`/
    `CHANGELOG.md`/README/docs docker/contrib k8s/compose/helm 两处）及将发生的 commit/tag/dispatch；
  - 明确的**高风险确认门**：只有用户另行显式确认后才可 `dry_run=false`（会 push commit/tag、触发
    release.yml 与 docs.yml，并自动发布 crates.io）；
  - release 完成后的 tap 同步、`post-release-verify`（`version=26.411.100`，签名与 tap 默认要求）、
    14/17 资产与镜像 digest/签名的验收口径，以及发版后补回 `## Unreleased` 的收尾事项。
- 清单注明失败/逃生口：若 dispatch 失败但 tag 已存在，不重跑 prep，直接按 tag 手工触发 `release.yml`；
  不移动已发布 tag；失败后不自动回退。

### R4 核对与验证

- 核对 `docs/book/src/{cli,protocol,auth,turn,faq,nat-discovery,rate-limit}.md`、`README.md`、
  `docs/interop-matrix.md`、`contrib/README.md`、`contrib/k8s/*.yaml`、`contrib/docker/compose*.yaml`
  与当前实现/测试计数一致；重点检查新开关默认值、env 名、coturn 对照、版本门槛
  （`26.410.111+` 是已发布联邦门槛，不误改为 `26.411.100+`）与 `docs/book/src/docker.md` 等版本钉死点。
- 本地只读门禁：`bash script/ci/check-version-pins.sh`、`bash script/ci/check-docs.sh --no-build`、
  `bash script/ci/check-workflows.sh`、`bash script/ci/check-examples.sh`、`bash script/ci/check-helm.sh`
  （环境缺 helm 时按脚本规则处理并记录）、`git diff --check`；如修改仅限文档/CHANGELOG，不要求重新跑
  全量 lab/构建，但需确保发布预检清单会覆盖它们。
- 独立冷复核（只读挑错）检查 changelog 是否漏项/错写默认值/错写版本输入，文档校正是否与 workflow
  实际断言一致，直至无阻塞项；验证证据落盘 `research/verification.md`。

## Out of Scope

- 不修改 `Cargo.toml`、`Cargo.lock`、6 处版本钉死点（保持 `26.410.111`），不把 `## Unreleased` 改成
  `## 26.411.100`；这些由后续正式 `release-prep` 完成。
- 不执行 `release-prep` / `release-preflight` / `release.yml` / `docs.yml` / `publish-crates.yml` /
  `post-release-verify.yml` 的 dispatch，不打 tag、不创建 GitHub Release、不推镜像、不发布 crate、
  不改 Homebrew tap、不改已发布 `.111` 资产。
- 不改 `src/**` 运行时行为、不新增/变更协议语义、不新增依赖、不改 workflow 逻辑、不改历史 changelog
  段落、不改已归档任务内容。

## Acceptance Criteria

- [x] `CHANGELOG.md` 的 `## Unreleased` 已替换占位内容，完整覆盖自 `26.410.111` 以来上述用户可见变更
      （P1/P2/RFC 8489/独立 STUN TLS-DTLS/RFC SHOULD 与边缘兼容/coturn 运维对等/Release 说明修正），
      含默认冻结与升级注意，无重复 `.111` 已发布段落。
- [x] `README.md`、`.trellis/spec/backend/release-artifacts.md`、
      `.trellis/spec/guides/release-split-checklist.md` 对 preflight（当前版本）→ prep（目标新版本，
      默认 dry_run）→ 正式发布的输入与顺序表述一致，不再出现「preflight 填目标新版本」的误导。
- [x] `research/release-checklist.md` 给出 `26.411.100` 的完整后续发版命令、验收口径与独立高风险确认门；
      任务实施阶段没有执行任何 tag/publish/release 动作。
- [x] 文档核对无版本门槛/count/开关名/默认值/链接漂移；`check-version-pins`、`check-docs --no-build`、
      `check-workflows`、`check-examples`、`check-helm`（或记录跳过条件）、`git diff --check` 有原始证据。
- [x] 工作区 diff 只包含本任务相关的 `CHANGELOG.md`、发布流程文档/规格与任务文档（可按需包含纯文档
      修正）；`Cargo.toml`、`Cargo.lock`、6 处版本钉死点、workflow 与源码均未改动。
- [x] 独立冷复核无 Blocking/Should-fix，验证记录写入 `research/verification.md`；提交/推送后 CI 与文档
      检查成功（Docs 按 paths 契约评估），归档任务。
