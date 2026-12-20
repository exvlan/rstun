# Backend Development Guidelines

> Best practices for backend development in this project.

---

## Overview

This directory contains guidelines for backend development. Fill in each file with your project's specific conventions.

---

## Guidelines Index

| Guide | Description | Status |
|-------|-------------|--------|
| [Directory Structure](./directory-structure.md) | Module organization and file layout | To fill |
| [Database Guidelines](./database-guidelines.md) | ORM patterns, queries, migrations | To fill |
| [Error Handling](./error-handling.md) | Error types, handling strategies | To fill |
| [Quality Guidelines](./quality-guidelines.md) | Code standards, forbidden patterns | To fill |
| [发布物契约](./release-artifacts.md) | Release 资产可执行位、tag↔资产↔digest、双架构 manifest、public 仓扫描 | Done |
| [抗滥用契约](./abuse-guard.md) | 放大上界 `max(len×ratio, len+48)`、省略 SOFTWARE 的域=防护域、`--fingerprint` +8 估算与边界、`--no-software-attribute`、`--rfc3489-compat` 经典 UDP 准入统计、`--allow-anonymous-stun` 匿名反射估算、`--no-stun` ignored 口径、默认关闭零变化、统计口径 | Done |
| [协议错误路径](./protocol-errors.md) | FINGERPRINT 的 Length/CRC 语义、响应 FINGERPRINT（`--fingerprint`）、`--no-software-attribute`、300 双模式/签名/同址族、MI 后属性忽略、RFC 5780 420/TCP、500 映射、错误码矩阵（含非 Binding 400 已登记偏离 RFC 5389 §7.3/§6.3）、RFC 3489 经典 UDP 帧、DTLS 无 cookie 500、`--allow-anonymous-stun`/`--no-stun` 决策分支、鉴权属性长度边界、独立 STUN TLS/DTLS 决策与 ALPN | Done |
| [鉴权契约](./auth.md) | 短期 MI-SHA256、长期 key 派生与响应单一完整性属性选择、USERHASH 32B（legacy MD5 200 / 显式 MD5 401）、MI-SHA256 不截断、属性长度/UTF-8 边界（509B/128 chars）与配置启动校验、nonce cookie/安全特性/源 IP:port 绑定、bid-down、检查顺序（400/401/438）、严格 300 签名、MI 后忽略、OpaqueString 口径、Binding over TLS/DTLS 回退与独立 STUN 监听鉴权、`--allow-anonymous-stun` 匿名 Binding 解耦（TURN 仍认证）、与 `--rfc3489-compat` 互斥 | Done |
| [运维面契约](./ops.md) | health/metrics 端点契约、整条连接总时限、并发上限、env 优先级（含 `RSTUN_RFC3489_COMPAT`、`RSTUN_ALLOW_ANONYMOUS_STUN`/`RSTUN_NO_STUN`/`RSTUN_NO_UDP`）、drain 语义、证书指标按监听角色（TURN/STUN TLS/DTLS）与 `/healthz` listeners 计数、运维模式启动校验/日志/`--no-udp` 绑定 | Done |
| [质量门禁契约](./quality-gates.md) | 基准口径（p99 不可按 ±10% 复现）、混沌整数界 ≥3σ、缺计数硬失败、覆盖率排除、定时任务权限、单测时序稳定性 | Done |
| [分发契约](./distribution.md) | 行为表单一真源、check-docs 守什么/不守什么、deb 走 musl、SBOM 全图、deny 与 audit 双门禁 | Done |
| [TURN 契约](./turn.md) | 5 元组/tid 幂等、441、Refresh 默认寿命、permission 容量 508、防回环（含通配与已知盲区）、有界 TCP 队列、T2 TLS/DTLS 与 ALPN、DTLS 无 cookie 500（RFC 8489 §11，`--no-stun` 下 Binding 例外）、独立 STUN TLS/DTLS 监听、证书热载/指标作用域、多实例边界、`--allow-anonymous-stun`/`--no-stun`/`--no-udp` 运维模式 | Done |
| [Logging Guidelines](./logging-guidelines.md) | Structured logging, log levels | To fill |

---

## How to Fill These Guidelines

For each guideline file:

1. Document your project's **actual conventions** (not ideals)
2. Include **code examples** from your codebase
3. List **forbidden patterns** and why
4. Add **common mistakes** your team has made

The goal is to help AI assistants and new team members understand how YOUR project works.

---

**Language**: All documentation should be written in **English**.
