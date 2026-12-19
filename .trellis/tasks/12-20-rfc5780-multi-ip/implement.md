# 执行计划：RFC 5780 多 IP / 多实例评估

## 本次评估（已完成，planning 阶段）

1. [x] 审计 `src/rfc5780.rs`、`src/main.rs`（`resolve_listen` / `bind` / `build_cluster` /
   `ServerContext::addresses`）、`src/cluster.rs`（`Hello` / `owner_local`）与文档/spec。
2. [x] 本地复现：
   - 每成员双 IP 集群组合可启动（记录 listeners/RFC 5780 enabled 日志）；
   - 共享 IP 形态 `--alt-listen` 指向另一成员 IP 在 bind 阶段失败（记录原始错误）。
3. [x] 产出拓扑矩阵、方案 A/B/C/D 对比与推荐（见 `design.md`）及证据（`research/assessment.md`）。
4. [x] 整理后续实施验收点与回滚/发布注意（`design.md` §5）。

**评审门**：任务保持 `planning`；本评估仅产出文档，不进入 `in_progress`，不修改产品代码。

## 若批准实施推荐方案 A（待授权后执行，不在本次自动开始）

1. `src/main.rs::build_cluster`：新增 `--alt-listen` / `--alt-port` 与 `--cluster-listen`
   互斥校验与可操作错误信息；补单测（有/无 alt 的组合）。
2. 文档同步：`docs/book/src/nat-discovery.md`（拓扑矩阵 + 多实例约束）、
   `docs/book/src/turn.md`、`docs/book/src/cli.md`、`.trellis/spec/backend/turn.md`、
   `CHANGELOG.md` `## Unreleased`。
3. 验证：
   - `cargo fmt --all -- --check`
   - `cargo test --no-default-features`
   - `cargo test --all-features`
   - `bash script/ci/check-docs.sh --no-build`
   - 手工确认 `--cluster-listen` + `--alt-listen` 启动即报明确错误；单实例 RFC 5780 lab/interop
     回归不变。
4. 提交与发布：单个 commit；无协议/依赖/`HELLO_VERSION` 变化；按已定口径并入下个版本。

**回滚点**：仅 `build_cluster` 校验 + 文档，单 commit 可显式文件清单回退；不影响运行时
默认路径。

## 备选后续（需另立任务/额外授权）

- 方案 B（每成员双 IP 集群正式化）：需先确认 `alt_port` 集群一致性、TURN 在 plan/alt 端口
  的语义、双 IP 下 `owner_local` relay IP 契约，并评估是否升级 `HELLO_VERSION`。
- 方案 C（跨实例发射联邦）：按 `design.md` §6 的边界逐项设计与安全评审后再排期。
- 方案 D（运维）：无需本仓代码改动；若 EXVlan 后续需要，仅提供部署建议与文档。
