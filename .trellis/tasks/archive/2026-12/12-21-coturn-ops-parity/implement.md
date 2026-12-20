# 执行计划：coturn 运维对等（secure-stun / --no-stun 等）

顺序：CLI/env/启动校验 → 运行时匿名 Binding + 反射估算 → `--no-stun` 各传输与 DTLS 例外 →
`--no-udp` 绑定 → 测试 → 文档/规格/README → 全量门禁、冷复核、提交归档。
开工前状态：`planning`；须 review 通过并 `task.py start` 后才改代码。

## 0. 开工准备

- [x] review 通过后 `python3 ./.trellis/scripts/task.py start coturn-ops-parity`（确认当前
      `git status --short` 只含任务自身未提交变更；`main` 为 base 分支时归档用
      `--skip-branch-validation`）。
- [x] 读 `prd.md` / `design.md`、`implement.jsonl` 所列规格与 coturn 研究；只改任务相关文件；
      不新增运行期依赖；不触碰默认路径/P1/P2/RFC8489/安全监听/TURN 语义/workflow/CHANGELOG。
- [x] 提交只显式 `git add -- <paths>`；禁止工作区级破坏操作。

## 1. CLI / env / 启动校验

- [x] `src/main.rs` `Args` 增加 `allow_anonymous_stun`、`no_stun`、`no_udp` 三个 `#[arg(long)]`
      与清晰 help（含互斥/依赖说明）。
- [x] `src/ops.rs` `ENV_FLAGS` 增加三个 `EnvKind::Switch` 项，`overlay!` 同步；补 env 映射/CLI
      优先/空值/开关值测试。
- [x] 新增 `validate_mode_switches(&Args)` 并在 `run` 绑定前调用（位于 `validate_alternate` /
      `validate_rfc3489_compat` 之后、`validate_secure_listeners` 之前），实现：
      - `--allow-anonymous-stun` 需 `--turn`；拒绝 `--no-stun` 与 `--alternate-server` /
        `--alternate-allow-anonymous`；
      - `--no-stun` 需 `--turn`；拒绝 `--allow-anonymous-stun`、`--rfc3489-compat`、
        `--stun-tls-listen`、`--stun-dtls-listen`、`--alternate-server`、
        `--alternate-allow-anonymous`、`--alt-listen`/`--alt-peer`/`--alt-port`、
        `--mapped-address`、`--no-software-attribute`、`--check-fingerprint`、`--fingerprint`、
        `--reflect-min-request`、`--reflect-ratio`；
      - `--no-udp` 拒绝 `--rfc3489-compat`、`--alt-listen`/`--alt-peer`/`--alt-port`；必须有
        `--tcp` 或任一 TURN/STUN TLS/DTLS 监听；允许显式 DTLS 监听。
- [x] 校验测试矩阵覆盖允许/拒绝与错误关键字；至少一组验证校验先于绑定（不占用端口）。
- [x] `run` 启动日志在开关开启时打印三条明确 info 日志（design §3.3）。

## 2. 运行时：匿名 Binding 与 TURN-only

- [x] `ServerContext` 增加 `allow_anonymous_stun`、`no_stun`（`Default=false`），`run` 从
      `args` 赋值；补齐测试中未用 `..Default` 的 `ServerContext` 字面量。
- [x] 增加 `binding_requires_auth()`（`auth.is_some() && !allow_anonymous_stun`）。
      - `decide` 的 `identity` 按该 helper 决定是否走 `auth.verify`；授权默认路径不变。
      - `reflect_guard` 的 `integrity_reserve` / `challenge_len` 估算按该 helper 调整（匿名模式
        不按 401 高估）。
      - `--allow-anonymous-stun` 下任何 Binding（含错/伪造凭据属性）匿名未签名 200；TURN
        `handle_request` 继续使用 `context.auth`，不改。
- [x] `decide` 在 Binding Request 且 `no_stun` 时返回 `Decision::Ignore`（位于 method 检查后、
      alternate/鉴权前）；`serve_turn_dtls_connection` 的 cookieless Request 分支对
      `no_stun && method == BINDING_METHOD` 改 `count_ignored` 不发 500，cookieless TURN 方法仍
      发 500。
- [x] 确认 `serve_udp`、`serve_tcp_turn`/`stream_turn_loop`、`serve_turn_tls`、
      `serve_turn_dtls_connection` 的 TURN 先分发结构无需改动；Binding 忽略后 stream 循环继续。
- [x] 统计：`ignored` 计数与退出日志口径写清；无新指标。

## 3. `--no-udp` 绑定

- [x] 修改 `bind` 增加 `udp_enabled: bool`（或等价参数），为 false 时跳过普通 UDP socket 绑定，
      TCP 逻辑不变；`run` 传 `!args.no_udp`。
- [x] 确认 `Bound.udp` 为空时不创建任何 `serve_udp` 任务、`/healthz` listener 数与实际一致；
      安全监听/TURN 中继内部 UDP socket 不受影响。
- [x] 测试：`bind(..., udp=false, tcp=true)` 仅绑定 TCP；`--no-udp` + 安全监听（full）不占普通
      UDP/TCP；默认仍绑定 UDP；真实端口未被 UDP 占用的断言。

## 4. 真实连接与回归测试

- [x] 匿名 Binding：明文 UDP + TURN 下匿名/错凭据 Binding 200 未签名、TURN Allocate 仍
      401→合法成功、auth 计数不增长；反射/限速仍生效；full 下 TURN TLS 与 TURN DTLS（或独立
      安全监听）至少各一条真实握手测试确认共享路径。
- [x] `--no-stun`：真实 UDP、TCP stream、full TURN TLS/DTLS：
      - Binding 无响应且计 `ignored`；TCP/TLS/DTLS 连接保持，后续 TURN Allocate 仍得到 401/成功；
      - TURN DTLS 无 cookie Binding 不发 500、无 cookie Allocate 仍 500；
      - malformed 计数不变；TURN 功能不回归。
- [x] `--no-udp`：真实启动/绑定验证端口未绑 UDP、TCP/安全监听正常工作；启动校验失败用例。
- [x] 默认路径冻结/既有 P1/P2/RFC8489/安全监听/TURN 全套回归；必要时同步既有测试 fixture。

## 5. 文档、规格与 README

- [x] `docs/book/src/cli.md`：重生成 `rstun --help` 与 `rstun server --help` 片段；补三个开关/
      env/互斥/与 coturn 对应关系。
- [x] `docs/book/src/{auth,protocol,turn,faq}.md`：
      - 默认保护 Binding 等价 `--secure-stun`，`--allow-anonymous-stun` 匿名语义与 TURN 不变；
      - `--no-stun` 各传输行为/DTLS cookieless 例外/`ignored` 口径；
      - `--no-udp` 只关普通 UDP、显式 DTLS 保留、需其他入口；
      - coturn 对照表补 `--secure-stun`/`--no-stun`/`--no-udp` 与 `--no-tcp`/`--no-tls`/
        `--no-dtls`/`--stun-only` 的对应说明（后者为不传 opt-in flag / 不传 `--turn`）。
- [x] `README.md`：摘要/协议开关/env/测试覆盖与计数（按实际 `cargo test` 更新）。
- [x] `.trellis/spec/backend/{auth,turn,ops,abuse-guard,index,quality-gates}.md` 同步契约、
      flags/env、统计口径与 Required Tests。
- [x] `bash script/ci/check-docs.sh --no-build` 通过（不绕过 allowlist）。

## 6. 门禁、复核与归档

- [x] 全量验证：
      `cargo fmt --check`、`cargo clippy --all-targets --all-features -- -D warnings`（并确认
      lean/`--features tls` 无警告）、`cargo test`、`cargo test --all-features`、
      `bash script/ci/check-docs.sh --no-build`、`git diff --check`。
- [x] 回归 lab：`rstun-interop.sh probe/auth --no-build`、`rstun-abuse.sh --no-build`、
      `rstun-turn.sh --tls --dtls`；记录原始摘要。
- [x] 独立冷复核（fresh `trellis-check`）：只读挑错 + 亲自跑验收；发现项退回实现修复，复核至
      `0 Blocking / 0 Should-fix / 0 Nit`。
- [x] 写 `research/verification.md`，更新 PRD/implement 勾选，显式文件清单提交实现与验证文档，
      推送 `main`，等 CI/Docs/Schedule guard 成功；`task.py archive coturn-ops-parity
      --skip-branch-validation`，推送并验证归档 CI/Schedule guard 与 `HEAD=origin/main`。
- [x] 回滚按显式文件清单（`git restore -- <files...>`），禁止工作区级破坏命令。

## 验证命令清单

```bash
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo clippy --all-targets -- -D warnings
cargo clippy --all-targets --features tls -- -D warnings
cargo test
cargo test --all-features
bash script/ci/check-docs.sh --no-build
git diff --check
bash script/lab/rstun-interop.sh probe --no-build
bash script/lab/rstun-interop.sh auth --no-build
bash script/lab/rstun-abuse.sh --no-build
bash script/lab/rstun-turn.sh --tls --dtls
```
