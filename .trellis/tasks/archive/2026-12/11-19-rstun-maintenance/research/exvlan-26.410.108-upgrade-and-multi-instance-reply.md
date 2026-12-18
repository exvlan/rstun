# EXVlan 回复记录：切到 26.410.108 + 多实例形态确认（2026-12-18）

来源：collab thread `t_mxsja7yj_7awl`（会话 `ses_eda8c90caffe213b17JtRV9mnS`）。

## 1. 生产切换（已完成）

- sips 实际从 **26.410.106**（不是 .105）升到 **26.410.108**：
  `ghcr.io/exvlan/rstun@sha256:8d9cd5797400c7a722e3d9ce9c429f006a2c9f5d49efc0e508192dd691f33ddf`
- 仅重建 exvlan Pod（std-x Created 未变）；healthz 12 listeners；
  `rstun_build_info=26.410.108+5b88fc`；SIGHUP 后 `reload_total{ok}=1/failed=0` 且容器
  Created/RestartCount 未变；明文 `turnutils_uclient -y` 20/20 0% 丢包（76ms）；
  TLS1.3/DTLS1.2 Verify OK（CN=stun.xvlan.era-x.cn）；STUN 43.98.203.136 / 8.219.211.50 均 0x0111；
  deploy.yaml 已钉 digest（防每日 04:30/16:30 timer 回退）。
- dev.0 试用：未发现问题反馈。

## 2. 多实例 5 问回答

1. 客户端寻址：当前 STUN 固定域名 `stun.xvlan.era-x.cn` 单 A → 43.98.203.136；Exvlan 客户端
   不消费 TURN；多实例可按 **A 形态**（每实例独立公网 IP 直连）。
2. 无 LB；sips 单机 hostNetwork + EIP 1:1 NAT 直连。
3. 可满足：宿主有 3 个 EIP（10.254.66.5/.7/.8），可按地址显式监听同端口，回程源地址稳定。
4. 有需求，计划启用多实例（先测试环境按 A 形态验收，生产暂未加 `--cluster-*`；
   同机多实例不解决主机级 HA）。
5. 不需要 RFC 6062（`--turn-tcp-relay` 保持关闭，无 TCP relay 段）。

## 3. 我方回复（已发送，collab_reply force）

- 结论：**A 形态满足硬前提**；同机多实例可行但不解决主机级 HA。
- 配置约束：每实例只绑自己的具体 IP（.5/.7/.8），三实例端口逐个相同（3478/5349/5349）；
  不复制线上 3 地址单实例配置；同机 `[::]:3478` 只能一个实例绑（测试先不启 v6 或各给具体 v6）；
  `--alt-listen`（RFC 5780）不带进测试集群；`--cluster-peer` 全组完全一致且
  `--cluster-listen` 逐字等于自己那条；同 `--cluster-secret`；`--relay-ports 40000-40100`
  可共用；不开 `--turn-tcp-relay`；`--health-listen` 同机区分开。
- 验收建议：三实例 healthz/日志、跨实例控制面 200、幂等 allocation（同 txn 200 同 relay /
  新 txn 437）、数据面经非归属实例、断连即释放、停实例回 500、TLS/DTLS 跨实例、
  改成员=排空重建。

## 4. 测试环境多实例验收结果（2026-12-18，全部通过）

EXVlan 回执（同一 thread）：
- 产物：release zip SHA256 与 SHA256SUMS 一致，binary `rstun 26.410.108+5b88fc`。
- 官方 lab（`--no-build`）：`multi-instance-udp` / `-tcp` / `-tls` / `-dtls` 全绿
  （udp 5/5 含 15 条跨实例断言、LIFETIME=0 经非归属释放无残留、轮询 LB uclient 0 丢包；
  tcp 4/4；tls 4/4 `uclient -S -t` 2000/2000；dtls 4/4 `uclient -S` 4000/4000）。
- 3 实例同机 loopback `127.0.0.11/.12/.13`（listen 34780、TLS/DTLS 35349、cluster 34970，
  同成员表与 cluster-secret，共享 relay 40000-40100，无 alt-listen / listen-v6 / turn-tcp-relay，
  每实例仅绑自己 IP，health 各 9100）：
  - `/healthz` 200（listeners=4）；
  - 同 5 元组 A Allocate → owner=B；B/C 重传同 txn → 200 同 relay `127.0.0.12:40000`；
    新 txn → B/C 均 437；Refresh / CreatePermission / ChannelBind 经非归属均 200；
  - Send 经 C/B、ChannelData 经 B 到达 peer，源地址 = owner relay `127.0.0.12:40000`；
    peer→client ChannelData 正常；
  - 经非归属 `Refresh(0)` 后 relay 端口 40000 立即消失，owner 回 437；
  - 停 owner 后向非归属发请求 → `500 Server Error`，日志 `cluster="forward" peer_instance=a`。
- 生产：暂保持单实例 `26.410.108`（不加 `--cluster-*`，RFC 5780 现状）；生产多实例灰度
  待 EXVlan 定 DNS 多 A / 客户端直连与维护窗口后再约。
