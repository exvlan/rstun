# 验证与根因记录

## 线索 1：multi-instance-tls/dtls 健康等待超时（首轮）

- 旧失败 run `50501645407`（attempt 1/2）在 runner 销毁后无实例日志；本地同命令 10/10 通过，
  加诊断后新 run `50503297194` 全绿。根因未复现，按启动/端口抖动加固：
  - `wait_health_at` 默认预算 5 s → 15 s（`150 × 100 ms`）。
  - `run_mi_secure` 健康失败打印未就绪端点 `unhealthy=...`，并保留 `dump_log_tail` 输出两实例日志尾部。
  - `release-preflight.yml` 在 `turn_lean`/`turn_full` outcome 为 `failure` 时上传
    `/tmp/opencode/rstun-turn/logs` 为 `turn-lab-logs-<run_id>-<attempt>`（7 天）。
  - 本地构造 127.0.0.1:health 端口占用场景，确认输出 `unhealthy=127.0.0.1:35101` 与两实例日志尾部
    （`Address already in use`）。

## 线索 2：multi-instance-dtls-cross 假红（artifact 定位）

- run `50508018216` 失败后下载 artifact，`multi-instance-dtls-uclient.log` 显示 5 个 allocation
  中仅 1 个 owner-B（127.0.0.2），且 B 侧 counters `bytes_in=0 bytes_out=0`：LB 上游随机临时端口
  落 A，导致 B 上只有空 allocation，跨实例 active 断言假红。
- 加固：`mi_owner_b_ports` 预计算 owner-B ring 源端口池；UDP/TCP fake LB `--source-port` 改为可重复
  端口池（顺序取用、绑定失败续试、耗尽才回退 ephemeral）；`run_mi_secure` 的 TLS/DTLS 跨实例循环
  统一使用该端口池。本地 3 轮 `--no-build --tls --dtls` 全绿且 B 侧 bytes 确定性 > 0。
- 复核：run `50509120034`（commit `229dcf6`）preflight success。

## 线索 3：Windows CI 单测共享回环端口探测抖动

- run `50509116945`（commit `229dcf6`）Windows `--all-features` 中
  `cluster_control_requests_reach_the_owner_from_any_instance` 与
  `cluster_does_not_forward_non_turn_frames` 在 `shared_loopback_port` panic
  `no loopback port free ...`；两用例 14 ms 内连续失败，相邻集群用例 2 ms 后即通过。
- 加固：`shared_loopback_port` 改为 20000–32000 显式轮转扫描，并同时占住 `127.0.0.1`/`127.0.0.2`
  的 UDP+TCP 四把绑定；`shared_loopback_tcp_port` 合并到同一助手。

## 最终验收

- 本地：`bash -n script/lab/rstun-turn.sh`、YAML 解析、`py_compile`、`cargo fmt --check`、
  `cargo test --no-default-features`（309 passed）、`cargo test --all-features`（318 passed）、
  `bash script/lab/rstun-turn.sh --no-build --tls --dtls`（10 passed / 0 failed）。
- CI run `50509914088`（commit `341f2b5`）：全绿（ubuntu/macos/windows、packaging、helm、coverage、deny 等）。
- Preflight run `50509917181`（commit `341f2b5`, version `26.410.110`）：success。
- 提交：`49934de`、`229dcf6`、`341f2b5`。
