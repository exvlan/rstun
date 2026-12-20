# FAQ

## 装了却没反应，客户端拿不到映射地址？

先自检协议层，再怀疑网络：

```bash
bash script/ci/rstun-smoke.sh <ip>:3478 --tcp
```

返回 `0x0101` 说明服务端应答正常，问题在执行路径上：安全组 / 防火墙没放行 UDP、
云主机 EIP 是 1:1 NAT（要绑网卡上的私网地址）、或者该 EIP 的 UDP 回程被云侧丢弃
（见 [RFC 5780 的「回程可用」](nat-discovery.md#部署前先确认回程可用)）。

## 老客户端（RFC 3489）不带 magic cookie，收不到响应？

`--mapped-address` **不接受**这类客户端：它只让现代 Binding 响应额外带 `MAPPED-ADDRESS`，
无 magic cookie 请求仍按 `BadCookie` 丢弃。需要兼容老客户端请显式开启 `--rfc3489-compat`
（仅普通明文 UDP；只回经典 `MAPPED-ADDRESS` 成功响应，不能与鉴权 / `--turn` /
`--alternate-server` 组合）。详见 [协议行为 · RFC 3489 经典客户端兼容](protocol.md)。

## DTLS 会话里收到无 magic cookie 的 STUN 请求会怎样？

按 RFC 8489 §11 回标准 `500 Server Error`（带 magic cookie 与请求 transaction id，固定 40
字节；method 取自请求）。无 cookie 的 indication 静默丢弃。独立 STUN DTLS 与 TURN DTLS 行为
一致；`--rfc3489-compat` 不适用于 DTLS，TCP/TLS 上无 cookie 请求也不按 RFC 3489 处理。

## 开了 `--realm` 之后 ICE 探测全挂了？

**预期行为**：开鉴权后无凭据的 ICE 连通性检查会收到 401。注意 **coturn 默认不这样**：
coturn 需要额外开启 `--secure-stun` 才会对无凭据 Binding 强制认证，默认匿名 Binding 仍回 200。
本服务默认“配了凭据即保护 Binding”（等价 coturn 常开 `--secure-stun`）；需要在配了 TURN 长期
凭据的同时保留匿名 ICE/Binding，可显式开启 `--allow-anonymous-stun`（仅 `--turn` 下可用，TURN
方法仍强制长期凭据，带错误凭据属性的 Binding 也按匿名 200 处理；与 `--no-stun`、
`--alternate-server` 互斥）。只做 STUN 且要匿名就不要配凭据。放大面（401 = 108 字节）要求
**同时**开限速，见[鉴权](auth.md)。

## 只想跑 TURN（应答 TURN 但忽略 STUN Binding）？

开启 `--no-stun`（要求 `--turn`）：所有入口（明文 UDP/TCP、TURN TLS/DTLS）上的现代 Binding
请求都**无响应**并计入 `ignored`，TURN 方法、ChannelData、中继/配额/指标不变；TURN DTLS 上无
cookie 的 Binding 也不回 500（无 cookie TURN 方法仍回 500）。stream 连接保持打开，后续 TURN
帧照常处理。它与 `--allow-anonymous-stun`、`--rfc3489-compat`、独立 STUN TLS/DTLS、
`--alternate-server`/`--alternate-allow-anonymous`、RFC 5780 `--alt-*` 与 STUN-only 选项互斥。

## 怎么做到只开 TCP 或只开 TLS/DTLS（关闭普通明文 UDP）？

加 `--no-udp`：不绑定普通明文 UDP 监听（含默认 `0.0.0.0:3478`），但 TURN 中继内部 UDP socket
与显式 `--turn-dtls-listen` / `--stun-dtls-listen` 保留。必须至少保留一个其他客户端入口，例如
`--no-udp --tcp`（TCP-only STUN/TURN），或 `--turn --turn-tls-listen <addr> --tls-cert ... --tls-key ...`
（TLS-only）。`--no-udp` 不能与 `--rfc3489-compat`、RFC 5780 `--alt-listen`/`--alt-peer`/
`--alt-port` 组合。coturn 的 `--no-tcp`/`--no-tls`/`--no-dtls` 在 rstun 对应“不传相应 opt-in
监听 flag”，`--stun-only` 对应“不传 `--turn`”。详见 [CLI](cli.md) 与 [TURN](turn.md)。

## 限速是不是误伤了 NAT 后的用户？

桶按**归一化后的源 IP** 计，NAT 后所有设备共享出口 IP，也就共享一个桶。给出口网段加
`--allow 203.0.113.0/24`（只跳过每源桶，全局限速与在途上限仍生效）。排查步骤见
[抗滥用 · NAT 误伤排查](rate-limit.md#nat-误伤排查)。

## 为什么 README 里没有完整的协议表了？

行为表**只在文档站维护**（本页所在的书），README 只留摘要 + 链接，避免两处漂移。
`bash script/ci/check-docs.sh` 会检查 help 片段、参数名、指标名与链接。

## `rstun server --version` 报错？

`--version` 只在**二进制级**：版本串只有一个来源，避免「子命令报另一个版本」。
CI、镜像、包管理器自检一律用 `rstun --version`。

## lean 与 full 怎么选？

- **lean**（`cargo build`、`cargo install rstun`、brew、deb）：STUN + TURN(UDP/TCP) + REST + 带宽。
- **full**（`--features full`、Release 的 `rstun-full-*`、镜像）：再加 `turns:`/独立 STUN over
  TLS 与 DTLS 1.2。

同一版本的两种构建 `--version` 相同，区分看启动日志的 `features="lean"` / `features="tls,dtls"`。
lean 上给 `--turn-tls-listen`/`--stun-tls-listen` 会**明确拒绝启动**并提示 feature 名与
`--features tls,dtls`；`dtls` feature 缺失时给任一 DTLS 监听同理。

## TLS/DTLS 用哪种证书？

TLS（`--turn-tls-listen` / `--stun-tls-listen`）接受常规 RSA / ECDSA 证书；**DTLS 的私钥必须是
PKCS#8 且算法为 ECDSA P-256 或 Ed25519**（`webrtc-dtls` 的限制），且该规则只在本次启动配置了
**任一 DTLS 监听**（`--turn-dtls-listen` 或 `--stun-dtls-listen`）时才应用 —— 只开 TLS 时 RSA
证书必须被接受（Let's Encrypt 的默认形态）。四类安全监听共享 `--tls-cert`/`--tls-key` 成对材料
与 `--tls-cert-poll` 热加载；材料在**启动时**解析，坏证书/坏密钥对直接 exit 1，绝不降级明文。

## TURN 能通但中继数据收不到？

relay 端口段要放行 **UDP 双向**（与 coturn 同理），并避开 `net.ipv4.ip_local_port_range`
的重叠区间。TLS 要放行 TCP、DTLS 要放行 UDP —— 常见失败是「只放了 TCP 5349」。独立 STUN TLS
建议放行 **TCP 5349**、独立 STUN DTLS 建议放行 **UDP 5349**（见 [TURN 部署注意](turn.md) 与
[协议行为](protocol.md)）。

## 独立 STUN over TLS/DTLS 怎么开？ALPN 怎么协商？

```bash
rstun server --listen 0.0.0.0:3478 \
  --stun-tls-listen 0.0.0.0:5349 --stun-dtls-listen 0.0.0.0:5349 \
  --tls-cert /etc/rstun/cert.pem --tls-key /etc/rstun/key.pem
```

不需要 `--turn` 或鉴权（配置凭据时同样走 401/438 鉴权）。TLS 监听通告 ALPN `stun.nat-discovery`
（TURN TLS 是 `stun.turn`）：客户端提供匹配 ALPN 会协商成功，**不提供 ALPN 仍兼容**
（`openssl s_client` 直接能连），仅提供不匹配 ALPN 时握手失败。**DTLS 不协商 ALPN**：
`webrtc-dtls 0.12` 没有 ALPN 扩展 API，STUN DTLS 与 TURN DTLS 保持专用端口（不支持同端口嗅探）；
后续依赖升级支持后再补。独立 STUN DTLS 仍可用 401/200 鉴权、匿名 Binding 与 `--fingerprint` /
`--no-software-attribute`，只是不协商 ALPN。详见 [协议行为](protocol.md) 与 [TURN](turn.md)。

## `docker pull` 401？

新包默认 private：有凭证可拉、匿名 401。「我这边能 pull」是因为本机已登录。
见[容器 · 包可见性](docker.md#包可见性)。

## 能替代 coturn 吗？

需要 ACME 自动证书、多租户数据库时**不能**，请继续用 coturn。TCP allocation（RFC 6062，
`--turn-tcp-relay`，默认关）已支持出站与被动双向，不再是替代 coturn 的障碍。
差异表见 [TURN · 与 coturn 的差异](turn.md#与-coturn-的差异)。
