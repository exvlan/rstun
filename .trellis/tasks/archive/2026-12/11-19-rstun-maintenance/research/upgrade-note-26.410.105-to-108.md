# rstun 升级说明：`26.410.105` → `26.410.108`

> 面向 EXVlan 运维。跨过 `.106`、`.107`、`.108` 三个版本，**默认行为零变化**：不改 `args`、
> 不改端口、不改 relay 段，只换镜像 digest 即可。下文含累计差异、切换步骤、验证、回滚，
> 以及（可选的）多实例启用条件。
>
> 出具时间：2026-12-03 ｜ 上游仓库：`exvlan/rstun` ｜ 正式版 Release：`rstun-v26.410.108`

## 1. 一句话结论

| 项 | 说明 |
| --- | --- |
| 是否必须升 | 不必须。不升没有安全或协议缺陷。 |
| 升级收益 | ① 产物与镜像**可验签**（cosign keyless）；② `--turn-tcp-relay` 打开时支持 **RFC 6062 被动模式**；③ 新增**多实例**（`--cluster-*`，默认关闭）与配套 Helm 护栏；④ 依赖与 CI 收紧（含已撤回 crate 规避、`cargo audit` yanked 硬失败）。 |
| 风险 | 低：不启新 flag 时两版默认路径字节一致（`frozen` 3 配置 × 17 请求与基线逐字节相同）。 |
| 停机 | 有，短（`Recreate` 单 Pod，hostNetwork 占用 3478/3479，无法原地滚动）。建议维护窗口。 |

## 2. 版本差异（累计）

| 版本 | 变化 | 对默认部署的影响 |
| --- | --- | --- |
| `26.410.105` | 当前生产 | — |
| `26.410.106` | Release 产物开始 **cosign keyless 签名**（`SHA256SUMS` + 3 个 bundle + 镜像按 manifest digest 签名）；预发布版本标 `prerelease`；deb 文件名统一 `-` | 无（只是产物多了 `.bundle` 与验证方式） |
| `26.410.107` | **RFC 6062 被动模式**（`ConnectionAttempt`）：peer 主动连入 relay 时通知控制连接；`turnutils_uclient -T`/`-P` 均可完成 | 无（`--turn-tcp-relay` 仍**默认关闭**；关闭时行为与 `.105` 一致） |
| `26.410.108` | **TURN 多实例**（`--cluster-listen` 等，默认关闭）；Helm 多副本误配护栏与 `cluster.deployments` 渲染；文档与依赖/CI 修复（`sha2 0.11.3`、`clap 4.6.10`、`pin-project-lite 0.2.19`；`RUSTSEC-2026-0620` 评估为不可达并写明豁免依据） | 无（`--cluster-*` 不写时不建任务/监听，与 `.107` 逐字节一致） |

镜像 digest：

```
26.410.105  ghcr.io/exvlan/rstun@sha256:8882b71cd08b0d1afede0010551ae358d7a0bdcbd78ec84d92023484b06f888c
26.410.106  ghcr.io/exvlan/rstun@sha256:9cfc500ad56002f4ecd8c43d36a51991882df2b093db42e6a1542c2a75a9bf42
26.410.107  ghcr.io/exvlan/rstun@sha256:c410cb68285accfb3e147ed2a905094828543a65476159d079ae855581faadef
26.410.108  ghcr.io/exvlan/rstun@sha256:8d9cd5797400c7a722e3d9ce9c429f006a2c9f5d49efc0e508192dd691f33ddf   ← 建议目标
```

> 生产请**钉 digest**而不是 tag：`latest` 会随新版本移动。
> `.108` 已同步到 `/releases/latest`、crates.io、Homebrew tap（`version "26.410.108"`），
> `post-release-verify` 14/14 步通过（含产物与镜像 keyless 签名校验）。

## 3. 升级前检查（只读，5 分钟）

```bash
# 1) 新镜像已发布且多架构可用（应看到 amd64/arm64 两个 manifest）
docker buildx imagetools inspect ghcr.io/exvlan/rstun@sha256:8d9cd5797400c7a722e3d9ce9c429f006a2c9f5d49efc0e508192dd691f33ddf

# 2) 二进制自报版本（可选，拉 lean 包即可）
gh release download rstun-v26.410.108 -R exvlan/rstun -p 'rstun-linux-x86_64-26.410.108.zip' -p 'SHA256SUMS'
sha256sum --ignore-missing -c SHA256SUMS && unzip -o rstun-linux-x86_64-26.410.108.zip
./rstun --version          # 期望：rstun 26.410.108+5b88fc

# 3) 记录当前线上 digest（回滚用）
kubectl -n <ns> get pod -l app.kubernetes.io/name=rstun \
  -o jsonpath='{.items[0].status.containerStatuses[0].imageID}{"\n"}'
```

可选：验证产物签名（身份是**逐字**字符串，不是正则）：

```bash
cosign verify-blob SHA256SUMS --bundle SHA256SUMS.bundle \
  --certificate-identity 'https://github.com/exvlan/rstun/.github/workflows/release.yml@refs/tags/rstun-v26.410.108' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
```

## 4. 切换步骤（Kubernetes，`Recreate` 单 Pod + hostNetwork）

```bash
# 1) 改镜像（钉 digest）
kubectl -n <ns> set image deployment/rstun \
  rstun=ghcr.io/exvlan/rstun@sha256:8d9cd5797400c7a722e3d9ce9c429f006a2c9f5d49efc0e508192dd691f33ddf

# 2) 观察（Recreate：旧 Pod 先停，新 Pod 再起）
kubectl -n <ns> rollout status deployment/rstun --timeout=180s
kubectl -n <ns> get pods -l app.kubernetes.io/name=rstun -w
```

若你们用的是清单文件而不是 `set image`，改 `deployment.yaml` 的 `image:` 后 `kubectl apply -f`，
效果相同（仓库 `contrib/k8s/deployment.yaml` 已钉 `.108`）。

**注意**：

- `Recreate` + `hostNetwork` 意味着**必然短暂断流**（旧 Pod 释放 3478/3479 后新 Pod 才能绑定）；
  `terminationGracePeriodSeconds: 20` 与 `--drain-timeout=5` 已是清单默认值，无需改。
- `imagePullPolicy` 若为 `IfNotPresent`，换 digest 会正常拉取（digest 变了）；不要改成 `Always`。
- 不要在同节点并行起第二个 Pod：hostNetwork 下会抢不到端口。
- 仍保持**单副本**即可：多实例是可选能力，不写 `--cluster-*` 时 `.108` 与 `.107` 行为一致。
  `contrib/helm` 在 `replicaCount > 1` 时会**模板期 fail**，避免 unintentional 多副本 TURN 静默坏掉。

## 5. 切换后验证（逐项可复制）

```bash
# 1) 版本与健康
kubectl -n <ns> exec deploy/rstun -- /usr/local/bin/rstun --version   # 视镜像内路径调整
kubectl -n <ns> port-forward deploy/rstun 9100:9100 &
curl -fsS http://127.0.0.1:9100/healthz && echo OK
curl -fsS http://127.0.0.1:9100/metrics | head -20

# 2) 端口形态（应为 UDP 3478 + TCP 3478；开了 TURN 还有 relay 段内的监听）
ss -lunp | grep -E ':3478|:4915[2-9]|:491[6-9][0-9]' | head
ss -ltnp | grep ':3478'

# 3) STUN Binding（RFC 5389，最小验证）
turnutils_stunclient <公网IP> ; echo "exit=$?"

# 4) TURN 分配（若线上开了 TURN；用你们已有的测试凭据）
turnutils_uclient -u <user> -w <pass> -y <公网IP> | tail -5
```

判据：`/healthz` 返回成功、3478 UDP/TCP 在听、`stunclient` 能拿到 `XOR-MAPPED-ADDRESS`、
uclient 的 `tot_send_msgs`/`tot_recv_msgs` 均 > 0 且 `lost packets 0`。

## 6. 回滚（3 分钟）

```bash
kubectl -n <ns> set image deployment/rstun \
  rstun=ghcr.io/exvlan/rstun@sha256:8882b71cd08b0d1afede0010551ae358d7a0bdcbd78ec84d92023484b06f888c
kubectl -n <ns> rollout status deployment/rstun
```

回滚不需要改任何配置：三版 `args` 完全兼容，`.106`–`.108` 新增的 flag
（`--turn-tcp-relay`、`--tls-cert-poll`、`--tcp-relay-ports`、`--cluster-*`）都可以不写。

## 7. 可选：多实例（`26.410.108` 新增，默认关闭）

**不写 `--cluster-listen` 就完全用不到**，以下仅为需要时参考。

### 7.1 能力

N 个实例在**不要求 5 元组粘性**的 LB 后仍能正确服务 TURN：确定性归属环（FNV-1a + 16 vnodes，
静态成员表）决定归属；`Refresh` / `CreatePermission` / `ChannelBind` / `Connect` 在非归属实例上
自动转发；同一 5 元组并发/重传 `Allocate` 只产生一份 allocation；TCP/TLS/DTLS 控制连接断开
立即释放归属实例上的 allocation；RFC 6062 出站/被动模式跨实例可用。

### 7.2 硬前提（不满足就不要上多实例）

1. **回程源地址必须稳定**（最重要）：客户端 connected UDP socket 只接受来自目标地址的响应，
   而 peer→client 数据由归属实例直接发出。必须落在以下之一：
   - **A. 每实例独立公网 IP**（客户端 DNS 拿到其中一个，直连该 IP）；
   - **B. 共享 VIP + DSR**（回程绕过 LB、源地址仍是 VIP，VIP 配在每个后端）；
   - **C. NAT 型 LB**（回程经 LB 转换，客户端看到的一直是 VIP）。
   - ✗ 纯 L4 轮询/哈希 LB 且回程不经 LB：**不支持**（客户端会丢弃响应），实现绕不过去。
2. **端口相同、IP 不同**：每个成员的 `--listen` / `--turn-tls-listen` / `--turn-dtls-listen`
   必须同端口不同 IP；成员间 `--cluster-listen` 需互通，公网或通配地址必须配 `--cluster-secret`。
3. **端口段**：UDP relay 段可共用（bind 失败自动分区）；若启用 RFC 6062，**每个成员的
   `--tcp-relay-ports` 必须独占且不重叠**（集群 + `--turn-tcp-relay` 时缺失会拒绝启动）。
4. **成员表静态**：所有成员配置完全相同的 `--cluster-peer <id>@<ip:port>` 列表（启动校验摘要）；
   改成员 = 排空重建，不支持在线迁移。配额/限速仍按实例计（全局上限 = N × 单实例）。
5. `--cluster-listen` 必须等于成员表里本实例那条的地址（`0.0.0.0` 会被拒）。

### 7.3 参考

- 清单：`contrib/k8s/multi-instance.yaml`（两节点 hostNetwork，同端口不同 IP，UDP/TCP 段已规划）；
- Helm：`contrib/helm` 支持 `cluster.deployments` 一次渲染 N 个 Deployment+Service、
  `cluster.existingSecret` 注入密钥，模板期校验重复 id / 端口不一致 / TCP 段重叠 / 同节点等；
- 行为真源：`docs/book/src/turn.md` 的「多实例」章节；
- 前提评估问卷与试用判据：见先前的 `multi-instance-brief-for-exvlan.md` 与
  `dev-26.410.108-dev.0-trial.md`（试用版 dev.0 与正式版在集群路径上一致；正式版额外含依赖/CI 修复）。

## 8. 已知差异与注意点

| 项 | 说明 |
| --- | --- |
| `--turn-tcp-relay` | `.107` 起支持被动模式，仍默认**关**；打开后 UDP 池与 TCP 池是两套（TCP listener 用 `SO_REUSEPORT`）。单实例无冲突；将来上多副本时必须每实例独占 TCP relay 段 |
| `EVEN-PORT(R=1)` | 每个 allocation 会**预留下一个奇数端口 30 秒**（RFC 8656 §7.2），紧端口段连续带 `EVEN-PORT` 分配撞 `508` 属规范行为，不是泄漏 |
| 指标 | `.105 → .108` **未新增指标名**；既有指标口径不变，`tcp_*` 相关计数在未开 `--turn-tcp-relay` 时恒为 0 |
| crates.io | `.108` 已发布且未撤回（`cargo install rstun --version 26.410.108`）；预发布 dev crate 已 yank |
| Homebrew | tap 已同步 `.108`（`brew install exvlan/rstun/rstun`） |
| 行为冻结 | 未启用新 flag 时，任何请求的响应字节与 `.105` 相同（`frozen` 基线逐字节比对） |
| 安全豁免 | `RUSTSEC-2026-0620`（`curve25519-dalek` AVX-512）评估为**不可达**（项目 stable 工具链不启用该后端 + x-only 不受影响），豁免依据与失效条件已写进仓库，不影响运行时行为 |

## 9. 需要你们确认的两件事

1. **切换窗口**（我们这边任何时间都可以配合；不需要改上游）。
2. **是否启用多实例**（`--cluster-*`）或 RFC 6062（`--turn-tcp-relay`）。默认建议**都不启**：
   与当前业务无关；若要上多实例，请先回答 `multi-instance-brief-for-exvlan.md` §3 的 5 个问题
   （LB 形态 / 是否可多 IP 同端口 / 回程源地址 / 是否真需要 / 是否需要 RFC 6062），确认落在
   A/B/C 后再在测试环境按 §7 验收。

升级过程若出现任何异常，把 `/metrics` 输出、`kubectl describe pod`、以及对应时间段的日志发我们，
我们按上游版本对比排查。
