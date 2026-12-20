# 执行计划：同步多实例/RFC 6062 说明与 Cargo 注释

1. `SECURITY.md` 多实例条目：区分默认单进程 vs `--cluster-listen` 集群归属/转发；保留
   allocation 不复制/不持久化、共享 secret、nonce/REST 无状态。
2. `docs/book/src/protocol.md`：
   - 「TURN 侧能做的都已经做了」清单补 RFC 6062 双向（`--turn-tcp-relay`，默认关）；
   - 从「未实现（有意）」删除 RFC 6062 条目；
   - 多实例条目按 `--cluster-listen` 现状改写并链接 `turn.md#多实例--cluster-listen-等`。
3. `docs/book/src/turn.md` 部署注意多实例条目：补集群模式与非集群模式的分流说明。
4. `Cargo.toml` 注释：
   - 头部 lean/full 未 strip 体积改为 4.66 / 9.13 MB；
   - 鉴权直接依赖说明补 unix `libc`（5 → 9，再加 libc 共 10；Windows 9）；
   - 依赖树行数 89 → 87。
5. 验证：grep 旧说法/旧值；`git diff` 核对 Cargo.toml 仅注释且 version 未变、Cargo.lock 无 diff；
   `bash script/ci/check-docs.sh --no-build`、`check-workflows.sh`、`check-examples.sh`、
   `check-version-pins.sh`、`git diff --check`、PyYAML/TOML 解析；冷复核；提交推送；等 CI/Docs 全绿；
   归档并等归档 CI 全绿。
