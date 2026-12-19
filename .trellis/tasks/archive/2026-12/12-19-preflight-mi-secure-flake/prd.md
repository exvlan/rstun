# 加固 preflight 多实例 TLS/DTLS 就绪等待

## Goal

消除 `release-preflight` 的 `TURN acceptance (full --tls --dtls)` 中
`multi-instance-tls` / `multi-instance-dtls` 偶发 `instances did not become healthy`
的假红（2026-12-19 发布 `26.410.110` 时 run `50501645407` attempt 1/2 连续复现；
同一命令本地全绿，新 run `50503297194` 全绿），并让未来复发时能直接从
Actions 日志/artifact 定位实例启动失败原因。

## Requirements

- 多实例就绪等待：`wait_health_at` 的默认等待预算从 5 s 提高（≥15 s），
  `run_mi_secure` 失败信息指出哪个端点（`127.0.0.1` / `127.0.0.2`）未就绪，
  并打印两个实例日志尾部（已有 `dump_log_tail`，保留并在超时路径生效）。
- preflight 失败可观测：`release-preflight.yml` 在 `TURN acceptance`（lean/full）
  任一失败时上传 `/tmp/opencode/rstun-turn/logs` artifact（沿用仓库固定的
  `actions/upload-artifact` SHA），否则 CI 失败后日志随 runner 销毁无法复核。
- 不改变被测行为/断言语义；不弱化任何既有断言。
- 多实例 TLS/DTLS 跨实例（`*-cross`）断言确定性：LB 上游源端口固定取自 owner-B ring 端口池
  （UDP/TCP LB `--source-port` 可重复），不再依赖 OS 临时端口随机落 B；避免
  `multi-instance-dtls-cross — no allocation landed on the other instance` 假红
  （preflight run `50508018216`）。
- 集群单测共享端口勿依赖重复 `bind(0)` 探测：`shared_loopback_port` 改为在
  20000–32000 显式扫描（同时占住双 IP 的 UDP+TCP 四把绑定，轮转起点），
  避免 Windows CI `cluster_control_*` / `cluster_does_not_*` 在瞬时端口冲突窗口
  连续 64 次重试全败（CI run `50509116945`）。

## Acceptance Criteria

- [x] `bash -n script/lab/rstun-turn.sh` 通过；本地 `--tls --dtls` 全绿。
- [x] 本地构造一个 healthy 失败场景（或单测脚本逻辑）能看到
  `unhealthy=...` + 实例日志尾部输出。
- [x] `release-preflight.yml` YAML 可解析，失败上传 step 仅在
  `turn_lean` / `turn_full` outcome 为 `failure` 时触发。
- [x] `.trellis/spec/backend/quality-gates.md` 记录 15 s 就绪预算与失败 artifact。
- [x] 跨实例 TLS/DTLS 测试使用 owner-B 源端口池（本地 3 轮全绿，B 侧 bytes 确定性 >0）。
- [x] 本地/CI 验收命令全绿；随后在 preflight 上复核。证据见 `research/verification.md`。
