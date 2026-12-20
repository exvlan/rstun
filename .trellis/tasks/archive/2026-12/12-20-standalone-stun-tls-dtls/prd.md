# 独立 STUN over TLS/DTLS listener 与 ALPN

## Goal

为 STUN Binding 增加独立的 TLS-over-TCP 与 DTLS-over-UDP 监听能力，不再依赖 `--turn` 或长期凭据：
运维可直接提供证书启动 `stuns:`/DTLS STUN 服务，同时复用现有协议决策、限速/反射防护、鉴权、
FINGERPRINT/SOFTWARE 开关与证书热加载；并按 RFC 7443 在 TLS 监听上支持 ALPN 角色协商
（`stun.nat-discovery` / `stun.turn`）。默认 STUN-only（不带任何新 flag）行为与字节保持完全不变。

## Requirements

- **新监听 flags（独立于 `--turn`）**
  - 新增 `--stun-tls-listen <ADDR>`（可重复）与 `--stun-dtls-listen <ADDR>`（可重复），
    分别接收 STUN over TLS-over-TCP 与 STUN over DTLS-over-UDP；不要求 `--turn`，也不要求
    配置鉴权（匿名 Binding 可用，配置鉴权时正常走既有认证/401/438/bid-down）。
  - 二者分别需要 `tls` / `dtls` 构建 feature；lean 构建给出时必须启动失败并明确提示
    `--features tls,dtls`，不得静默降级为明文。
  - 二者都需要 `--tls-cert` + `--tls-key` 成对材料；`--tls-cert`/`--tls-key`/`--tls-cert-poll`
    现在可配合四类安全监听（`--turn-tls-listen` / `--turn-dtls-listen` /
    `--stun-tls-listen` / `--stun-dtls-listen`）任一使用；无任何安全监听时给出仍启动失败；
    `--turn-tls-listen`/`--turn-dtls-listen` 仍要求 `--turn` 与长期凭据。
  - DTLS 材料规则沿用现有约束（PKCS#8、ECDSA P-256 或 Ed25519；仅当本次启动配置了任一 DTLS
    监听时才应用，TLS-only 仍接受 RSA）。证书热加载（`SIGHUP` + `--tls-cert-poll`）对新监听
    同样生效，新连接用新材料、已建立会话保持旧材料。
  - 新 flags 加入 `RSTUN_*` 环境变量映射（`RSTUN_STUN_TLS_LISTEN` / `RSTUN_STUN_DTLS_LISTEN`），
    支持重复列表 CLI 优先/空值忽略/非法值启动失败。
  - 新增监听全部先绑定后服务：任一端口绑定失败 → 启动失败，不启动一半监听；监听参与现有 drain/
    health listener 计数（`/healthz` 的 listeners 数包含新监听）。

- **协议行为与边界**
  - STUN over TLS listener 使用 STUN 流分帧（RFC 8489 §6.2.2/§7.2.2），只处理 STUN Binding
    决策路径（同 `--turn-tls-listen` 的 Binding 回退语义）；不提供 TURN 中继方法（无 `--turn`
    或 `--turn` 开启时 TURN 方法在该监听上按既有不支持方法路径处理）。
  - STUN over DTLS listener 使用 DTLS 1.2 datagram 分帧（一个 datagram 一个 STUN 消息），只处理
    STUN Binding 决策路径；不提供 TURN/ChannelData。
  - 两个新监听都复用 `decide_guarded`：鉴权（短期/长期/401/438）、300 严格/匿名、FINGERPRINT
    校验/输出、`SOFTWARE` 开关、`MAPPED-ADDRESS`、420/400/500 等行为与现有 STUN 路径一致；
    请求计数沿用既有 `transport="tcp"`（TLS）与 `transport="udp"`（DTLS）口径。
  - 限速/在途/反射防护沿用既有准入：TLS 连接占用连接级 in-flight 槽位并在每帧检查速率桶；
    DTLS 会话占用 in-flight 槽位、每 datagram 检查速率桶并在发送响应前释放；`--max-inflight`
    超限拒绝连接/关闭 DTLS 会话；握手 5 秒超时。
  - RFC 5780 的 UDP 专用行为不在新监听上扩展：TLS 上 `CHANGE-REQUEST`/`RESPONSE-PORT` 沿用
    TCP 语义忽略并原连接应答；DTLS 沿用现有 DTLS Binding 回退的决策语义（文档明确边界，
    `PADDING` 等通用属性仍按既有规则处理）。

- **ALPN（RFC 7443）**
  - 独立 STUN TLS 监听通告 ALPN 标识 `stun.nat-discovery`；TURN TLS 监听通告 `stun.turn`。
  - 客户端提供匹配 ALPN 时握手协商成功并选中对应标识；客户端**不提供 ALPN** 时保持兼容并允许
    握手（普通 `openssl s_client` / 现有客户端）；客户端仅提供不匹配 ALPN 时握手因
    `no_application_protocol` 失败（rustls 行为），不得误协商成另一个角色的协议。
  - 当前 `webrtc-dtls 0.12` 不支持 ALPN 扩展协商（已核对依赖源码）；独立 STUN DTLS 与 TURN DTLS
    监听保持专用端口、不协商 ALPN，文档明确登记该边界与后续升级路径，不新增依赖/不修改上游。
  - ALPN 配置随证书材料一起由共享加载/热加载路径构建：TLS 角色使用各自 ALPN 列表，证书轮换后
    新连接使用新配置；既有 TURN TLS/DTLS 无 ALPN 客户端不受影响。

- **文档、观测与规格**
  - 更新 `docs/book/src/{cli,protocol,auth,turn,rate-limit,faq}.md`（新增快速使用/证书/ALPN/
    边界）、`README.md`（摘要、feature/快速开始、指标表、测试计数）、`docs/interop-matrix.md`
    （如探针/测试证据变化）；`.trellis/spec/backend/{turn,ops,auth,protocol-errors,quality-gates,index}.md`
    同步契约（含新 flags/env/ALPN/材料规则/测试要求）。
  - 运行期观测清晰：证书生成/热载与到期指标按监听角色输出（保留既有
    `rstun_turn_tls_reload_total`/`rstun_turn_tls_cert_expires_seconds` 仅 TURN 安全监听时语义，
    为 STUN 安全监听增加对应 `rstun_stun_tls_reload_total{result=ok|failed}` 与
    `rstun_stun_tls_cert_expires_seconds`（仅配置 STUN TLS/DTLS 监听时出现），两者共享同一
    热载计数与到期值；握手失败仍只记 debug 日志/既有退出日志口径，不新增高基数标签）。
    更新 `ops.md`、README 指标表、`script/ci/check-docs.sh` 所需文档门禁。
  - 不改变默认（无新 flag）监听集合、响应字节、指标族与 env 行为。

## Out of Scope

- 不实现 DTLS ALPN 扩展协商（依赖 `webrtc-dtls` 上游能力；文档登记边界）。
- 不实现同一端口上明文/TLS 或 STUN/TURN 的自动嗅探（按端口显式角色）；不实现 `secure-stun`
  解耦、`--no-stun`、传输关闭开关、OAuth、ACME/OCSP、多租户/数据库、新运行期依赖。
- 不改变 P1/P2/RFC 8489 已实现的协议判定、TURN 中继语义、cluster 端口集合/ownership 规则
  （独立 STUN 监听不参与 TURN 集群 ownership；文档写明）。
- 不改 workflow/发布历史/`CHANGELOG.md` 历史条目。

## Acceptance Criteria

- [x] `--stun-tls-listen` 与 `--stun-dtls-listen` 无需 `--turn`/鉴权即可启动并真实服务 Binding；
      lean 构建给任一 flag 启动失败并含对应 feature 与 `--features tls,dtls` 提示；half cert/key、
      无安全监听给 cert/key/`--tls-cert-poll` 均启动失败且文案指向四类监听；`--turn-tls-listen`/
      `--turn-dtls-listen` 仍要求 `--turn`；env `RSTUN_STUN_TLS_LISTEN`/`RSTUN_STUN_DTLS_LISTEN`
      映射/CLI 优先/空值/非法值测试通过。
- [x] 真实 TLS 连接测试：匿名 Binding 200 + `XOR-MAPPED-ADDRESS`（无 `--turn`）；ALPN 客户端
      `stun.nat-discovery` 协商成功，无 ALPN 兼容成功，仅不匹配 ALPN（如 `stun.turn`）握手失败；
      TURN TLS 监听以 `stun.turn` 协商成功且不误接受 `stun.nat-discovery`；带鉴权/`--fingerprint`/
      `--no-software-attribute` 的经 TLS Binding 行为与明文路径一致。
- [x] 真实 DTLS 连接测试：匿名 Binding 200 + `XOR-MAPPED-ADDRESS`；可选带长期/短期凭据走
      401/200；`--turn` 未开启时该监听不处理 TURN；DTLS 材料/握手超时/在途拒绝语义与现有
      安全监听一致；文档明确 DTLS 不协商 ALPN 的上游限制。
- [x] 证书热加载对新监听生效（SIGHUP/轮询触发、新材料用于新连接、失败保留旧材料），且只配置
      STUN 安全监听时 reloader/热载指标/到期指标正常出现；TURN 安全监听指标只在 TURN 安全监听时
      出现；`/healthz` listeners 计数包含新监听；默认无新 flag 时行为/字节/指标不变。
- [x] 文档/规格/README/check-docs 全绿并记录新 flags、env、ALPN 标识与限制、DTLS ALPN 边界、
      证书/材料/热载、端口/防火墙建议（TLS TCP 5349 建议、DTLS UDP 5349 建议）与既有差异；
      测试计数按实际同步。
- [x] 门禁全绿：`cargo fmt --check`、`cargo clippy --all-targets --all-features -- -D warnings`、
      `cargo test`、`cargo test --all-features`、`bash script/ci/check-docs.sh --no-build`、
      `git diff --check`；按需运行 `rstun-interop.sh probe/auth`、`rstun-abuse.sh --no-build`、
      TURN lab（`rstun-turn.sh --tls/--dtls` 相关项）确认无回归；冷复核通过后提交推送并归档。
