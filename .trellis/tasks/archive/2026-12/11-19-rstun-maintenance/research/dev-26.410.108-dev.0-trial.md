# 预发布 `26.410.108-dev.0`（供 EXVlan 测试多实例）

## 产物

| 项 | 值 |
| --- | --- |
| 版本 | `26.410.108-dev.0`（`prerelease=true`，**不进** `/releases/latest`）|
| Release | `rstun-v26.410.108-dev.0`，17 资产（13 核心 + `SHA256SUMS` + 3 bundle）|
| 镜像 | `ghcr.io/exvlan/rstun:26.410.108-dev.0`，digest `sha256:4a61d7e8fb0945b56d18824f3d80043eab023ef323be121cae535b6cc3edb024` |
| crate | `26.410.108-dev.0` 已发布后**立即 yank**（否则 semver 上 dev > `.107`，`cargo install rstun` 会装到预发布）；试用请用镜像或 Release 资产 |
| tap | 仍为 `26.410.107`（同步只跟 `releases/latest`）|
| 验收 | `post-release-verify` run 46279735088：**14/14 步 success**（`require_tap=false`）|

## 能力确认（对下载产物实测）

```
$ ./rstun --version
rstun 26.410.108-dev.0+9efc9a
$ ./rstun server --help | grep cluster
      --cluster-listen <ADDR>
          multi-instance TURN member, repeatable: `id@addr` naming that instance's --cluster-listen
```

## 试用方式（两实例，最小）

```bash
# 每个实例一份；IP 换成两台机器的真实地址（同端口不同 IP）
docker run --network host --rm -it ghcr.io/exvlan/rstun@sha256:4a61d7e8… \
  server --listen 10.0.0.11:3478 --turn --realm example.org \
  --auth-secret "$AUTH_SECRET" --auth-user turnuser --auth-pass "$AUTH_PASS" \
  --relay-ports 49152-50999 \
  --cluster-listen 10.0.0.11:34970 \
  --cluster-peer a@10.0.0.11:34970 --cluster-peer b@10.0.0.12:34970 \
  --cluster-instance-id a --cluster-secret "$CLUSTER_SECRET"

# 用 `turnutils_uclient` 或他们的客户端：先向 a 发 Allocate，再把后续请求打到 b
```

**必须满足**：回程源地址稳定（每实例独立 IP / DSR / NAT 型 LB）；成员端口相同、IP 不同；
`--cluster-listen` 必须等于成员表里自己那条。

## 判据

1. 向 a `Allocate`，向 b `Refresh`/`CreatePermission`/`ChannelBind` → 全部 `200`（`.107` 会是 `437`）
2. 同一客户端 socket 先后向 a、b 发 `Allocate` → 只拿到**一个** relay 地址
3. `tcpdump`/peer 侧确认经 b 的 `Send`/`ChannelData` 能到达 peer
4. 控制连接断开 → relay 端口立刻释放（`ss -lun` 无残留，不等 TTL）
5. （可选）RFC 6062：`--turn-tcp-relay --tcp-relay-ports <每实例独占段>`，`uclient -T`/`-P` 通过

## 待他们回答（同 brief §3）

LB 形态 / 是否可多 IP 同端口 / 回程源地址 / 是否真需要多实例 / 是否需要 RFC 6062。

## 预发布窗口的已知副作用（已缓解）

`release-prep` 会把 6 处版本钉死点（README / docker.md / k8s / compose / Helm Chart / Helm values）
刷成 dev 版本，所以这段时间公开文档与示例里的镜像 tag 是 `-dev.0`。已做：

- README 注明「`cargo install rstun` 仍拿 `26.410.107`」；
- `docker.md` 注明「该 tag 跟随 Cargo.toml；稳定版用 `:latest`」；
- dev crate 已 yank（crates.io 的 `max_stable_version` 仍是 `26.410.107`）。

这些都会在 `.108` 正式发布时一次性刷回。契约已写进 `.trellis/spec/backend/distribution.md`。
