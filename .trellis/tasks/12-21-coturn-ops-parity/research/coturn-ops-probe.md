# coturn 4.6.1 运维开关补充探测

- 日期：2026-12-21
- 目的：为任务 `12-21-coturn-ops-parity` 固定 `--secure-stun` / `--no-stun` / `--no-udp` 对照语义。
- 环境：Debian `coturn 4.6.1-2`（`/usr/bin/turnserver --version` → `4.6.1`）；临时 loopback 端口，
  进程结束后已停止。公共参数：`-n --no-cli --no-tls --no-dtls --listening-port=<p> --listening-ip=127.0.0.1 --lt-cred-mech --realm=example.org --user=u:p`。
- 探针：Python 发标准 20 字节 Binding Request（magic cookie + 随机 tid），UDP 与 TCP 各 1.2s 超时。

## 结果

| 配置 | UDP Binding | TCP Binding |
| --- | --- | --- |
| 仅长期凭据（不加 `--secure-stun`） | `0x0101` 成功（80B） | `0x0101` 成功（80B） |
| 长期凭据 + `--secure-stun` | `0x0111` 401（100B） | `0x0111` 401（100B） |
| 长期凭据 + `--no-stun` | 超时无响应 | 超时无响应（连接未立即报错，保持打开） |
| 长期凭据 + `--no-stun --no-udp` | 未监听 | 超时无响应 |

## 本任务采用的语义映射

- rstun 配了凭据即保护 Binding（等价 coturn 常开 `--secure-stun`）；新增
  `--allow-anonymous-stun`（opt-in）等价“配置凭据但未加 `--secure-stun`”的匿名 Binding，
  TURN 方法仍强制长期凭据。
- `--no-stun` 对齐 coturn：TURN 仍工作，Binding 静默无响应（含 stream 连接保持不关）。
- `--no-udp` 只关闭普通明文 UDP 监听；DTLS/安全监听显式给出时保留，避免把显式 `--*-dtls-listen`
  静默关掉。coturn 的 `--no-tcp` / `--no-tls` / `--no-dtls` 在 rstun 对应“不传 opt-in 开关”，
  不新增无实际作用的反向 no-op flag。
