# 执行计划：RFC 5780 跨实例联邦（`--alt-peer`）

## 0. 评审门

- 当前为 `planning`；需评审 `prd.md` / `design.md` 后由用户确认 `task.py start` 才进入实现。
- 设计中的待确认点（见 `design.md` §7）：HELLO v4 全组重启、联邦启用时全员握手可达、
  `--alt-port` 必须显式、`--alt-peer` 命名；如评审调整，先改设计再开工。

## 1. 实施步骤（建议顺序）

1. **CLI / config**：
   - `Args` 增加 `--alt-peer <ID>`；`ops.rs` env 映射同步；`build_cluster` 校验互斥
     （`--cluster-listen` + `--alt-listen`/单独 `--alt-port` 拒绝）、`--alt-peer` 需要
     `--cluster-listen` + 显式 `--alt-port` + 非空 `--cluster-secret`、目标成员存在且非自指、
     端口冲突检查；单实例路径不改。
   - `cluster::Config` 增加联邦配置字段（own alt_peer、alt_port、listen_ipv4）。
2. **HELLO v4 与环校验**：
   - `Hello` 扩展 10 字节 + `HELLO_VERSION=4`；encode/decode 严格长度；`hello()` 构造；
   - `Cluster::handshake` 收集 peer Hello（启用联邦时要求全员可达）；
   - 新增环校验（置换双射、alt_port 一致、IP 唯一/非通配、目标参与、非启用成员约束）与单测；
   - `peer_hellos` 缓存与重连校验；`verify_hello` 兼容既有单测。
3. **本地绑定与 context**：
   - 联邦启用时追加绑定 `listen_ipv4:alt_port`（仅 UDP，STUN-only，不进入 turn.handle）；
     `--tcp` 下联邦成员 TCP Binding 不输出 RFC 5780 属性；
   - `ServerContext` 增加 `Local(Plan)` / `Federated(ClusterPlan)` / `None`；实现 §4.2 的
     local 角色表、`addresses`、翻转路由纯函数；
   - 启动顺序：`Cluster::bind` → `handshake` → 构造联邦 plan → `cluster.start`；同步调整测试
     夹具（`start_cluster_pair` 等）不破坏现有行为。
4. **远端发射**：
   - `cluster::FrameType::EmitBinding = 0x0D`；`Cluster::emit_binding` 请求/应答；
   - 对端校验（peer 身份、目标必须是本实例联邦 plan socket、STUN Binding 成功+
     RESPONSE-ORIGIN==target、大小上限、编码端点）并 `send_to`；错误/超时回状态；
   - `Decision` / `respond_to_datagram` 支持远端路由：成功计 answered；失败本地回
     `500 Server Error` 并 warn；保持反射防护估算覆盖远端响应。
5. **文档与 CHANGELOG**：
   - `docs/book/src/nat-discovery.md`（新拓扑/CLI/四地址示例/部署注意/healthz +1/防火墙）、
     `docs/book/src/turn.md`、`docs/book/src/cli.md`、README、`.trellis/spec/backend/turn.md`；
   - `CHANGELOG.md` `## Unreleased`：HELLO v4 升级注意、`--alt-peer` 新能力、失败语义。
6. **测试**：按 `design.md` §6 补单测 + lab（2 实例互指、3 实例环、对端关闭 500、TURN/单实例
   回归）；必要时新增 lab 项名并加入 `release-preflight` 默认覆盖（不改变既有项断言）。

## 2. 验证命令

```bash
cargo fmt --all -- --check
cargo test --no-default-features
cargo test --all-features
bash script/ci/check-docs.sh --no-build
bash script/lab/rstun-turn.sh --only multi-instance-udp        # 回归
bash script/lab/rstun-turn.sh --only <new-rfc5780-item>        # 新用例，2/3 实例
bash script/lab/rstun-interop.sh                               # 单实例 RFC 5780 interop 回归
# CI：Linux/macOS/Windows；full/lean；preflight（发布前）
```

还需要：
- `git diff --stat` 复核无无关文件；默认 `frozen` 3×17 字节不变；
- 文档/CHANGELOG/HELLO 版本说明评审；
- 若涉及发布：按流程走 release-preflight → release-prep → release → post-release-verify，
  并在 release note 写明集群 `HELLO_VERSION=4`（全组重启）与 `--alt-peer` 用法。

## 3. 回滚与风险控制

- 单个 feature branch/worktree 实施（涉及多文件 + 协议变更；开工前确认 `git status` 干净）；
- 按显式文件清单回退（禁止 `git restore .` / `reset --hard`）；
- 回滚边界：移除联邦配置/代码即恢复 v3 HELLO 与单实例行为；不涉及数据迁移；
- 安全复核重点：新帧只能从本实例联邦 plan socket 发射且只发合法 Binding 成功响应；
  无 secret 不得启用；错误路径不泄露/不静默丢。

## 4. 完成标准

- PRD Acceptance Criteria 全部勾选；
- 单测/lab/CI 全绿，文档/CHANGELOG/规范同步，任务归档前证据记录在任务 `research/`。
