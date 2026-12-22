# 验证记录：修复发布预检的测试与 lab 漂移

- 日期：2026-12-22 / 2026-12-23
- 任务：`.trellis/tasks/12-22-preflight-lab-drift-fix`
- 基线：`HEAD=origin/main=9e6a34f`
- 目标：修复 `release-preflight`（输入当前版本 `26.410.111`）的测试/lab 漂移；不改运行期协议、不 bump/打 tag/发布。

## 1. 改动范围

仅测试夹具、lab 脚本、文档/规格与任务记录，共 7 个跟踪文件：

- `script/lab/rstun-turn-probe.py`：`build_request(..., nonce=...)` + `_bind_data_connection`，数据连接 `ConnectionBind` 的 401 重挑战 nonce 只保留在局部，不覆盖控制连接 `probe.nonce`；两条 RFC 6062 流程共用该逻辑。
- `script/lab/rstun-turn.sh`
  - `FROZEN_BASE` 默认值 `cad4fa2` → `231bdaa`（P1 CHANGE-REQUEST 420 变更之后），同步注释；
  - `run_tcp_relay_passive` 移除过期的 `turnutils_uclient -P/-T` 判据与字节指标断言，保留探针断言数 ≥14 与 relay listener 清理断言。
- `test/interop/pion/main.go`、`test/interop/webrtc-stun/src/main.rs`：PADDING 响应增长上界 `+64` → `+76`（补 P1 新增 `MAPPED-ADDRESS` 12B；实测当前 +68、余 8B），保留回显与放大防护断言。
- `README.md`、`docs/book/src/turn.md`、`.trellis/spec/backend/turn.md`：同步 frozen 基线与 coturn 4.6.1 `uclient -T/-P` 在新建 TCP 数据连接复用控制 nonce、遇源端口绑定 401 挂起/刷日志的限制；验收改由 Python 探针覆盖两半。

未修改 `src/**`、`.github/workflows/**`、`Cargo.toml`、`Cargo.lock`、版本钉死点、CHANGELOG 历史条目或已归档任务。

## 2. 根因与第四处漂移

见 `research/diagnosis.md`：

1. 探针跨连接覆盖 nonce，控制连接 `Refresh(LIFETIME=0)` 被 401 拒绝（5 项 TCP relay + coturn 对比失败）。
2. pion/webrtc-stun PADDING 上界未计入 RFC 5780 `MAPPED-ADDRESS` 固定 +12B。
3. `frozen` 默认基线 `cad4fa2` 早于 P1 的 `420 + UNKNOWN-ATTRIBUTES(0x0003)` 有意变更。
4. 探针修好后暴露：coturn 4.6.1 `turnutils_uclient -P/-T` 在新建 TCP 数据连接复用控制 nonce，rstun 按 RFC 8489 源 `IP:port` 绑定回 401 且保留连接可重试，但 uclient 不重试，打印 `connection bind error 0` 后挂起/循环刷日志（曾写出约 52 GiB 日志，撑满根分区；已止损、终止进程并删除该临时日志）。不改运行期 nonce 绑定，改为探针判据。

## 3. 本地验证（最终轮原始输出摘要）

```text
$ python3 -m py_compile script/lab/rstun-turn-probe.py
EXIT 0

$ bash -n script/lab/rstun-turn.sh
EXIT 0

$ git diff --check
EXIT 0

$ bash script/ci/check-docs.sh --no-build
check-docs: 扫描 23 个 markdown（含 contrib/README.md、含 script/lab/README.md）、2 个 help 片段、63 个 flag、20 个指标
✓ 文档与实现一致（help 片段 / 参数名 / 指标名 / 链接）
EXIT 0

$ bash script/lab/rstun-interop.sh --item pion,webrtc-stun
通过 15 项：pion/{basic,ice,unknown,padding,response-port,tcp,rfc5780}
         webrtc-stun/{basic,ice,unknown,padding,response-port,tcp,rfc5780,ipv6}
全绿
EXIT 0

$ timeout ... bash script/lab/rstun-turn.sh --only tcprelay
ok: tcprelay 11 assertions, no TCP relay listener left in 49700-49799
EXIT 0

$ timeout ... bash script/lab/rstun-turn.sh --only tcp-relay-passive
ok: tcp-relay-passive 14 probe assertions; no TCP relay listener left in 49700-49799
EXIT 0

$ timeout ... bash script/lab/rstun-turn.sh --only multi-instance-tcp-relay
ok: multi-instance-tcp-relay 8 outbound RFC 6062 attempts through the LB
ok: multi-instance-tcp-relay-passive 14 passive assertions
ok: multi-instance-tcp-relay-cross 5 cross-instance RFC 6062 runs
ok: multi-instance-tcp-relay-release / cleanup
passed: 6 failed: 0 skipped: 0
EXIT 0

$ timeout ... bash script/lab/rstun-turn.sh --only frozen
ok: frozen 3 configurations × 17 requests byte-identical to 231bdaa
EXIT 0

$ timeout ... bash script/lab/rstun-turn.sh --only coturn
coturn comparison: relay/tcp-relay/wrong-user/REST identical; uclient exit=0 (both);
TLS/DTLS ok (both); lifecycle intentional differences only (437 vs coturn lenient)
ok: coturn relay/tcp-relay/lifecycle/441 identical; TLS+DTLS relays ok on both; REST behaviour identical
EXIT 0
```

附加实测：当前 `target/debug/rstun`（`26.410.111`）带 `--alt-listen` 的 PADDING 请求 224B → 响应 292B（+68；属性 XOR 12 + MAPPED-ADDRESS 12 + SOFTWARE 20 + RESPONSE-ORIGIN 12 + OTHER-ADDRESS 12），PADDING 回显 200B 未放大；`+76` 上界余 8B。

## 4. 独立冷复核

- 复核者：独立 `trellis-check` 只读子代理（不改文件、不做 git 写操作）。
- 结论：**0 Blocking / 0 Should-fix / 2 Nit**。
  - Nit 1：诊断/注释中 PADDING 字节口径写 +60/+72、4B 余量，实测为 +68（292B）、余 8B → 已统一修正诊断、设计、PRD、实施计划与两处测试注释/失败文案。
  - Nit 2：`run_tcp_relay_passive` 注释笼统说「walks both halves」易误读 → 已改为「本项覆盖入站半，`tcprelay` 项覆盖出站半」。
- Nit 修正后已重跑 `py_compile`、`bash -n`、`git diff --check`、`check-docs --no-build`、`tcp-relay-passive --no-build`，全部 exit 0。

## 5. 提交后 CI / 预检 / 预演

- 实现提交：`5886a0c fix(lab): 修复发布预检的测试与 lab 漂移`，`HEAD=origin/main=5886a0c`。
- Docs run `51115210361`：success（https://github.com/exvlan/rstun/actions/runs/51115210361）。
- Schedule guard run `51115210138`：success（https://github.com/exvlan/rstun/actions/runs/51115210138）。
- CI run `51115210091`（https://github.com/exvlan/rstun/actions/runs/51115210091）：**平台环境失败，非代码失败**。`test (macos-latest)` 在 attempt 1–6 中反复被 GitHub hosted runner 供给取消（`runnerName=null`、`steps=[]`，约 15 分钟后 cancelled；attempt 1 另含一次 `smoke ipv6 (macos-latest)`）。按 `.trellis/spec/backend/quality-gates.md` 第 66 行判据与规程，仅执行 `gh run rerun --failed` 共 5 次；最终 attempt 6 同提交其余 16 个作业全部 success（包括 `smoke udp+tcp (macos-latest)`、`smoke ipv6 (macos-latest)`、ubuntu/windows test、packaging、docs、deny、coverage 等）。同提交无任何作业出现代码失败，且 `release-preflight` 在相同提交上完整 PASS。后续可在发布后单独评估给该 macOS test 作业增加 `timeout-minutes`/重试规程，本次不改 workflow（超出范围）。
- `release-preflight` run `51125543280`（输入当前版本 `26.410.111`，ref `main`，`HEAD=5886a0c`）：**success**，Summary = **PASS**；所有段 `success`（PINS/GATES/DOCS/HELM/EXAMPLES/WORKFLOWS/INTEROP/TURN_LEAN/TURN_FULL/SBOM/DEB/BREW/PUBLISH）。链接：https://github.com/exvlan/rstun/actions/runs/51125543280
- `release-prep` 预演 run `51128952149`（输入 `26.411.100`，`dry_run=true`，ref `main`）：**success**；Summary 模式 `dry_run`、版本 `26.410.111 → 26.411.100`、commit/tag/dispatch/docs 步骤全部 skipped；远端无变化。链接：https://github.com/exvlan/rstun/actions/runs/51128952149
  - Preview 恰好 9 个文件：`CHANGELOG.md`（`## Unreleased` → `## 26.411.100`）、`Cargo.lock`、`Cargo.toml`、`README.md`、`contrib/docker/compose.yaml`、`contrib/helm/Chart.yaml`、`contrib/helm/values.yaml`、`contrib/k8s/deployment.yaml`、`docs/book/src/docker.md`；均为版本/镜像 tag 更新，无夹带其它文件或历史门槛改动。
- 预演后核查：远端 `refs/heads/main=5886a0c`、无 `rstun-v26.411.100` tag、crates.io `rstun/26.411.100` 返回 404。

## 6. 未跨过的门

- 未执行 `release-prep dry_run=false`，未打 tag、未创建 Release、未发布 crate/镜像。
- 正式发布仍需用户对预检结果与 9 文件预演 diff 明确确认。
