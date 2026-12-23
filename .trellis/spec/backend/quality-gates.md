# 质量门禁契约（基准 / 压测 / 混沌 / 覆盖率 / 定时任务）

> 来源：2026-11-20 `rstun-qa`。冷复核曾发现混沌 C2 在边界值假红（`200×1.15 = 229.999…`，实测 1/5 失败），
> 以及 `sendto` ENOBUFS 被记成断言失败。任何改动 `script/lab/rstun-{load,chaos}.sh`、
> `docs/perf.md`、qa 相关 workflow 的提交都必须满足本文。

## 1. Scope / Trigger

- 修改压测/混沌脚本、性能基线、覆盖率作业、定时 workflow；
- 修改 `.github/workflows/schedule-guard.yml`（定时作业的 staleness 守卫，见 §5.2）；
- 修改 `contrib/helm/**`（模板 / `values.yaml` / `test/` 固件）或 `script/ci/check-helm.sh`、
  `.github/workflows/ci.yml` 的 `helm` job（chart 模板期护栏，见 §5.3）；
- 修改 `contrib/{k8s,docker}/**`、`script/ci/check-examples.sh`、`ci.yml` 的 `examples` job
  或 `release-preflight.yml` 的 `docs`/`helm`/`examples` 静态门禁（示例校验门禁，见 §5.5）；
- 修改 `script/ci/check-workflows.sh`、`ci.yml` 的 `workflows` job 或 `release-preflight.yml`
  的 `workflows` 静态门禁（workflow 固定点门禁，见 §5.6）；
- 新增任何「会失败」的断言（基准阈值、混沌判据）。

## 2. Signatures

| 项 | 契约 |
| --- | --- |
| `rstun-load.sh` | `--mode udp\|tcp`、`--rate`、`--duration`、`--sources`、`--rate-limit`、`--global-rate`、`--json/--out`、`--profile release\|debug` |
| 延迟分位 | **只统计成功应答**（超时/错误不入样本）；空样本返回 `None`，不得当 0 |
| `send_rate` | 发送数 / **目标时长**（不含 1s 收尾窗口）；`achieved_rate` 含收尾，**跨组比较只用 `send_rate`** |
| 计数器 | `delta()` 两侧必须都有该 key；缺失 → **FAIL**（`counter missing: <key>`），不得按 0 处理 |
| 限速期望 | 放行量 ≈ `burst(=2×rate) + rate × duration`；客户端速率应≈桶速率 2×，否则失败文案必须写明「假设不成立」 |
| `rstun-chaos.sh` | C1–C6；`--list/--only/--mtu`；需 `tc`，无 root → **SKIP + 原因** |
| 混沌上界 | **整数比较**且 ≥3σ（当前 1.35×）；禁止浮点边界（`count*1.15` 会因 `229.999…` 假红）|
| 覆盖率 | `--ignore-filename-regex` 必须**同时**作用于 lcov 与 `report --summary-only`；CI 非阻塞 + artifact |
| 定时任务 | 每周 cron + `workflow_dispatch`；action 固定 SHA；`permissions: {contents: read, issues: write}` |
| `schedule-guard.yml` | 触发 `schedule`（每日 06:00 UTC）+ **`push` 到 `main`** + `workflow_dispatch`（`max_age_days` 默认 8、`dry_run` 默认 false）；`permissions: {contents: read, issues: write, actions: read}`（`actions: read` 是 `gh run list` 必需，缺了会 403）|
| `cargo audit`（CI Linux test 作业）| 漏洞 → 失败；豁免清单见 `.cargo/audit.toml`（每条必须写依据与失效条件）。**`yanked` 视为硬失败**（脚本内 grep 文本输出）：`cargo audit` 默认只记 warning，而锁文件里钉已撤回版本会让 CI 与 `cargo install`/下游解析不一致 |
| `check-helm.sh` | chart 模板期护栏回归：① `helm lint --strict` 六组 values；② 正例**渲染结果**断言（不含模板文本），含 RFC 5780 联邦正例（多成员环 / 单成员 / 部分参与）；③ 负例必须非 0 退出**且** stderr 含关键字（含联邦通用/单成员/多成员负例矩阵）；④ IPv6 字面量四正六负。`HELM` 环境变量覆盖二进制；`$HELM`→PATH 里的 `helm` 都找不到时 **SKIP + exit 0**（显式给了错的 `HELM` 则 exit 2，不静默跳过；脚本**不内置**任何机器路径）|
| `ci.yml` 的 `helm` job | 独立作业（不依赖 test 矩阵）；`azure/setup-helm` 钉 **v3.16.4**（本地开发用 v4 → 每次 PR 顺带验证 v3 仍能渲染）；只跑 `bash script/ci/check-helm.sh` |
| `check-examples.sh` | contrib 示例门禁：PyYAML 解析全部 `contrib/k8s/*.yaml`（结构合法、`(kind,name)` 唯一、Deployment selector 不命中对方 Pod、hostNetwork 必须 `strategy.type == Recreate`、plain/联邦示例关键参数/端口/健康监听/密钥注入）+ `docker compose config --format json`（`compose.yaml` / `compose-federation.yaml` 与 `RSTUN_IMAGE`/`RSTUN_*` 覆盖）；缺 `python3`/PyYAML/`docker compose` → **exit 2**（不静默 SKIP）；断言全部收集，失败 exit 1 并打印每条 `FAIL`，成功打印断言计数 |
| `ci.yml` 的 `examples` job | 独立必需作业（不依赖 test 矩阵，ubuntu-24.04）：checkout 固定 SHA → 缺 PyYAML 时 apt 安装 `python3-yaml` → 断言 `docker compose version` → `bash script/ci/check-examples.sh` |
| `release-preflight.yml` 静态门禁 | `docs`（`check-docs.sh`，允许内部 build lean 二进制）、`azure/setup-helm` 钉 v3.16.4 + `helm`（`check-helm.sh`）、`examples`（缺 PyYAML 时安装、断言 docker compose、`check-examples.sh`）、`workflows`（缺 PyYAML 时安装、`check-workflows.sh`）；四步 `continue-on-error: true` 且纳入 Summary 表与 PASS/FAIL 判定（全 `success` 才 PASS）|
| `check-workflows.sh` | workflow 固定点门禁：`.github/workflows/*.{yml,yaml}` 全部 `yaml.safe_load` 为 mapping（至少 1 个）；job 级与 step 级 `uses:` 本地 `./` 放行、其余必须 `^[^@\s]+@[0-9a-f]{40}$`；`ci.yml`/`docs.yml` 各恰一个 `Install mdbook` 步骤且 `version=`/`sha256=` 合法并两处一致；`azure/setup-helm` 至少出现在 `ci.yml` 与 `release-preflight.yml`，各处 SHA 与 `with.version` 一致且非空；`actions-rust-lang/setup-rust-toolchain` 的 `with.toolchain` 等于 `rust-toolchain.toml` 的 `channel`（唯一例外：`qa-scheduled.yml` 的 `fuzz` job 允许 `nightly`）；job `runs-on` / `matrix.os` / `matrix.include[].os` 中的 macOS 标签必须固定为 `macos-15`（至少 1 处，禁止 `macos-latest` / 未批准的 `macos-*`）。断言全部收集，失败 exit 1 逐条 `FAIL` 定位，成功打印断言计数（当前 **427 条** / 11 workflows / 78 uses）；缺 `python3`/PyYAML → exit 2（不静默 SKIP）|
| `ci.yml` 的 `workflows` job | 独立必需作业（不依赖 test 矩阵，ubuntu-24.04）：checkout 固定 SHA → 缺 PyYAML 时安装 `python3-yaml` → `bash script/ci/check-workflows.sh` |
| 守卫判据 | 只认 `event=schedule` 的运行；`age > max_age_days` 或 **0 次运行** → stale。手动 `workflow_dispatch` **不计入**（它产生的 run 不是 schedule）|

## 3. Contracts（数据与判据）

| 指标 | 口径 |
| --- | --- |
| `p50/p99/p999` | 客户端单调时钟，仅成功应答；**亚毫秒量级不可按 ±10% 复现**（实测 0.08–0.23，±25%）；基线记「中位数/最差」两值 |
| req/s、应答率 | 同机重跑 ±10% 可复现 |
| 发布前门禁 | **同机**对比：p99 ≤ 基线 × 1.3、req/s ≥ 基线 × 0.8；超限须在 release notes 解释。CI **不设硬阈值** |
| 混沌 C2 | 客户端总应答 ∈ `[count, count×1.35]`；服务端 `ok` 同界；`dropped` 必须为 0 且**计数可读**（读不到即 FAIL）|
| 混沌 C3 | 回显 `PADDING` 时响应 = 请求 + **32**（固定 XOR-MAPPED）；界用 `overhead not in (0, 32)` |
| 端口 | 启动前三次 bind 预检（UDP/TCP/health）；**只对 EADDRINUSE** 重试换端口 ≤3 次，其它启动错误不得重试 |
| netem | 只删自己加的 qdisc；退出恢复 MTU 与 qdisc；`--mtu` 才强制分片（默认如实标注「未强制」）|
| 客户端发送 | `SO_SNDBUF=1 MiB` + ≥1ms 间隔 + `sendto` 退避重试（ENOBUFS 属环境，不得记成断言失败）|
| JSON | 自描述：`generated_at`（UTC）、`rstun_version`、`features`（lean/full）、`missing_counters`、`notes` |

## 4. Validation & Error Matrix

| 条件 | 行为 |
| --- | --- |
| `/metrics` 缺 key | FAIL（不是 0、不是跳过）|
| 服务端 `ok` 冻结/为 0 | FAIL（`ok ≥ sent×95%` 守卫）|
| 无 root 跑混沌 | 每例 SKIP + 原因；整体 exit 0 但汇总打印 `skipped: N` |
| 日志目录不可写 | `exit 2` + 明确文案；启动打印 `df -h` 一行 |
| 定时任务里环境性 SKIP | 仅白名单（`probe/ipv6`、`webrtc-stun/ipv6`）；其它 SKIP 红 |
| CI 作业被平台 cancelled（`runner_name` 为空、`steps` 为空，约 15 分钟后取消）| 属 GitHub hosted runner 供给失败，**不是代码失败**，不改代码。判据：同提交其余作业全绿。处置：`platform-rerun-guard.yml` 自动对 CI / Release / Verify platforms 做判定：**仅当所有非 success/skipped/neutral 作业都是 `cancelled` + `steps=[]` + 无 runner** 时才 `gh run rerun --failed`（默认上限 6 次）；真实失败或已有步骤的失败一律不自动重跑，保持红灯。也可手工 `gh run rerun <id> --failed`。**残余误判**：人工取消或 `cancel-in-progress` 取消且作业尚未启动的 run 字段与平台取消相同，可能被自动重跑（受 max_attempts 限制；Release 重跑分段幂等，不掩盖真实失败）。**连续复现说明池不稳**：固定显式受支持镜像标签（当前 `macos-15`，见下）；2026-12-22 发布期间 `macos-latest`（指向 `macos-26` arm64）反复取消（CI `51115210091` `test (macos-latest)` attempt 1–6、Release `51136596348` `Build (macos-x86_64)` attempt 1–2，均 `runnerName=null`/`steps=[]`）；固定 `macos-15`（arm64，官方弃用期 2027-08-02 起、2027-11-29 停止支持）后仍可能遇平台池取消（2026-12-23 CI `51250039667`），故配合自动重跑守卫；升级镜像时同步改 workflow + 门禁白名单 + 本规格。早期例子：2026-12-17 run `50050296489` 仅 `smoke udp+tcp (macos-latest)` 被取消。|
| 平台取消自动重跑守卫（`platform-rerun-guard.yml`）| `workflow_run`（CI/Release/Verify platforms completed，仅同仓）+ 手动 `workflow_dispatch(run_id, max_attempts)`；`gh api` 读 run/jobs，**所有失败作业**均 `cancelled` 且 `steps=[]` 且 `runner_name=null` 才对同一 run 执行 `gh run rerun --failed`；有任一非平台失败或 `startup_failure` 无作业等异常不重跑；同 workflow 同分支已有更新 run（如 push 触发 `cancel-in-progress`）→ `superseded` 不重跑旧 run；`run_attempt >= max_attempts`（默认 6）只告警写 summary；API 失败/输入非法 exit 非 0 使守卫自身可见；concurrency 按 run id 分组；无 checkout、无第三方 action | 代码失败被自动重试掩盖；或平台取消无限重跑；或旧 run 被取代后又被重跑；或 fork PR 拿到写权限 |
| fuzz 崩溃 | 用固定 label（`fuzz`）+ `gh issue list --label fuzz --state open` 去重；无则创建 |
| 守卫检测到 stale | 正常模式 **exit 0**（可见性靠 issue）；只在 `dry_run=true` 时 exit 1（演练断言）|
| 守卫的 issue 写入失败 | **exit 1**（守卫自己坏了必须可见，不能被当成 OK）|
| 守卫读不到 run 列表（workflow 名改了 / 403） | **exit 1** + `::error::`，不得把「查不到」当成「刚跑过」|
| 守卫读不到 open issue 列表（去重无法判定） | **exit 1** + `::error::`（search 分支可吞错，全量回退**不可**：吞掉会静默重复建 issue）|
| 守卫 `max_age_days` 非整数 / 负数 | `::error::` + `exit 2`（不猜、不夹取）|
| chart 模板期 `fail` 被删/失效（负例居然渲染成功） | `check-helm.sh` **exit 1**（负例断言的是「非零退出 + stderr 含关键字」两者）|
| 正例渲染的不变量变了（Deployment/Service 数量、peer 列表、`--cluster-listen`、明文 secret 落进 `args`）| `check-helm.sh` exit 1，并打印「实际 vs 期望」|
| 本地没装 helm、也没设 `HELM` | SKIP + **exit 0**（本地友好）；显式 `HELM=<错路径>` → **exit 2** |
| `check-examples.sh` 缺少 `python3`/PyYAML/`docker compose` | 明确报错 + **exit 2**（不静默 SKIP；CI/preflight 负责准备工具并断言）|
| `check-examples.sh` 断言失败（删 `Recreate`、改 `--alt-peer`、密钥进 compose command、重复 Deployment 名/selector 冲突、`RSTUN_*` 插值失效）| 一次收集全部失败并 **exit 1**，逐条打印 `FAIL`；CI `examples` / preflight `examples` 红 |
| `check-workflows.sh` 缺少 `python3`/PyYAML | 明确报错 + **exit 2**（不静默 SKIP；CI `workflows` / preflight 负责准备工具）|
| `check-workflows.sh` 断言失败（坏 YAML、action 未钉 40 位 SHA、mdbook version/sha 缺失或不一致、setup-helm 缺失/SHA 或 version 不一致、toolchain 偏离 `rust-toolchain.toml`、`qa-scheduled.yml` 非 fuzz job 用 nightly、macOS runner 出现 `macos-latest` / 未批准标签）| 一次收集全部失败并 **exit 1**，逐条打印 `FAIL` 定位到 workflow/job/step；CI `workflows` / preflight `workflows` 红 |
| release-preflight `docs`/`helm`/`examples`/`workflows` 任一 outcome 非 `success` | Summary 判定 **FAIL**（整个 preflight 红）|

## 5. Good / Base / Bad

- **Good**：整数界 ≥3σ、缺失计数硬失败、端口预检 + 仅 EADDRINUSE 重试、netem 归属跟踪。
- **Base**：`0.95`/`1.15` 这类浮点比例直接写进断言。
- **Bad**：`total > count * 1.15`（边界假红）；`after.get(key, 0)`（缺失当 0）；`info: 跳过断言`。

### 5.1 性能基线的测量契约（2026-11-21 重测时确立）

- **必须记录背景负载**：`docs/perf.md` 的每次运行样本要带同期的系统 busy%（本机并行 agent 会话可让
  p99 波动 2–3×）。引用 p99/p999 做前后对比时，**必须同时引用 busy%**，否则结论不可比。
- **`rstun-load.sh` 的 ≥95% 应答率断言在 100 k/s 会假红**：单进程 python 探针饱和时
  （实测 92.44% / 82.72%）服务端仍是 `ok=500000`、`dropped=0`。
  判定口径以**服务端** `dropped`/`ok` 为准；不要把该断言当成服务端容量门禁，
  也不要把 100 k/s 的客户端数字写成「服务端上限」。
- 二进制必须是**本次构建且版本串可核**（`RSTUN_BUILD_VERSION` 注入，与 CI 同法）；
  lean/full 两组要按 `features` 字段逐条核对，防止「lean 标签跑了 full 二进制」。

### 5.2 定时作业的 staleness 守卫（2026-11-23 确立）

- **事实**：2026-11-23 盘点发现本仓**从未有过任何 `event=schedule` 的运行**
  （`gh api "repos/exvlan/rstun/actions/runs?event=schedule" --jq .total_count` → `0`），
  而 `QA scheduled`（周一 04:00 UTC）与 `Verify platforms`（周四 06:00 UTC）状态都是 `active`、
  仓库非 fork、Actions 开启、`main` 持续有推送。周度回归可能一直静默未跑。
- **检查对象**：`QA scheduled`、`Verify platforms`（workflow 显示名；
  `gh run list --event schedule --workflow <name>` 解析，名字写错时 gh 非 0 退出 → 守卫红）。
- **阈值**：默认 **8 天** = 周度 1 个周期 + 1 天余量；**从未运行**同样算 stale
  （`age` 记 `-`，不是 0）。
- **为什么必须含 `push` 触发**：cron 整体失效时，只靠 cron 的守卫自己也不会跑 ——
  那时守卫与它守护的对象一起消失，等于没有守卫。`push` 到 `main` 是唯一的独立通道。
- **issue 语义**：标题固定 `[schedule-guard] <workflow> 的定时运行已停滞`；同标题只保留一条
  open issue（`--search` 后**精确比对标题**，search 未命中再回退全量 open 列表 —— 搜索索引会漏）；
  stale 时不每天刷评论；恢复（出现新的 schedule run 且年龄 ≤ 阈值）时评论「已恢复」并自动关闭。
- **手动补跑 ≠ 恢复**：`gh workflow run` 产生的是 `workflow_dispatch` run，不会清掉告警；
  它只补回归覆盖。
- **手动关闭 issue 无效**：守卫去重只看 `state=open` 的同标题 issue，stale 未解除时下一次
  `push` / 次日 cron 会**重建同标题 issue** —— 这是预期行为，不是守卫 bug。
  真正销账只有两条路：① 平台定时触发恢复（出现新鲜 `event=schedule` run → 自动评论 + 关闭）；
  ② 改守卫的目标列表 / 阈值并提交（书面承认不再按周监控该作业）。

### 5.3 helm chart 的模板期护栏回归（2026-11-29 确立）

- **事实**：chart 的护栏全部是模板期 `fail`（`replicaCount>1`、成员端口一致、`tcpRelayPorts` 重叠、
  通配地址、secret 互斥、`hostNetwork`、`externalTrafficPolicy` 等），而 CI 环境原先**没装 helm** ——
  这些 `fail` 只有人工 `helm template` 负例时才会被走到，谁改模板都能**静默**让护栏失效，
  直到用户部署时才炸。
- **门禁**：`script/ci/check-helm.sh`（与 `check-docs.sh` 并列的人工可复跑脚本）+ `ci.yml` 的
  `helm` job。断言**渲染结果**而不是模板文本 —— 模板可以随便重构，行为不能变。
- **两层结构，缺一不可**：正例断言「不变量成立」（2 Deployment + 2 Service、两成员 `--cluster-peer`
  逐行相同、`--cluster-listen` 各自等于自己的 `clusterAddr`、明文 secret 不在 `args`、
  `existingSecret` → `valueFrom.secretKeyRef`），负例断言「护栏还在」（非零退出**且** stderr 含关键字；
  只断言「失败」会被「随便别的地方报错」蒙过去）。
- **默认渲染零 cluster 泄漏**：单实例路径断言渲染结果里不含任何 `cluster-` 字符串。这比 golden 文件
  好维护（chart 一改就要重签 golden，久了就会「顺手更新 golden」而失去意义）。
- **helm 版本**：本地开发用 v4、CI 钉 **v3.16.4**（`azure/setup-helm`，commit SHA 钉死）。
  两边都必须绿 —— 只用一边等于另一半用户没验证过。
- **找不到 helm 时 SKIP + exit 0**（本地友好），但 CI 里 helm 由 action 提供，走不到 skip；
  显式 `HELM=<错路径>` 必须 exit 2，不能把「你给的路径是错的」当成「没装 helm」。
- **IPv6 字面量**：`::` 至多一次、每组 1-4 位十六进制、含 `::` 时 ≤7 组 / 不含时恰好 8 组；
  全零（`::`、`0:0:…:0`）仍按**通配**拒绝。字符集正则（`^[0-9a-fA-F:]+$`）不够：
  `[1:2:3]`、`[::1::2]`、`[:::]` 都能过，要到二进制启动才被拒。

### 5.4 Rust 单测的时序稳定性（2026-12-18 确立）

- **事实**：macOS CI 上 `ops::tests::the_close_drain_is_clamped_by_the_connection_deadline`
  曾假红（commit `87991f0` 首次 CI；重跑 attempt 2 全绿）：50 ms 的 tokio 定时器在负载下晚醒
  **~170 ms**，墙钟 `elapsed` 为 220 ms，越过 `HTTP_DRAIN_TIMEOUT`（200 ms）上界。逻辑正确，
  是 150 ms 余量小于调度抖动；同类隐患另见 `turn` 1s 轮询上限、TLS reload 半写竞态、
  限流用例 300 ms 观察窗口（commit `d525ec4` / `efe6d51`）。
- **墙钟上界不得贴边**：断言内部截止时间时，期望值与上界之间至少留 **500 ms** 或 4× 余量；
  两侧间距不够时，把 budget / deadline 参数化（如 `drain_input_with_budget`），用宽对比
  （2 s budget vs 50 ms deadline，断言 `< 1 s`）代替紧判（`< HTTP_DRAIN_TIMEOUT`）。
  放宽上界后必须仍能杀死「忽略 deadline / 去掉 budget」的变异体（保留对侧约束）。
- **禁止固定短 sleep 等异步**（accept loop、后台任务、状态释放、文件写入）：用轮询 predicate
  + 总预算（≥2 s，例 `eventually` 200×10 ms）；正常路径命中即返回，耗时不变。
  现存 1 s 轮询（100×10 ms）统一按 200×10 ms。
- **真实时间竞态**：让本应更早发生的一方跑在独立 `std::thread`（不受 async runtime 停顿影响），
  或注入时钟/间隔；不要依赖同一 runtime 内两个定时器的唤醒顺序。不为可避免的测试启用
  tokio `test-util`（本仓运行期不启用）。
- **观察窗口与约束解耦**：UDP drain 等固定窗口计数（限流 burst 断言）可把窗口 300 ms → 1 s
  吸收调度停顿，但 burst 上限等的判据不得随之放宽；扩大窗口不能削弱变异体检出。
- **到期等待只允许偏晚**：`sleep(寿命 + 余量)`（nonce 2 s 寿命 + 2.5 s 等待）；
  禁止 `sleep` 恰好等于寿命；秒粒度边界（1 s 寿命）会让续期 nonce 出生即过期。
- **正向等待取值**：socket 正向等 ≥1 s（turn UDP 1–1.5 s、TCP/跨实例 2 s、主路径 5 s）；
  negative wait（超时即断言无数据）不会因慢而假红，但不得用来掩盖正向路径的短超时。
- **断言审计要求**：新增/修改时序断言时，按本节逐条检查，并在 PR/commit 说明中写明
  余量或变异体反证（例：去 budget 后客户端持续 1.2 s / 连接 deadline 2 s → 断言转红）。
- **进程就绪等待**：`wait_health_at` 默认 **15 s**（`150 × 100 ms`；原 5 s 预算在 GitHub runner 上
  曾让 `multi-instance-tls` / `multi-instance-dtls` 偶发 `instances did not become healthy`，
  发布 `26.410.110` 时 preflight run `50501645407` attempt 1/2 连续复现、本地与新 run 全绿）。
  失败必须打印未就绪端点（`127.0.0.1`/`127.0.0.2`）与两个实例日志尾部（`dump_log_tail`）；
  `release-preflight.yml` 在 `turn_lean` / `turn_full` outcome 为 `failure` 时上传
  `turn-lab-logs-<run_id>-<attempt>` artifact（7 天）——两个 lab step 是 `continue-on-error`，
  不能用 `failure()` 判定。
- **跨实例测试不得依赖 OS 临时端口**：UDP/TCP lab LB 的 `--source-port` 可重复，上游 socket
  按 `mi_owner_b_ports` 预计算的 owner-B ring 端口池绑定（transport byte 0/1/2，listen_port
  取请求到达的 TLS/DTLS/明文端口）；`multi-instance-{tls,dtls}-cross` 曾因 active allocation
  随机落 A 而假红（preflight run `50508018216` 实测 B 有 2 个空 allocation、bytes=0）。
- **共享监听端口不要循环 `bind(0)` 探测**：`shared_loopback_port` 在 20000–32000 显式轮转
  扫描，并同时占住 `127.0.0.1`/`127.0.0.2` 的 UDP+TCP 四把绑定（低于 OS 临时端口段与默认
  relay 段 49152+）；Windows CI run `50509116945` 中两个集群用例在瞬时冲突窗口内 64 次
  `bind(0)` 重试全败、相邻用例 2 ms 后通过。

### 5.5 contrib 示例校验门禁（2026-12-20 确立）

- **事实**：`contrib/k8s/*.yaml` 与 `contrib/docker/compose*.yaml` 被用户直接 `kubectl apply` /
  `docker compose up`；没有自动校验时，缺少 `strategy: Recreate`、`--health-listen` 绑回环、
  联邦 `--alt-peer` 写反、密钥落进 compose command 这类问题都要等部署时才暴露。
- **门禁**：`script/ci/check-examples.sh`（人工可复跑）+ `ci.yml` 的 `examples` 必需作业 +
  release-preflight 的 `examples` 步骤（与 `docs`、`helm`、`workflows` 一起纳入 Summary verdict）。
- **失败可见**：缺 `python3`/PyYAML/`docker compose` 是环境错误 **exit 2**（脚本不静默 SKIP）；
  所有断言一次跑完并收集，任一失败 **exit 1** 并打印每条 `FAIL` 与总数；成功打印断言计数。
- **断言面**：K8s 全局不变量（结构、`(kind,name)` 唯一、selector 不命中对方 Pod、hostNetwork
  必须 `Recreate`）与示例语义（plain/fed 的参数、端口、health、成员表、relay 分片、secretKeyRef/
  不进 args）；Compose 用 `config --format json` 校验 plain/federation 与 `RSTUN_IMAGE`/`RSTUN_*`
  覆盖插值。断言只看解析/渲染后的数据，不 grep 模板文本。
- **反证**：删 `Recreate`、改 `--alt-peer`、给 command 注入明文 secret、制造重复 Deployment 名
  或 selector 冲突后必须 exit 1 且 FAIL 行能定位到具体示例/字段。

### 5.6 workflow 固定点门禁（2026-12-20 确立）

- **事实**：`.github/workflows/*.yml` 的 action 钉的是 40 位 SHA，mdbook 的 `version`/`sha256`
  在 `ci.yml` 与 `docs.yml` 各写一遍，`azure/setup-helm` 在 `ci.yml` 与 `release-preflight.yml`
  各写一遍，rust toolchain 在十余处 `setup-rust-toolchain` 步骤重复写。任何一处漂移（tag/分支、
  两处 mdbook 版本不同、两处 helm 版本不同、toolchain 偏离 `rust-toolchain.toml`）都不会被
  现有门禁发现。
- **门禁**：`script/ci/check-workflows.sh`（人工可复跑）+ `ci.yml` 的 `workflows` 必需作业 +
  release-preflight 的 `workflows` 步骤（与 `docs`、`helm`、`examples` 一起纳入 Summary verdict）。
- **检查面**：workflow 文件非空且全部 `yaml.safe_load` 为 mapping；job 级/step 级 `uses:`
  本地 `./` 放行、其余必须 `@<40 位小写 hex SHA>`；`ci.yml`/`docs.yml` 各恰一个
  `Install mdbook` 步骤且 `version=` / `sha256=` 合法并完全一致；`azure/setup-helm` 至少出现在
  `ci.yml` 与 `release-preflight.yml` 且 SHA 与 `with.version` 一致；`setup-rust-toolchain` 的
  `with.toolchain` 等于 `rust-toolchain.toml` 的 `channel`（唯一例外：`qa-scheduled.yml` 的
  `fuzz` job 允许 `nightly`）；macOS runner 固定点：job `runs-on` / `matrix.os` /
  `matrix.include[].os` 中的 `macos-*` 只能等于白名单 `macos-15`，且至少出现 1 处。
- **失败可见**：缺 `python3`/PyYAML 是环境错误 **exit 2**（脚本不静默 SKIP）；全部断言一次跑完并
  收集，任一失败 **exit 1** 并逐条打印 `FAIL`（定位到 workflow/job/step）；成功打印断言计数。
- **反证**：坏 YAML、action 改 `@v1`、mdbook version 或 sha 改一位/缺失、setup-helm version
  改 `v3.15.0`、toolchain 改 `1.94`、`qa-scheduled.yml` 的 `bench` job 改 `nightly`（仅 `fuzz`
  允许）、任一 macOS runner 改回 `macos-latest` 或未批准的 `macos-14` → exit 1；缺 PyYAML → exit 2。

## 6. Tests Required（断言点）

1. `rstun-load.sh`：未限速 100% 应答且 `dropped=0`；限速组放行 ≈ 理论值且 `rate_limited_ip>0`；放行请求 p99 与未限速同量级。
2. 反证：桩 `/metrics` 缺 counter → exit 1；`ok` 冻结 → exit 1。
3. `rstun-chaos.sh`：`--only reorder` 连跑 **8 次全绿**（含恰好 230 应答的一次）；整盘 3 次全绿；结束后 `qdisc noqueue`、`lo mtu 65536`。
4. 覆盖率：lcov 的 `SF:` 只含源文件（不含 `tests_interop.rs`）；summary 与 lcov 口径一致。
4a. interop 的 **Go 依赖下界**：`pion/stun v3` 的 `go.mod` 要求 **go 1.24.0**，
   而 Ubuntu 24.04 / `buildpack-deps:trixie` 的 `golang-go` 是 1.22.x —— 用 apt 版会触发
   `GOTOOLCHAIN=auto` 下载，CI 网络下失败（表现为 `FAIL pion`，细节只在
   `$RSTUN_INTEROP_DIR/logs/pion-build.log`）。因此 preflight/qa 必须用
   `actions/setup-go`（`go-version: 1.24.x`）并**从 apt 列表移除 `golang-go`**，
   同时保留 `go >= 1.24` 断言；interop 失败时必须打印 `*build*.log` 尾部。
5. workflow：`yaml.safe_load` 通过；`permissions` 含 `issues: write`；action 全为 40 位 SHA。
5a. `schedule-guard.yml`（判据与退出码逐条实测）：
    `max_age_days=8` 对 0 次 schedule 运行 → 两个目标都 `STALE`（`never`）、exit 0；
    `max_age_days=0` 重跑 → 同一标题**不重复建** issue（去重生效）；
    桩 `gh run list` 返回 2 小时前的 run → `OK`、无 issue、summary 显示 OK；
    桩「已存在同名 open issue」+ OK → 评论「已恢复」并 close；
    `dry_run=true` + stale → 不建 issue 且 **exit 1**；
    `max_age_days` = `abc` / `-1` / `1.5` → `::error::` + exit 2；
    桩 `gh run list` 非 0 → `::error::` + exit 1（不得当成 OK）。
6. `check-helm.sh`（当前 **188 条断言**，任一失败 exit 1）：lint 6 组 values 全绿；
   正例不变量（见 §5.3）与 RFC 5780 联邦正例（`members-federation.yaml` 3 环、`single-federation.yaml`、
   部分参与：`--alt-peer`/`--alt-port`/无 `--alt-listen`/Pod+Service `stun-alt-udp`、secret 不进 args；
   前导零端口输入规范化、`service.enabled=false` 仍暴露 Pod 端口且允许 `altPort==service.port`）；
   负例含既有六条（`replicaCount=2`、成员端口不一致、`tcpRelayPorts` 重叠、通配 `listen`、
   `secret`+`existingSecret` 同给、缺 `instanceId`）与联邦通用/单成员/多成员矩阵（含联邦关闭
   顶层/成员 `altPeer` 非空与 `altPeer` 为数字/布尔/字符串 `"0"`/列表/映射的严格类型校验），各含对应关键字；
   IPv6 四正（`[::1]`、`[2001:db8::1]`、`[2001:db8:0:0:0:0:0:1]`、`[fe80::1]`）
   六负（`[::]`/全零通配 →「通配」；`[1:2:3]`/`[::1::2]`/`[12345::1]`/`[:::]` →「不是合法的 IPv6 字面量」）。
   反证：删掉 `_helpers.tpl` 的 `requireIpv6` → 4 条红；把 `--cluster-listen` 写死 → 1 条红；
   helm v3.16.4 与 v4 各跑一遍都必须 188/188 绿；正例渲染失败时脚本必须**打印 helm 的错误首行并继续跑完其余断言**（不得静默中止）。
7. `check-examples.sh`（当前 **279 条断言**，任一失败 exit 1）：正例 exit 0 并打印断言计数；
   反证：删 `strategy: Recreate` / 改 `--alt-peer` / 给 compose command 注入明文 secret /
   制造重复 Deployment 名称或 selector 冲突 / 破坏 `RSTUN_*` 插值 → exit 1 且 `FAIL` 行可定位；
   缺 PyYAML 或 `docker compose` → exit 2。CI `examples` job 与 release-preflight
   `docs`/`helm`/`examples`/`workflows` 步骤配置正确（action SHA 全 40 位、钉 v3.16.4、纳入 Summary verdict）。
8. `check-workflows.sh`（当前 **427 条断言**，任一失败 exit 1）：正例 exit 0 并打印断言计数
   （11 个 workflow / 78 个 uses / mdbook / setup-helm / toolchain / macOS runner 固定点）；反证：坏 YAML、
   action 改 `@v1`/短 SHA/大写、mdbook `version=` 或 `sha256=` 缺失/格式错/两处不一致、
   `azure/setup-helm` 缺失/version 或 SHA 不一致、toolchain 偏离 `rust-toolchain.toml`、
   `qa-scheduled.yml` 非 `fuzz` job 用 `nightly`、macOS runner 改 `macos-latest` 或未批准 `macos-14`
   → exit 1 且 `FAIL` 定位到 workflow/job/step；
   `qa-scheduled.yml` 的 `fuzz` job `nightly` 放行；缺 PyYAML → exit 2。
   CI `workflows` job 与 release-preflight `workflows` 步骤配置正确（action SHA 全 40 位、
   准备 PyYAML、`continue-on-error: true`、Summary env/verdict/表格均含 `WORKFLOWS`）。
9. **独立 STUN TLS/DTLS 与安全监听门禁**：`cargo test`（lean）与 `cargo test --all-features`
   均全绿；`check-docs.sh --no-build` 覆盖新 flags（`--stun-tls-listen` / `--stun-dtls-listen`）
   与条件指标（`rstun_stun_tls_reload_total` / `rstun_stun_tls_cert_expires_seconds` 登记在
   `CONDITIONAL_METRICS`，不绕过门禁）；真实 TLS/DTLS 测试使用明确 ≥2s 超时且无固定短 sleep
   （握手 5s/读取 5s），覆盖匿名/鉴权/ALPN/不匹配握手失败、TURN 方法 400、热载失败保留旧材料、
   指标作用域四态与 `/healthz` listeners 计数；默认无新 flag 的字节/监听/指标/env 不变。
10. **RFC SHOULD/边缘兼容门禁**：`--rfc3489-compat`（含 `RSTUN_RFC3489_COMPAT`）默认关闭零变化、
    UDP 经典帧/互斥启动失败/DTLS 500 边界、RFC 8489 §11 独立 STUN 与 TURN DTLS 无 cookie 500、
    §14 长度/UTF-8 运行期与启动校验、`USERHASH` legacy/explicit MD5、MI-SHA256 不截断、服务端
    文案 <128 字符；`check-docs.sh --no-build` 覆盖新 flag 且不通过 allowlist 绕过；`cargo test`
    与 `--all-features`、clippy/fmt、lab probe/auth/abuse/turn 回归；文档 `400` 非 Binding 偏离
    正确引用 RFC 5389 §7.3 / RFC 8489 §6.3。

11. **coturn 运维对等门禁**：`--allow-anonymous-stun` / `--no-stun` / `--no-udp`（含三个 `RSTUN_*` 映射）默认关闭、校验先于绑定、启动日志、真实 UDP/TCP 与 full 下 TURN TLS/DTLS 连接测试全部覆盖；`docs/book/src/cli.md` 两个 help 片段用真实二进制重生成并逐 token 一致；`check-docs.sh --no-build` 通过，coturn 非 rstun 对照 flag（`--secure-stun` / `--no-tcp` / `--no-tls` / `--no-dtls` / `--stun-only`）仅在 `ALLOW_NON_RSTUN` 逐条登记理由，不绕过 allowlist；测试计数与实测一致（lean 418 / full 446），全量 fmt/clippy（lean、`--features tls`、`--all-targets --all-features`）/test/`git diff --check` 与 lab `probe`/`auth`/`abuse`/`turn --tls --dtls` 全绿。

## 7. Wrong vs Correct

#### Wrong
```python
if total > count * 1.15:            # 200*1.15 == 229.999… → 230 被误判
    fail(...)
after_value = after.get(key, 0.0)   # 缺失当 0 → 负 delta / 空断言
```

#### Correct
```python
limit = count * 135 // 100          # 整数、>3σ
if total > limit:
    fail(...)
if key not in after:
    fail(f"counter missing: {key}")
```
