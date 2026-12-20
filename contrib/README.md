# 部署清单（`contrib/`）

一组「能直接抄走」的部署描述，参数与 [`README.md`](../README.md) 的「运维面」一节一致。
共同前提：

- **`--health-listen` 是可选端点**：不配置就不会有任何 HTTP 监听（等价于旧版本的部署形态）；
  配了才有 `/healthz`（readiness）与 `/metrics`（Prometheus 文本）。
- **健康端点默认绑 `127.0.0.1`**：对外暴露要走反代/内网；只有 k8s 的 kubelet 需要从 Pod 外部
  连进来时，才写 `0.0.0.0:9100` —— **绑 0.0.0.0 时必须用网络策略/节点防火墙限源**（谁都能读
  `/metrics` 与 `/healthz`）。k8s 侧示例见「Kubernetes」一节末尾的 NetworkPolicy。
- **运维端点的资源上限**（只在配了 `--health-listen` 时生效）：整条连接 **2s** 总时限（读 + 写共用，
  慢速滴字节拖不住）、并发上限 `--health-max-connections`（默认 64，超出立刻 `503` + 关闭，
  不排队）、请求头（含终止空行）上限 **8192** 字节。并发要调大时用 `RSTUN_HEALTH_MAX_CONNECTIONS`
  或 helm 的 `extraArgs`。
- **RFC 5780 需要真实源地址**：`CHANGE-REQUEST` 的判据是「回包从哪个源地址/源端口发出」。
  Docker 必须 `network_mode: host`，k8s 必须 `hostNetwork`，Service 必须
  `externalTrafficPolicy: Local`（Cluster 策略的 DNAT 会换掉源地址）。
- **停止**：SIGTERM → 停收新包 → 等在途（`--drain-timeout`，默认 5s）→ 打印统计 → 退出 0。
  编排层的 `stop_grace_period` / `terminationGracePeriodSeconds` / `TimeoutStopSec`
  要比 `--drain-timeout` 略大（清单里都给 10–20s）。

## 文件

| 文件 | 用途 | 校验 |
| --- | --- | --- |
| `systemd/rstun.service` | systemd 单元（非 root、`ProtectSystem=strict`、`EnvironmentFile=-/etc/rstun/rstun.env`） | `systemd-analyze verify rstun.service` |
| `docker/compose.yaml` | 单服务 Compose，`network_mode: host`，健康检查用 bash `/dev/tcp`（镜像里没有 curl/python） | `docker compose -f contrib/docker/compose.yaml config` |
| `docker/compose-federation.yaml` | 同机两实例 Compose 联邦示例（`127.0.0.2` / `127.0.0.1` 互指 `--alt-peer`、共同 `--alt-port 3479`、密钥走 `RSTUN_*` 环境变量；仅 loopback 演示） | `docker compose -f contrib/docker/compose-federation.yaml config` |
| `k8s/deployment.yaml` | `hostNetwork` + UDP/TCP 3478 + `readinessProbe → /healthz` + 只读根文件系统 | `kubectl apply --dry-run=client -f contrib/k8s/` |
| `k8s/service.yaml` | `LoadBalancer` + `externalTrafficPolicy: Local` | 同上 |
| `k8s/multi-instance.yaml` | 两实例（`hostNetwork`、同端口不同节点）+ 跨实例 TURN 归属（`--cluster-listen` / `--cluster-peer` / `--cluster-secret`、每实例 TCP relay 段） | `kubectl apply --dry-run=client -f contrib/k8s/` |
| `k8s/multi-instance-federation.yaml` | 两成员 K8s RFC 5780 联邦示例（各自节点具体 IPv4 作 `--listen`、`--alt-peer` 互指、共同 `--alt-port 3479`、`--cluster-peer` 同一成员表、密钥走 `RSTUN_*` 环境变量） | `kubectl apply --dry-run=client -f contrib/k8s/multi-instance-federation.yaml` |
| `helm/` | 最小 chart（`listen` / `rfc5780`（含集群 `federation`）/ `health` / `abuse` / `drainTimeoutSeconds` / `cluster.*` 在 values 里），**无第三方 chart 依赖**；`replicaCount > 1` 在**模板期直接 fail**（多副本必须每个成员一份部署） | `bash script/ci/check-helm.sh`（CI 的 `helm` job；含 lint + 正例/负例 + IPv6 字面量） |
| `deb/nfpm.yaml` | `.deb` 打包配置（binary → `/usr/local/bin`、unit → `/lib/systemd/system`、文档 → `/usr/share/doc/rstun`），由 `script/ci/build-deb.sh` 渲染后调用 | `bash script/ci/build-deb.sh`（内含 `dpkg -c` + `systemd-analyze verify`） |
| `deb/rstun.service` | **装完就能起来**的默认 unit（通配 3478 + `--tcp`），与上面的运维样例不同 | `systemd-analyze verify` |
| `homebrew/rstun.rb` | Homebrew formula **模板**（发布时由 `script/ci/gen-brew.sh` 填版本 + sha256，推到 `exvlan/homebrew-rstun` tap） | `ruby -c` |

示例的自动门禁是 `bash script/ci/check-examples.sh`：它用 PyYAML 解析全部 `contrib/k8s/*.yaml`
（资源结构、`(kind, name)` 唯一、Deployment selector 不重叠、`hostNetwork` 必须
`strategy: Recreate`，以及 plain/联邦示例的关键参数、端口、健康监听与密钥注入），并用
`docker compose config --format json` 校验 `docker/compose.yaml` 与
`docker/compose-federation.yaml`（含 `RSTUN_IMAGE` / `RSTUN_*` 覆盖插值）。它同时是 CI 的
`examples` 作业与 `release-preflight` 的必需门禁；缺失 `python3`/PyYAML/`docker compose` 时
直接 exit 2（不静默跳过）。表格里的 `kubectl apply --dry-run=client`、
`docker compose ... config` 命令可在本地单独复跑。

## 多实例（`--cluster-listen`）

多个实例分担同一批客户端时，TURN allocation 仍然只存在于创建它的进程里；`--cluster-listen` /
`--cluster-peer` / `--cluster-secret` 让任意
实例都能算出某个 5 元组的归属并转发（控制面走 TCP 长连，peer→client 字节按连接回推）。
部署约束（细节见 [`docs/book/src/turn.md`](../docs/book/src/turn.md) 的「多实例」）：

- **每个实例的 `--listen` / TLS / DTLS 端口必须相同**，实例靠 **IP（或 netns）** 区分；
  同一实例上的多个监听地址也必须共用端口（启动时 `HELLO` 校验，端口不一致直接拒绝启动）。
- `--cluster-peer` 在**每个实例**上写同一份完整成员表；`--cluster-secret` 相同。
- **`--cluster-listen` 必须写本实例自己的具体地址**，并逐字等于成员表里自己那条
  （`--cluster-peer a@10.0.0.11:34970` ⇒ `--cluster-listen 10.0.0.11:34970`）。
  写 `0.0.0.0` 会被二进制拒绝启动（自成员地址不匹配），而且它也不是可被对端拨号的目标地址。
- **UDP relay 段可共用**（第二个进程 bind 失败会自动跳过）；**TCP relay 段必须分片**：
  集群 + `--turn-tcp-relay` 时 `--tcp-relay-ports` 必填，且与 `--relay-ports` 及其它成员不重叠。
- 客户端发往的地址在回程必须保持稳定：**每实例独立公网 IP**、或 **共享 VIP + DSR**、
  或 NAT 型 LB（回程也经 LB）。否则真实客户端（`turnutils_uclient` 的 UDP socket 是 `connect` 的）
  会丢弃来自归属实例直发的 `Data`。
- 成员表变更 = 排空重建（在途 allocation 不会迁移）。

k8s 示例：[`k8s/multi-instance.yaml`](./k8s/multi-instance.yaml)（两 Deployment `rstun-a` / `rstun-b`，
标签 `app=rstun,instance=a|b`，查询：`kubectl get pods -l app=rstun -w`）。Docker 用两个容器、各自不同的
`--listen` IP（或 host 网络下的不同宿主 IP）加同一份 `--cluster-peer`；Helm 为每个实例单独
`helm install` 一份，并用 `--set cluster.enabled=true --set cluster.members={...} --set cluster.instanceId=<id>`
把它接进集群（`--cluster-listen` 由成员表里自己那条推导，不要写 `0.0.0.0`；`replicaCount` 必须保持 1，
模板会拒绝 >1）。

**每个成员只有一个 IP 时的 RFC 5780 联邦**（`--alt-peer` / `--alt-port`，见
[`docs/book/src/nat-discovery.md`](../docs/book/src/nat-discovery.md#多实例集群--alt-peer-联邦每个实例只拥有一个-ip)）：
直接用二进制的示例是 [`k8s/multi-instance-federation.yaml`](./k8s/multi-instance-federation.yaml)
与 [`docker/compose-federation.yaml`](./docker/compose-federation.yaml)，Helm 写法见本文「Helm RFC 5780
联邦」一节。关键约束：

- `--listen` 与 `--cluster-peer` 是**具体 IPv4** 且同一 IP（不能写 `0.0.0.0`）；`--alt-peer` 指向环上
  后继（2 成员互指 `a→b→a`），所有参与者共用同一个**显式** `--alt-port`（示例为 `3479`，集群模式下
  不回退到 `listen+1`）。
- 每个参与者放行 `listen_ipv4:alt_port/udp`（`3479/udp`）；集群端口（`34970`）需成员间可达；
  `--alt-peer` 需要非空 `--cluster-secret`（示例经 `RSTUN_CLUSTER_SECRET` 环境变量注入，不进 args）。
- `--tcp` 下联邦成员的 TCP Binding 不返回 RFC 5780 属性（RFC 5780 只走 UDP）。
- **镜像门槛**：`--alt-peer` 需要 `26.410.111+`（或自行构建 main）；若所用 `:latest` 尚未包含
  联邦特性，请改用固定版本 tag（`26.410.111+`）或自行构建的 main 镜像。

## 包管理器（只发 lean）

```bash
bash script/ci/build-deb.sh                  # dist/deb/rstun_<version>_<arch>.deb（含 systemd unit）
bash script/ci/gen-brew.sh --assets <dir>    # dist/homebrew/rstun.rb（发布时用真实 Release 资产）
```

包管理器里只出 **lean** 构建：`turns:`(TLS)/DTLS 走 Release 的 `rstun-full-*` 与
`ghcr.io/exvlan/rstun` 镜像，避免同一个版本出现两个包。两边的版本串都必须等于
`Cargo.toml` 的 `version`（脚本会硬校验）。

## systemd

```bash
install -m 0755 rstun /usr/local/bin/rstun
useradd --system --home-dir /nonexistent --shell /usr/sbin/nologin rstun
install -d -m 0750 -o root -g rstun /etc/rstun
install -m 0640 -o root -g rstun rstun.env /etc/rstun/rstun.env   # 可选：RSTUN_* 默认值
install -m 0644 contrib/systemd/rstun.service /etc/systemd/system/rstun.service
systemctl daemon-reload && systemctl enable --now rstun
systemctl status rstun
curl -s http://127.0.0.1:9100/healthz
```

`AmbientCapabilities=CAP_NET_BIND_SERVICE` 只在把监听改到 <1024 的特权端口时才需要（3478 不需要），
文件里以注释形式给出。

## Docker Compose

```bash
docker compose -f contrib/docker/compose.yaml config     # 只校验，不启动
docker compose -f contrib/docker/compose.yaml up -d
docker inspect --format '{{.State.Health.Status}}' rstun
```

镜像里没有 curl/python，健康检查用 bash 内建的 `/dev/tcp`：

```bash
bash -c 'exec 3<>/dev/tcp/127.0.0.1/9100 &&
         printf "GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n" >&3 &&
         head -n 1 <&3 | grep -q " 200 "'
```

**联邦示例（同机两实例）**：[`docker/compose-federation.yaml`](./docker/compose-federation.yaml)。
两个服务都用 `network_mode: host`，a 绑 `127.0.0.2:3478`、b 绑 `127.0.0.1:3478`，`--alt-peer` 互指、
共同 `--alt-port=3479`；集群帧密钥与 TURN 认证走 `RSTUN_CLUSTER_SECRET` / `RSTUN_AUTH_SECRET` /
`RSTUN_AUTH_USER` / `RSTUN_AUTH_PASS` 环境变量（不写进 command），TCP relay 段按实例分片
（`51000-51099` / `51100-51199`），healthcheck 分别探各自 IP 的 `9100`：

```bash
docker compose -f contrib/docker/compose-federation.yaml config
RSTUN_CLUSTER_SECRET=change-me RSTUN_AUTH_SECRET=change-me \
  RSTUN_IMAGE=ghcr.io/exvlan/rstun:26.410.111 \
  docker compose -f contrib/docker/compose-federation.yaml up -d
curl -s http://127.0.0.2:9100/healthz
curl -s http://127.0.0.1:9100/healthz
```

> 这是**同机 loopback 演示**（127.0.0.2 只在 Linux 回环可用）。生产请让每个成员位于不同主机 /
> netns 并使用真实可达 IP，同时保持 `listen IP == cluster-peer 里自己的 IP`、共同 `altPort`、
> 放行 `altPort/udp`（`3479/udp`）与 relay 段，并把上面的 `change-me` 凭据替换掉。
> `RSTUN_IMAGE` 默认 `ghcr.io/exvlan/rstun:latest`；若所用 `:latest` 尚未包含联邦特性，请用
> `26.410.111+` 的固定版本 tag（如上例）或自行构建的 main 镜像（`--alt-peer` 需要含联邦特性的镜像）。
> 若本机 3478/3479/34970/9100 任一端口已被占用（例如系统 turnserver 占着 `127.0.0.1:3478`），
> 先停掉占用或同时调整两个实例的 loopback IP/端口 —— 并保持 `listen IP` 与 `cluster-peer`
> 里自己的 IP 同步。

## Kubernetes

```bash
kubectl apply --dry-run=client -f contrib/k8s/
kubectl apply -f contrib/k8s/
kubectl get pods -l app.kubernetes.io/name=rstun -w      # 单实例 deployment.yaml；多实例/联邦标签见下
```

- `strategy: Recreate`：`hostNetwork` 下同一节点只能有一个 Pod 占 3478，滚动更新会抢端口。
- `--health-listen=0.0.0.0:9100`：kubelet 从节点侧连 Pod，绑回环会 probe 失败。hostNetwork 下
  这也意味着**节点 IP 的 9100 对同网段开放**，所以必须配限源规则（下面两条）。plain 多实例示例
  `k8s/multi-instance.yaml` 的两个 Deployment 同样是 `strategy: Recreate` +
  `--health-listen 0.0.0.0:9100`，并声明 `stun-udp`/`stun-tcp`（3478）、`cluster-udp`/`cluster-tcp`
  （34970）与 `health`（9100/TCP）端口。
- 没有云 LB 时把 Service 的 `type` 改成 `NodePort`，**保留** `externalTrafficPolicy: Local`。
- RFC 5780 的 alt 端口（`--alt-port`，缺省 primary + 1）在清单里以注释形式给出：开启时同时放开
  deployment 的 `stun-alt-udp` 与 Service 的对应端口（helm 走 `rfc5780.altPort`，自动生成）。

**联邦示例（两成员，每成员一个 IP）**：[`k8s/multi-instance-federation.yaml`](./k8s/multi-instance-federation.yaml)。
两 Deployment（`rstun-fed-a` / `rstun-fed-b`，标签 `app=rstun-federation,instance=a|b`，与 plain
多实例示例的 `rstun-a`/`rstun-b` 不冲突，可同目录 apply）各占一个节点（`hostNetwork`），`--listen` 写各自节点的具体 IPv4
（`NODE_A:3478` / `NODE_B:3478`，替换占位符后必须与 `--cluster-peer` 里自己的 IP 一致），`--alt-peer`
互指（a→b→a）、共同 `--alt-port 3479`；Pod 声明 `stun-udp`/`stun-tcp`（3478）、`stun-alt-udp`（3479/UDP）、
`cluster-udp`/`cluster-tcp`（34970）；集群密钥与 TURN 认证走 `RSTUN_*` 环境变量（`secretKeyRef`，不进 args）；
`--health-listen 0.0.0.0:9100` 供 kubelet probe（用节点防火墙限源）。先建 Secret：

```bash
kubectl create secret generic rstun \
  --from-literal=cluster-secret="$RSTUN_CLUSTER_SECRET" \
  --from-literal=auth-secret="$RSTUN_AUTH_SECRET" \
  --from-literal=turn-user="$RSTUN_AUTH_USER" \
  --from-literal=turn-pass="$RSTUN_AUTH_PASS"
kubectl apply --dry-run=client -f contrib/k8s/multi-instance-federation.yaml
kubectl apply -f contrib/k8s/multi-instance-federation.yaml
kubectl get pods -l app=rstun-federation -w      # READY 0/1 → 1/1 表示 readiness 通过
```

> 需把 `NODE_A` / `NODE_B` 替换成节点具体 IPv4（`nodeSelector` 同步为实际节点名），并放行节点
> 防火墙/安全组：3478/udp+tcp、3479/udp、34970/tcp+udp、relay 段；9100/tcp 限制来源。镜像需要
> `26.410.111+` 或 main 构建（若 `:latest` 尚未包含联邦特性，请用固定版本 tag）。`--tcp` 下联邦成员的
> TCP Binding 不返回 RFC 5780 属性。plain 多实例（无联邦）见 [`k8s/multi-instance.yaml`](./k8s/multi-instance.yaml)。

`/healthz` 与 `/metrics` 只有 L3/L4 保护（端点自己不做鉴权），限源是必须的：

```yaml
# 只允许监控网段读 9100；STUN 的 3478 对公网开放。
# 注意：CNI 的 NetworkPolicy 对 hostNetwork Pod **不生效**，hostNetwork 部署请用
# 节点防火墙实现同一条规则（下面）。
apiVersion: networking.k8s.io/v1
kind: NetworkPolicy
metadata:
  name: rstun-ops-allowlist
spec:
  podSelector:
    matchLabels:
      app.kubernetes.io/name: rstun
  policyTypes: ["Ingress"]
  ingress:
    - from:
        - ipBlock:
            cidr: 10.0.0.0/8        # 换成你的监控网段
      ports:
        - port: 9100
          protocol: TCP
    - ports:
        - port: 3478
          protocol: UDP
        - port: 3478
          protocol: TCP
```

节点防火墙等价规则（hostNetwork 用这条）：

```bash
nft add rule inet filter input tcp dport 9100 ip saddr != 10.0.0.0/8 drop
```

## Helm

```bash
helm lint contrib/helm
helm template rstun contrib/helm --set rfc5780.enabled=false | head -40
helm install rstun contrib/helm \
  --set listen.addresses[0]=203.0.113.10:3478 \
  --set rfc5780.enabled=true \
  --set rfc5780.altListen=198.51.100.20:3478
```

CI 每次 PR / 推送都跑 `script/ci/check-helm.sh`（`helm lint --strict` 六组 values、正例不变量、
负例必须在模板期失败、IPv6 字面量四正六负）；可复用的 values 固件在 `contrib/helm/test/`。
本地复跑：`HELM=/path/to/helm bash script/ci/check-helm.sh`（找不到 helm 时打印 SKIP 并 exit 0）。

**多副本护栏**：本 chart 一次只渲染**一个** rstun 实例。`--set replicaCount=2` 会在模板期 fail ——
两个 Pod 各自建 allocation，会让 TURN 静默失效（客户端 `437` 或数据不通），这种事不该等到线上才发现。
多实例请为每个成员各 `helm install` 一份（或直接用 `k8s/multi-instance.yaml`）：

```bash
# 集群内部帧密钥：推荐用 Secret（key 名默认 RSTUN_CLUSTER_SECRET）。
kubectl create secret generic rstun-cluster --from-literal=RSTUN_CLUSTER_SECRET=change-me

# 成员 a（另一个成员 b 用同样的 cluster.members + 不同的 instanceId / IP）
# --cluster-listen 由 members 里自己那条推导（a@10.0.0.11:34970），不要写 0.0.0.0。
# 凭据先用字面量占位，示例可直接渲染/启动；生产写法见本节末尾。
helm install rstun-a contrib/helm \
  --set listen.addresses[0]=10.0.0.11:3478 \
  --set cluster.enabled=true \
  --set cluster.instanceId=a \
  --set cluster.existingSecret=rstun-cluster \
  --set 'cluster.members={a@10.0.0.11:34970,b@10.0.0.12:34970}' \
  --set 'extraArgs={--turn,--realm=example.org,--auth-secret=change-me,--auth-user=turnuser,--auth-pass=change-me}'
```

或者**一个 release 渲染 N 个成员**（`cluster.deployments`，与 `cluster.enabled` 互斥）：
每个成员固定节点、独立外部 IP（`listen` 必须是具体 IP）、同端口，`--cluster-listen` 取各自的
`clusterAddr`，`--cluster-peer` 由列表推导，成员表不可能写错。
模板期会拒绝：重复 id、`listen` 端口不一致或 IP 重复、`clusterAddr` 重复、通配/主机名 `listen`、
`tcpRelayPorts` 重叠（含与本成员 `relayPorts` 重叠；`tcpRelayPorts` **可选**，只在启用
`--turn-tcp-relay` 时才需要）、`tlsListen`/`dtlsListen` 只写了一部分或端口不一致、
缺 `node`/`clusterAddr`/`relayPorts`、既没 `cluster.secret` 也没 `cluster.existingSecret`、
非 `hostNetwork`、单实例 `rfc5780.enabled + altListen`（集群 RFC 5780 只能走 `rfc5780.federation`）、
`service.externalTrafficPolicy != Local`；
`fullname-id` 超过 63 字符也会失败。

```bash
helm template rstun contrib/helm -f members.yaml   # 渲染出 N 个 Deployment + N 个 Service
helm install rstun contrib/helm -f members.yaml
```

```yaml
# members.yaml（节选，能直接渲染/启动；把 change-me 换掉）
cluster:
  existingSecret: rstun-cluster   # key 默认 RSTUN_CLUSTER_SECRET
  deployments:
    - id: a
      node: node-a
      listen: 10.0.0.11:3478
      clusterAddr: 10.0.0.11:34970   # 同时是 --cluster-listen 与自己的 --cluster-peer
      relayPorts: 49152-50999
      tcpRelayPorts: 51000-51099
    - id: b
      node: node-b
      listen: 10.0.0.12:3478
      clusterAddr: 10.0.0.12:34970
      relayPorts: 49152-50999
      tcpRelayPorts: 51100-51199

# TURN 参数与认证不在 chart 字段里，用 extraArgs 传（用了 tcpRelayPorts 就必须给
# --turn-tcp-relay，二进制强制）：
extraArgs:
  - --turn
  - --realm=example.org
  - --auth-secret=change-me
  - --auth-user=turnuser
  - --auth-pass=change-me
  - --turn-tcp-relay
```

**生产写法（Secret 注入）**：`RSTUN_AUTH_SECRET` / `RSTUN_AUTH_USER` / `RSTUN_AUTH_PASS` /
`RSTUN_REALM` 都是受支持的变量，但 `RSTUN_*` **只在同名 flag 没有出现在命令行时**才生效
（CLI 优先）。所以用 Secret 时，args 里要**去掉** `--auth-secret/--auth-user/--auth-pass`：

```bash
kubectl create secret generic rstun-auth \
  --from-literal=RSTUN_AUTH_SECRET=... \
  --from-literal=RSTUN_AUTH_USER=... \
  --from-literal=RSTUN_AUTH_PASS=...
```

```yaml
extraArgs:
  - --turn
  - --realm=example.org          # realm 也可以走 RSTUN_REALM
envFrom:
  - secretRef:
      name: rstun-auth
# 集群内部帧密钥走 cluster.existingSecret（上面），不要再用 envFrom 塞 RSTUN_CLUSTER_SECRET，
# 也不要同时给 cluster.secret（模板期会 fail）。
```

### Helm RFC 5780 联邦（多实例、每成员一个 IP）

集群模式不能用单实例的 `rfc5780.altListen`（需要本机两个 IP）；改用集群联邦：
`rfc5780.enabled=true` + `rfc5780.federation.enabled=true` + 显式 `rfc5780.altPort`（1–65535，
所有参与者相同），每个参与者用 `--alt-peer` 指向环上下一个成员（有向置换环，2 实例互指、
3 实例环）。参与者额外暴露 `stun-alt-udp`（Pod 与 Service），非参与者不暴露。

**多成员：一个 release 渲染 N 个成员（`cluster.deployments[].altPeer`）**

```yaml
# 例见 contrib/helm/test/members-federation.yaml（a→b→c→a，共同 altPort 3479）
rfc5780:
  enabled: true
  altPort: 3479
  federation:
    enabled: true            # 顶层 federation.altPeer 必须留空
cluster:
  existingSecret: rstun-cluster
  deployments:
    - id: a
      node: node-a
      listen: 10.0.0.11:3478          # 具体 IPv4，且与 clusterAddr 同 IP
      clusterAddr: 10.0.0.11:34970
      relayPorts: 49152-50999
      tcpRelayPorts: 51000-51099
      altPeer: b                       # 联邦参与者写环上后继；非参与者留空
    - id: b
      node: node-b
      listen: 10.0.0.12:3478
      clusterAddr: 10.0.0.12:34970
      relayPorts: 49152-50999
      tcpRelayPorts: 51100-51199
      altPeer: c
    - id: c
      node: node-c
      listen: 10.0.0.13:3478
      clusterAddr: 10.0.0.13:34970
      relayPorts: 49152-50999
      tcpRelayPorts: 51200-51299
      altPeer: a
```

模板期会拒绝：联邦关闭却写了 `altPeer`、顶层 `federation.altPeer` 非空、参与者少于 2 个、
自指/目标不存在/指向非参与者、重复目标或环不完整（每个参与者入度必须恰为 1）、参与者
`listen` 不是具体 IPv4 或 `clusterAddr` IP 与 `listen` IP 不一致、`altPort` 与
`listen`/`clusterAddr`/`tlsListen`/`dtlsListen`/`service.port` 冲突。模板期不校验地址可达性，
完整环与对端可达性由二进制 HELLO v4 启动握手校验（任一成员参与即要求全员可达）。

**单成员：每成员一份 release（`cluster.enabled` + `rfc5780.federation.altPeer`）**

```yaml
# 例见 contrib/helm/test/single-federation.yaml（本实例 a→b）
cluster:
  enabled: true
  instanceId: a
  members:
    - a@10.0.0.11:34970
    - b@10.0.0.12:34970
  existingSecret: rstun-cluster
listen:
  addresses:
    - 10.0.0.11:3478          # 必须恰一个具体 IPv4，且 IP 与本实例成员地址一致
rfc5780:
  enabled: true
  altPort: 3479               # 必填；所有参与者 release 必须相同
  federation:
    enabled: true
    altPeer: b                # 本实例联邦后继（必须在 cluster.members 且不等于 instanceId）
```

每个成员 release 只校验本 release（`altPeer` 非自指且存在于成员表；`listen.addresses` 唯一
具体 IPv4 且 IP 与成员表自己那条一致；`altPort` 不与 listen / cluster-listen / `service.port`
冲突）。跨 release 的完整环由二进制 HELLO v4 握手校验；TLS/DTLS 端口在单成员模式通常走
`extraArgs`，模板无法可靠解析，由二进制启动校验兜底。每个参与者还需在防火墙放行
`listen_ipv4:altPort/udp`。

**示例可运行性注意**：

- chart **目前不支持 volumes**：`--auth-file`、`--tls-cert`/`--tls-key` 需要文件挂载，
  得用自定义镜像或后续加 volumes 支持；多实例示例因此用 `--auth-user`/`--auth-pass`。
- 默认镜像 tag 跟随 `values.yaml`/release-prep（版本号不写死在文档里，以 `contrib/helm/values.yaml`
  为准）；`--cluster-listen` / `--cluster-peer` / `--cluster-secret` 从
  `26.410.108+` 才有，RFC 5780 联邦（`--alt-peer`）需要 `26.410.111+` 或自行构建 main
  （`--set image.tag=<main 构建的 tag>`）。
- 模板只校验可用性（自成员地址 == `--cluster-listen`、端口一致、TCP 段不重叠），**不校验
  地址可达性**：`--cluster-peer` 写错的后果是运行期 `500`，不是模板期失败（见 `turn.md`）。

values 的语义：

| key | 说明 |
| --- | --- |
| `listen.addresses` | 一个或多个 `host:port`；启用 RFC 5780 时**第一个**是 primary |
| `listen.v6` | IPv6 监听（v6-only，永不参与 RFC 5780） |
| `listen.tcp` | 在同样的地址上再开 TCP |
| `rfc5780.enabled` / `altListen` / `altPort` | 单实例：第二个公网 IP 与 alt 端口（缺省 = primary + 1；写了 `altPort` 才生成 `stun-alt-udp` 端口） |
| `rfc5780.federation.enabled` / `altPeer` | 集群 RFC 5780 联邦开关（默认 false；要求 `rfc5780.enabled=true` 与集群模式）；`altPeer` 仅单成员模式（`cluster.enabled`）必填，多成员模式留空并在 `cluster.deployments[].altPeer` 写环后继 |
| `cluster.deployments[].altPeer` | 可选；非空表示该成员参与联邦环（至少 2 参与者，入度恰为 1），非参与者留空且不得被指向；所有参与者共用 `rfc5780.altPort` |
| `health.enabled` / `listen` / `path` | 运维端点；关掉就回到「无 HTTP 面」 |
| `abuse.*` | 限速 / 在途 / 反射防护 / CIDR 名单（默认全关） |
| `drainTimeoutSeconds` | `--drain-timeout`（默认 5） |
| `env` | 追加环境变量；`RSTUN_*` 只在没有同名 flag 时生效（模板里 flag 已写全，所以优先用 values） |
| `envFrom` | 从 Secret/ConfigMap 批量注入环境变量（生产用它放认证材料；`RSTUN_*` 只在没有同名 flag 时生效） |
| `cluster.existingSecret` / `existingSecretKey` | 集群内部帧 HMAC 的 Secret（推荐；`valueFrom` 注入 `RSTUN_CLUSTER_SECRET`），与 `cluster.secret` 互斥 |
| `cluster.secret` | 集群内部帧 HMAC 的明文便捷路径（仅本地/测试），与 `cluster.existingSecret` 互斥 |
| `extraArgs` | 追加命令行参数（最高优先级） |

## 排障

| 现象 | 先看 |
| --- | --- |
| `/healthz` 一直 `503 degraded` | 响应里的 `stale` 列表：那个 listener 的任务已经退出（日志搜 `listener stopped`） |
| `/healthz` 连不上 | 端点绑在 `127.0.0.1`（容器/service 外部连不进来），或 `--health-listen` 没传 |
| `/metrics` 有 `dropped` 但没有 `ok` | 抗滥用把流量挡了：看 `rstun_rate_limited_total{scope=...}` |
| `CHANGE-REQUEST` 回包源地址不对 | 容器没走 host 网络 / Service 不是 `externalTrafficPolicy: Local` |
| `docker stop` 超时被杀 | 编排层的 grace 时间小于 `--drain-timeout`（给一倍余量） |
| `/healthz` 偶发 `503 too many concurrent connections` | 抓取端连接泄漏或并发过高：看 `rstun_ops_rejected_total`，调大 `--health-max-connections` |
| 抓取超时（2s 被断开） | 端点对**整条连接**限时 2s（读 + 写共用），不是每次读重置 |
