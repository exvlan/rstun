# 实施计划：预检测试与 lab 漂移修复

## 0. 开工前

- 基线：`HEAD=origin/main=9e6a34f`，工作区只应有本任务目录未跟踪。
- 已确认范围：只修测试/lab/规格，不改运行期协议，不 bump/打 tag/发布。

## 1. TCP relay 探针 nonce 隔离

文件：`script/lab/rstun-turn-probe.py`

- [x] `build_request` 增加可选 `nonce` 参数，默认继续使用 `self.nonce`。
- [x] 新增 `_bind_data_connection` 辅助函数：数据连接使用局部 nonce，401 时用响应 nonce 重试一次，不写 `probe.nonce`。
- [x] `canonical_tcp_relay` 与 `canonical_tcp_relay_passive` 改调用该辅助函数，保留原有 `connection-bind` 断言文本。
- [x] `python3 -m py_compile script/lab/rstun-turn-probe.py` 通过。

## 2. PADDING 断言

文件：`test/interop/pion/main.go`、`test/interop/webrtc-stun/src/main.rs`

- [x] 将响应增长上界从 `+64` 改为 `+76`，注释说明 RFC 5780 `MAPPED-ADDRESS` 固定新增 12B（当前实测增长 +68、余 8B）。
- [x] 保留 PADDING 回显长度 200 与增长上界断言，不放宽为无界检查。

## 3. frozen 基线

文件：`script/lab/rstun-turn.sh`、`.trellis/spec/backend/turn.md`

- [x] `FROZEN_BASE` 默认值 `cad4fa2` → `231bdaa`；更新 script 头注释、内联注释与 `run_frozen` 相关注释。
- [x] 同步 `turn.md` 第 9 条、字节冻结口径与多实例表格中的基线值/说明。
- [x] `bash -n script/lab/rstun-turn.sh` 通过。

## 3b. `tcp-relay-passive` uclient 漂移

文件：`script/lab/rstun-turn.sh`、`script/lab/rstun-turn-probe.py`、`README.md`、`docs/book/src/turn.md`、`.trellis/spec/backend/turn.md`

- [x] 去掉 `run_tcp_relay_passive` 中的 `uclient -P/-T` 调用与字节指标断言，保留探针断言数 ≥14 与 `relay_new_sockets` 清理断言。
- [x] 更新注释/文档：说明 coturn 4.6.1 uclient 在新建 TCP 数据连接复用控制 nonce，遇源端口绑定 401 不重试并挂起；判据为 Python 探针 `tcp-relay`/`tcp-relay-passive`。
- [x] 不改运行期 nonce 绑定；不引入无超时的 `uclient -P/-T` 调用。

## 4. 本地验证

```bash
python3 -m py_compile script/lab/rstun-turn-probe.py
bash -n script/lab/rstun-turn.sh
bash script/lab/rstun-interop.sh --item pion,webrtc-stun
for item in tcprelay tcp-relay-passive multi-instance-tcp-relay frozen coturn; do
  bash script/lab/rstun-turn.sh --only "$item" || exit 1
done
git diff --check
```

- [x] 全部通过；记录关键输出（尤其 `pion/padding`、`webrtc-stun/padding`、`tcp-relay-passive` 探针断言、各多实例 TCP relay 探针、`frozen 3 configurations × 17 requests byte-identical to 231bdaa`、`coturn` diff 为空）。
- [x] 执行 TURN lab 时每项加外部超时保护（如 `timeout --kill-after=5s 240s`），避免 uclient 类进程再次挂死写爆日志。
- [x] 若 `frozen` 在 `231bdaa` 上仍有差异，停止并复核 diff 归属。

## 5. 复核与提交

- [x] 独立冷复核（只审不改），要求 `0 Blocking / 0 Should-fix`；若提问题，退回修复后重跑受影响验证。
- [x] `git diff --check`，按显式文件清单 `git add -- <files>` 提交，不包含临时日志。
- [x] push main 后确认 `HEAD=origin/main`；等待 CI 与 Schedule guard 全绿（若遇 GitHub macOS runner 空 steps 取消，按既有规程仅 `gh run rerun --failed`；本次 `test (macos-latest)` 在 attempt 1–6 均被平台供给取消，其余 16 作业全绿，按 `quality-gates.md` 判据记为平台环境失败、非代码失败）。

## 6. 发布前预检与 prep 预演

- [x] `gh workflow run release-preflight.yml -R exvlan/rstun --ref main -f version=26.410.111`；等待 run 完成并确认 Summary = PASS（所有段 success）。
- [x] 仅在前一步 PASS 后：`gh workflow run release-prep.yml -R exvlan/rstun --ref main -f version=26.411.100 -f dry_run=true`。
- [x] 核对 Summary：dry_run 模式、`26.410.111 → 26.411.100`、Preview 恰好 9 个文件、无 commit/tag/dispatch/Release 发生。
- [x] 写入 `research/verification.md`（本地输出摘要、冷复核结论、CI/预检/预演 run 链接与结果、正式发布确认门未跨过）。

## 7. 收尾

- [x] 更新任务勾选与验证文档，单独提交任务记录（若团队流程要求）；归档任务。
- [x] 不执行 `release-prep dry_run=false` 或任何正式发布动作；将正式发布留给用户确认后的单独执行步骤。
- [ ] 回滚：仅按显式清单 `git restore -- <files>`，不触碰其他路径。
