# 26.411.100 发布审计（规划阶段）

- 日期：2026-12-21
- 基线：`HEAD=origin/main=d85676a`（`chore(task): archive 12-21-coturn-ops-parity`）
- 当前版本：`Cargo.toml` `version = "26.410.111"`
- 目标版本：`26.411.100`（用户已确认）
- 结论：目标版本格式符合 `YY.QMM.Mmpp`，严格大于当前值；本地/远端无 `rstun-v26.411.100` tag，
  crates.io `GET /api/v1/crates/rstun/26.411.100` 返回 404。可以进入发布前准备工作，但本任务不执行
  bump/tag/publish。

## 1. 目标版本占用检查

```text
$ git tag -l 'rstun-v26.411.100'
（无输出）

$ gh api repos/exvlan/rstun/git/ref/tags/rstun-v26.411.100 --jq .ref
gh: Not Found (HTTP 404)

$ curl -s -o /dev/null -w '%{http_code}\n' -A 'rstun-release/1.0' \
    https://crates.io/api/v1/crates/rstun/26.411.100
404
```

`release-prep` 版本单调校验（`26.410.111 → 26.411.100`）按元组比较：`26.411.100 > 26.410.111`。

## 2. 自 `26.410.111` 以来的提交与变更范围

`git log rstun-v26.410.111..HEAD --reverse --format='%h %s'`（节选，按任务实现与归档提交归并）：

- `089699e docs(changelog): 补回下一版 Unreleased 段`
- `d1000d0 docs(release): 修正 Release 说明开场白`（`release.yml` 开场白改为 STUN/TURN 与
  RFC 5780 `--alt-listen`/`--alt-peer` 联邦口径）
- `12-20-stun-p1-compliance`：`231bdaa`
- `12-20-stun-p2-parity`：`68dd989`
- `12-20-rfc8489-auth-compliance`：`ac4bc64`
- `12-20-standalone-stun-tls-dtls`：`364abfb`
- `12-20-rfc-should-edge-compat`：`6f69539`
- `12-21-coturn-ops-parity`：`379459b`
- 其余为上述任务的规划/验证/归档提交（`.trellis/**`），不写入用户可见 changelog。
- `12-20-stun-standard-gap-analysis` 研究文档与归档，无运行时变更。

注：Helm RFC 5780 联邦、contrib 示例、lab/check-docs 门禁、workflow 固定点门禁、docs/issues 三分区等
已包含在 `26.410.111` 的发布提交 `c1db73e` 中（`git merge-base --is-ancestor ... rstun-v26.410.111`
均为真），**不重复写入下一版 changelog**。

### 待汇总的能力项（详见各任务 `prd.md` / `research/verification.md`）

1. **P1 STUN 合规修复**：默认严格 300（需鉴权成功、匹配完整性属性签名、同址族；无鉴权配置拒绝启动
   `--alternate-server`）；`--alternate-allow-anonymous`（`RSTUN_ALTERNATE_ALLOW_ANONYMOUS`）opt-in
   保留 legacy 匿名 300；RFC 5780 响应必带 `MAPPED-ADDRESS`、无 plan/非 plan UDP `CHANGE-REQUEST` 回
   420 + `UNKNOWN-ATTRIBUTES(0x0003)`、单实例 `--alt-listen --tcp` 四 TCP 地址可达；MI 后属性按
   RFC 忽略（保留 MI-SHA256/FINGERPRINT 例外）；`REFLECT_ALLOWANCE` 32→48。
2. **P2 STUN 对等小项**：`--fingerprint` / `RSTUN_FINGERPRINT`（响应末尾 FINGERPRINT，含错误路径，
   500/TURN 边界）；`--no-software-attribute` / `RSTUN_NO_SOFTWARE_ATTRIBUTE`（STUN 成功响应去掉
   SOFTWARE，TURN 仍带）；TURN TLS/DTLS 上 Binding 真实连接测试（401/签名 200）与测试证书夹具；
   coturn 对照措辞修正为需 `--secure-stun`。
3. **RFC 8489 鉴权合规**：短期凭据 `MESSAGE-INTEGRITY-SHA256`；响应只回单一完整性属性（按请求选择
   MI/MI-SHA256）；长期请求验签优先级；nonce cookie（`obMatJos2` + 24 位安全特性，位 0/1 置位）与
   源 IP:port 绑定；`PASSWORD-ALGORITHMS` bid-down → 400；长期检查顺序（缺属性 400 → nonce 401 →
   bid-down 400 → 身份/MAC 401 → 过期 438）；OpaqueString 文档口径；旧版签发 nonce 升级后失效，
   客户端收 401 自动重试。
4. **独立 STUN over TLS/DTLS**：`--stun-tls-listen` / `--stun-dtls-listen`，无需 `--turn`/凭据；共享
   cert/key/poll/热载；TLS ALPN `stun.nat-discovery`（TURN TLS 为 `stun.turn`，无 ALPN 兼容）；
   DTLS 不协商 ALPN；条件指标 `rstun_stun_tls_*` / `rstun_turn_tls_*`；`--stun-*` 不参与 TURN 集群。
5. **RFC SHOULD/边缘兼容**：`--rfc3489-compat` / `RSTUN_RFC3489_COMPAT`（仅显式、仅普通明文 UDP，
   经典响应复制 cookie/txid、只带 `MAPPED-ADDRESS`、经典 420/400，互斥鉴权/TURN/alternate）；
   DTLS 无 cookie 请求 500（独立 STUN 与 TURN DTLS，`--rfc3489-compat` 不作用于 DTLS）；认证属性
   长度/UTF-8 边界（USERNAME <509 bytes、TEXT <128 chars）与 `USERHASH`/MI-SHA256 截断测试；
   非 Binding 400 作为已登记偏离；SOFTWARE 可配置口径；未实现边界登记。
6. **coturn 运维对等**：`--allow-anonymous-stun` / `RSTUN_ALLOW_ANONYMOUS_STUN`、`--no-stun` /
   `RSTUN_NO_STUN`、`--no-udp` / `RSTUN_NO_UDP`（均默认关闭，需 `--turn` 或显式入口约束，启动校验
   先于绑定，开启日志；`--no-stun` 下所有入口 Binding 无响应计 ignored、stream 保持、DTLS
   cookieless Binding 不 500、TURN 仍 500；`--no-udp` 仅关普通明文 UDP，保留显式安全监听）。
7. **发布说明/文档**：`release.yml` Release notes 开场白修正；测试计数 lean 418 / full 446；
   `check-docs --no-build`：23 markdown / 2 help 片段 / 63 flags / 20 metrics（以实际运行输出为准）。

## 3. 发布流程事实与发现的文档偏差

### 3.1 preflight 的版本输入是“当前”，不是“目标”

- `.github/workflows/release-preflight.yml`:
  - 输入描述：`version`「必须等于 `Cargo.toml` 的 `version`」；
  - 第一步 `bash script/ci/check-version-pins.sh --version "$VERSION"`；
  - `script/ci/check-version-pins.sh` 断言 `WANT == manifest_version`，否则 exit 1。
- 上一版实际运行证据：
  - preflight run `50581382317`（2026-12-20 04:33 UTC，`success`，job 名 `preflight (26.410.110)`）
    当时 `Cargo.toml` 是 `26.410.110`（`git show c1db73e^:Cargo.toml` 可证）；
  - 随后 release-prep run `50581386219` 预演 `26.410.111`（`dry_run=true`），run `50582704652`
    正式执行（`dry_run=false`），产生 tag `rstun-v26.410.111` 对应提交 `c1db73e`
    （`chore(release): 26.410.111`）。
- 因此本次正确顺序：
  1. preflight 用 `26.410.111`（当前 `Cargo.toml`）跑主分支当前树全绿；
  2. `release-prep` 用目标 `26.411.100` 先 `dry_run=true` 看 diff；
  3. 用户显式确认后 `dry_run=false`。
- 现状偏差：
  - `README.md` 发版章节写 `Run workflow，version 填同一个号`，容易被理解为与 prep 同一目标版本；
    实际预检传 `26.411.100` 会在第一步 `check-version-pins` 失败。
  - `.trellis/spec/backend/release-artifacts.md` 只写 `version=<x.y.z>`，未区分 preflight 当前版本与
    prep 目标版本；`release-split-checklist.md` 仅写「与 Cargo.toml 一致」，不够明确。
  - 计划在本任务中只修正文档/规格描述，不改 workflow 逻辑。

### 3.2 release-prep 行为摘要

- 输入版本必须严格大于当前 `Cargo.toml`：`26.411.100 > 26.410.111` 通过。
- 要求 `CHANGELOG.md` 存在 `## Unreleased` 且无 `## 26.411.100`；会将其改为 `## 26.411.100`。
- `dry_run` 默认 `true`（只改 runner 临时工作树并打印 diff；不 commit/push/tag/dispatch）；
  `dry_run=false` 才 commit（9 文件：`Cargo.toml`、`Cargo.lock`、`CHANGELOG.md`、`README.md`、
  `docs/book/src/docker.md`、`contrib/k8s/deployment.yaml`、`contrib/docker/compose.yaml`、
  `contrib/helm/Chart.yaml`、`contrib/helm/values.yaml`）、push main、打 annotated tag
  `rstun-v26.411.100`、dispatch `release.yml --ref tag` 和 `docs.yml`。
- tag 已存在直接失败、绝不 force；版本不单调直接失败。

### 3.3 发布后验收与收尾

- `release.yml` 从 tag 构建四平台 lean/full、8 zip + 2 SBOM + formula + 2 deb（13 核心），签名时加
  `SHA256SUMS` + 3 bundle = 17 资产；镜像双架构 manifest 并签名；crates.io 幂等发布。
- `post-release-verify` 默认 `require_signature=true`、`require_tap=true`；需等 tap 同步（CDN 缓存在
  verify 中会轮询约 6 分钟）。
- 正式发版后须另开任务/提交补回 `## Unreleased`，供下一版 `release-prep` 使用。

## 4. 文档/计数核对要点

- 版本钉死点 6 处当前均应为 `26.410.111`（`check-version-pins.sh` 校验）；本任务不改。
- 历史门槛 `26.410.111+`（RFC 5780 联邦 / Helm values 注释 / contrib 示例与文档）保持历史事实，不
  误改为 `26.411.100+`。
- 当前测试/文档计数：README 与 quality-gates 记录 lean 418 / full 446；`check-docs --no-build` 预期
  23 markdown / 2 help 片段 / 63 flags / 20 metrics；本任务实施前以实际运行输出核对。
- 新开关/env 对照：P1（`--alternate-allow-anonymous`/`RSTUN_ALTERNATE_ALLOW_ANONYMOUS`）、P2
  （`--fingerprint`/`RSTUN_FINGERPRINT`、`--no-software-attribute`/`RSTUN_NO_SOFTWARE_ATTRIBUTE`）、
  RFC SHOULD（`--rfc3489-compat`/`RSTUN_RFC3489_COMPAT`）、安全监听（`--stun-tls-listen` /
  `--stun-dtls-listen`）、coturn 运维（`--allow-anonymous-stun` / `RSTUN_ALLOW_ANONYMOUS_STUN`、
  `--no-stun` / `RSTUN_NO_STUN`、`--no-udp` / `RSTUN_NO_UDP`）。
