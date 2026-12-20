# 分发契约（文档站 / 打包 / 社区 / 供应链）

> 来源：2026-11-20 `rstun-dist`。冷复核修掉了 4 处（`rate-limit.md` 与实现矛盾、`build-deb.sh` 的 musl
> 架构 glob 永不命中、`docs.yml` 漏 `CHANGELOG.md` 路径、SBOM 依赖图不完整）。
> 任何改动文档站、打包脚本、`deny.toml`、`docs.yml`、SBOM 生成的提交都必须满足本文。

## 1. Scope / Trigger

- 修改 `docs/book/**`、`docs/{interop-matrix,browser-acceptance,perf}.md`、`README.md` 的行为表、`script/ci/{check-docs,check-examples,build-deb,gen-brew,gen-sbom}.sh`、
  `contrib/{deb,homebrew,k8s,docker}/**`、`contrib/README.md`、`script/lab/README.md`、`deny.toml`、
  `.github/workflows/{docs,ci,release-preflight}.yml`、release 的 SBOM 步骤。

## 2. Signatures

| 入口 | 契约 |
| --- | --- |
| `check-docs.sh` | 扫描 `docs/book/src/**` + 仓库根 `*.md` + `docs/{interop-matrix,browser-acceptance,perf}.md` + `contrib/README.md` + `script/lab/README.md`（两个 README 缺失时显式 fail）；比对 ① `rstun --help` 片段（**逐 token**，避免 clap 折行假红）② `--flag` 名存在 ③ `rstun_*` 指标名存在 ④ 链接与跨章锚点（非 flag/非指标的 `rstun_*` 标识符进带理由的白名单，不做通配） |
| `check-examples.sh` | 解析全部 `contrib/k8s/*.yaml`（PyYAML）并跑 `docker compose config --format json`（`compose.yaml` / `compose-federation.yaml` + `RSTUN_IMAGE`/`RSTUN_*` 覆盖）；全局断言 `(kind,name)` 唯一、Deployment selector 不命中对方 Pod、hostNetwork 必须 `strategy.type == Recreate`，以及 plain/联邦示例关键参数/端口/健康监听/密钥注入与 Compose 互指环/分片 relay/密钥不进 command；缺 `python3`/PyYAML/`docker compose` → exit 2（不静默 SKIP），断言失败汇总 exit 1，成功打印断言计数；CI `examples` job 与 release-preflight 必需门禁 |
| `build-deb.sh` | 版本必须等于 `Cargo.toml`；架构映射 **amd64→`x86_64-unknown-linux-musl`**、arm64→`aarch64-…`；musl 缺失时回退 glibc **并警告**（动态链接需 libc6 约束）；**产物文件名里的 `~` 统一改成 `-`**（nfpm 按 Debian 规则把预发布写成 `26.410.106~dev.0`，但 GitHub Release 会把资产名里的 `~` 改写成 `.` → 清单/verify 与下载名不一致）；**包内 `Version:` 保持 `~`** |
| `build-deb.sh --foreign-bin` | 跨架构打包时跳过「执行二进制做版本自检」（仅用于二进制来自可信发布物，如 Release 的 zip；调用方必须核对 sha256）|
| deb 产物位置 | Release 资产 `rstun_<version>_{amd64,arm64}.deb`，由 `release.yml` 的 Linux 构建作业产出（lean、musl static-pie）；补历史版本时可从已发布 zip 打包，**不重跑流水线**（避免镜像 digest 变化）|
| Homebrew tap | `exvlan/homebrew-rstun` 的 `Formula/rstun.rb` 必须与同版本 Release 的 `rstun.rb` 类体一致（sha256 对得上）；每版发版后人工同步（`gen-brew.sh` 产物覆盖）|
| `gen-brew.sh <version> <sha256...>` | 只取 3 个 lean zip（`rstun-<platform>-<version>.zip`）；full 前缀 `rstun-full-` 不得误匹配 |
| `gen-sbom.sh --features lean\|full --out <path>` | CycloneDX 1.5；组件含 `type/name/version/bom-ref/purl/licenses`；`dependencies` 为**全可达图**、无悬空 ref |
| `deny.toml` | `licenses` 显式允许清单；`bans.wildcards=deny`；`multiple-versions=warn`；advisories 交由 `cargo audit`（`unmaintained=none`）|

## 3. Contracts

| 主题 | 规则 |
| --- | --- |
| 行为表唯一真源 | `docs/book/src/protocol.md`；README 只留 3–6 行摘要 + 链接。**禁止两处维护**（相同表格行 = 0）|
| 文档站触发 | `docs.yml` 的 `paths` 必须含 `docs/book/**`、**`CHANGELOG.md`**（changelog 页 `{{#include}}`）、自身 `.github/workflows/docs.yml`。`README.md` **不要求**触发：`docs/book` 不 include README（仅外链 GitHub README 锚点），README 编辑不影响文档站构建。**发版例外**：`release-prep` 的 release commit 由 `GITHUB_TOKEN` 推送，GitHub 不触发 push 类 workflow → `release-prep` 必须显式 `gh workflow run docs.yml --ref <branch>`；发布后验收核对 Pages 的 changelog/docker 页已显示新版本（2026-12-18 `26.410.109` 曾因漏刷停留在 `.108`）|
| Pages 权限 | 工作流级 `contents: read`；deploy 作业 `pages: write` + `id-token: write`；action 固定 SHA |
| 包范围 | 只发 **lean** 的 brew/deb；full 走 Release `rstun-full-*` 与镜像（避免同版本两个包）|
| deb 安装路径 | 二进制 `/usr/local/bin/rstun`（**有意选择**：不覆盖发行版包管理器；代价是 lintian E 级，已在 `contrib/README.md` 说明）|
| deb 服务 | unit 在 `/lib/systemd/system/rstun.service`；postinst 幂等、不 `rm -rf`、无 systemd 时不起服务；preremove 只 `daemon-reload`（不 stop，升级由 systemd 处理）|
| SBOM | 随 Release 上传（lean/full 各一份）；**内容不含 hashes/签名**（签名以独立 `<file>.bundle` 随 Release 提供，`SHA256SUMS` 覆盖其哈希）；`components` 含 build/proc-macro 闭包，**不是运行期 crate 数** |
| 资产数量 | 13 个核心资产（8 zip + 2 cdx + 1 rb + 2 deb）必须齐全，缺 SBOM/deb 直接失败；keyless 签名（`11-23-rstun-cosign`）再加 `SHA256SUMS` + 3 个 `.bundle` = **17**（`sign=false` 时 13）|
| 供应链门禁 | `cargo audit` 与 `cargo deny` **都**是必需作业（`deny` 无 `continue-on-error`）；豁免清单两处同步：`.cargo/audit.toml` 与 `deny.toml`，当前 ignore `RUSTSEC-2026-0387`（crypto-bigint 时序差异）与 `RUSTSEC-2026-0620`（curve25519-dalek AVX-512 后端；x-only 不受影响且 stable 无法启用该后端）——每条都必须写明「豁免依据 + 失效条件」 |
| helm 多副本 | `contrib/helm` 一个 release 只渲染**一个** rstun 实例：`replicaCount > 1`（无论是否开 cluster）**模板期 fail**。单成员模式（`cluster.enabled`）：要求 `replicaCount == 1`、非空 `cluster.members`（**每条**都做 `id@host:port` 格式/具体 IP/id 唯一校验，不只自己那条）、**`cluster.instanceId` 必填且出现在 `members` 里**；`--cluster-listen` 由该成员地址**推导**（`cluster.listen` 仅作显式覆盖，写了就必须与推导值逐字相等）；自成员地址必须是具体 IP（通配/主机名模板期 fail）。**集群 secret 契约（两种模式一致）**：`cluster.secret` 与 `cluster.existingSecret` 二选一且必须给一个（chart 比二进制更严，所有集群模式都强制）；`existingSecret` 用 `valueFrom.secretKeyRef`（key 默认 `RSTUN_CLUSTER_SECRET`）注入，**不得**同时渲染明文 env；两者同给 → fail。多成员形态 = 每成员一份 release、`cluster.deployments` 列表、或 `contrib/k8s/multi-instance.yaml`，**禁止**用 `replicaCount` 复制。`cluster.deployments` 非空时一个 release 渲染 N 个 Deployment + N 个 Service（`service.enabled` 控制是否出 Service），每成员固定且互不相同的 `node`、`hostNetwork: true`、具体 `listen` IP（两两不同）、全组同端口、`--cluster-listen` 取该成员自己的 `clusterAddr`、`--cluster-peer` 由同一列表推导；与 `cluster.enabled` 互斥；集群 RFC 5780 只能通过联邦（单实例 `rfc5780.enabled + altListen` 与集群模式互斥，模板期 fail）。模板期 fail：重复 id、`fullname-id` > 63（前缀已占满时给出「缩短 fullnameOverride」提示）、`listen`/`clusterAddr`/`tlsListen`/`dtlsListen` 非 IP 字面量或缺失（IPv4 前导零、IPv6 全零通配同样拒绝）、`clusterAddr` 重复、`relayPorts` 缺失/非法、`tcpRelayPorts` **可选**但非法或两两重叠或与本成员 `relayPorts` 重叠（启用 `--turn-tcp-relay` 时仍需给，由二进制启动校验兜底）、`tlsListen`/`dtlsListen` 只写一部分或端口不一致、`service.externalTrafficPolicy != Local`（`service.enabled` 时）、`secret`/`existingSecret` 都缺或同时给、非 `hostNetwork`。`envFrom` 支持 Secret 批量注入；集群密钥用 `cluster.existingSecret`（`valueFrom.secretKeyRef`），与明文 `cluster.secret` 互斥、二者必居其一；渲染用的端口/端口段一律按**十进制**解析（`03478` → 3478），不得依赖 Helm `int` 的 base-0 行为；`RSTUN_*` 只在同名 flag 缺席时生效 |
| 多实例 / 联邦部署示例 | 直接使用二进制的示例：plain 多实例 `contrib/k8s/multi-instance.yaml`（`rstun-a`/`rstun-b`，标签 `app=rstun`，`strategy: Recreate`，`--health-listen 0.0.0.0:9100` 供 kubelet probe（头部注释说明 9100 需节点防火墙限源），Pod 声明 `stun-udp`/`stun-tcp` 3478、`cluster-udp`/`cluster-tcp` 34970 与 `health` 9100/TCP）、`contrib/docker/compose.yaml`；RFC 5780 联邦 `contrib/k8s/multi-instance-federation.yaml`（两成员 `rstun-fed-a`/`rstun-fed-b`，标签 `app=rstun-federation`，`strategy: Recreate`，与 plain 多实例示例的 Deployment 名称/labels 不冲突以便 `kubectl apply -f contrib/k8s/` 并存；`hostNetwork`、各自节点具体 IPv4 作 `--listen` 且等于自己 `--cluster-peer` 的 IP、`--alt-peer` 互指、共同显式 `--alt-port 3479`、Pod 声明 `stun-alt-udp` 3479/UDP、密钥/TURN 认证走 `RSTUN_*` 不进 args）与 `contrib/docker/compose-federation.yaml`（同机 loopback `127.0.0.2`/`127.0.0.1`、`network_mode: host`、互指、共同 `--alt-port 3479`、TCP relay 按实例分片、`RSTUN_CLUSTER_SECRET` 等环境变量、healthcheck 各探自己 IP 的 9100；明确注释仅为 loopback 演示、生产用不同主机/真实 IP，以及端口被占用时的处理）。示例与文档必须注明 `--alt-peer` 需要 `26.410.111+` 或 main 构建（若 `:latest` 尚未包含联邦特性，用 `26.410.111+` 固定 tag 或 main 构建），并写清 `listen IP == cluster-peer IP`、共同 `altPort`、放行 `altPort/udp`、`--tcp` 下联邦 TCP Binding 不返回 5780 属性。校验：`script/ci/check-examples.sh`（YAML 解析 + 关键参数/端口/selector/Recreate/密钥断言；两份 multi-instance YAML 并存无同名 Deployment/selector 冲突；`docker compose -f contrib/docker/compose-federation.yaml config --format json` 与 `contrib/docker/compose.yaml config --format json` 及 `RSTUN_IMAGE` 覆盖）由 CI `examples` job 与 release-preflight 运行；`check-docs` 扫 `docs/book/src/**/*.md`、仓库根 `*.md`、`docs/{interop-matrix,browser-acceptance,perf}.md`、`contrib/README.md` 与 `script/lab/README.md`，因此 `docs/book/src/nat-discovery.md`、`README.md`、`docs/*.md`、`contrib/README.md` 与 `script/lab/README.md` 的链接/锚点/flag 都受检（`docs/interop-matrix.md` / `docs/browser-acceptance.md` / `docs/perf.md` / `contrib/README.md` / `script/lab/README.md` 的非 rstun flag 必须进 `ALLOW_NON_RSTUN` 并写理由，禁止 `--cluster-*` 这类会被拆成未定义 flag 的写法）。文档中不写死当前版本号（易过期；Helm 指向 `values.yaml`/release-prep）|
| helm RFC 5780 联邦 | values：`rfc5780.federation.enabled`（默认 false）与 `rfc5780.federation.altPeer`（单成员模式用，默认 `""`）、`rfc5780.altPort`（联邦模式**必填显式** 1–65535，所有参与者共用，不回退 `listen+1`）、`cluster.deployments[].altPeer`（可选；非空即联邦参与者，留空为非参与者且不得被指向）。联邦开启时要求 `rfc5780.enabled=true`、`altListen==""`、且必须处于集群模式（`cluster.enabled` 或 `cluster.deployments` 恰好其一；关闭联邦时集群模式 + `rfc5780.enabled` 仍 fail/提示改用联邦）；单成员模式要求 `federation.altPeer` 必填、非自指、存在于 `cluster.members`，`listen.addresses` 恰一个具体 IPv4 且 IP 与成员表里本实例地址一致；多成员模式要求顶层 `federation.altPeer` 为空、参与者 ≥2、参与者 `listen` 具体 IPv4 且 `clusterAddr` IP 与 `listen` IP 相同、`altPeer` 非自指/目标存在且是参与者、每个参与者入度恰为 1（替换环；重复目标/缺前驱 fail）；`altPort` 不得与 `listen` / 参与者 `clusterAddr` / `tlsListen` / `dtlsListen` /（`service.enabled` 时）`service.port` 冲突。渲染：参与者输出 `--alt-peer=<id>` 与规范化十进制 `--alt-port=<P>`、**绝不**输出 `--alt-listen`，非参与者两者都不输出；参与者 Pod 增加 `stun-alt-udp`（UDP，`containerPort=altPort`），开启 Service 时参与者 Service 增加 `stun-alt-udp`（`port/targetPort=altPort`，UDP），非参与者不暴露；`--cluster-*`、secret 仅 env（不进 args）契约不变。**默认 values 渲染与改动前逐字节一致**，既有非联邦 fixtures 不回归。模板期不校验地址可达性与跨 release 完整环（单成员由二进制 HELLO v4 握手校验）|

## 4. Validation & Error Matrix

| 条件 | 行为 |
| --- | --- |
| 文档里 `--flag` 不存在 / help 片段与真实输出不一致 / 链接或锚点失效（含 `contrib/README.md`、`script/lab/README.md` 与 `docs/*.md`） | `check-docs.sh` exit 1 |
| `check-examples.sh` 断言失败（如删 `Recreate`、改 `--alt-peer`、密钥进 compose command、重复 Deployment 名） | 一次收集全部失败并 exit 1，打印每条 `FAIL`；CI `examples` / preflight `examples` 步骤失败 |
| 缺 `python3`/PyYAML/`docker compose` | `check-examples.sh` 明确报错并 exit 2（不静默 SKIP）；CI 负责先装 `python3-yaml` 并断言 `docker compose version` |
| CI `examples` job 或 release-preflight `docs`/`helm`/`examples`/`workflows` 任一非 success | CI/preflight 失败（preflight Summary 判定 FAIL） |
| 发版 commit 由 `GITHUB_TOKEN` 推送，push 事件不触发 `docs.yml` | `release-prep` 显式 dispatch `docs.yml`；发布后核对 Pages changelog/docker 版本 |
| 行为表**删一整行** | `check-docs.sh` **不报**（已知限制；真值由冻结测试 + 三套 lab 锁实现）。不得用行数断言替代 |
| 散文里的默认值写错（不在 help 块内） | 无自动守卫（人工核对；当前已逐项核对正确）|
| 版本与 `Cargo.toml` 不一致 | `build-deb.sh` / `gen-brew.sh` exit 1 |
| 预发布窗口（`main` 的 `Cargo.toml` 是 `-dev.N`）| 6 处版本钉死点**都会**指向该 dev 版本（README/docker/k8s/compose/Helm），这是 `check-version-pins` 的既有语义；发布 dev 后必须 **yank 对应 crate**（否则 `cargo install rstun` 会装到预发布），并在文档里注明「稳定版用 `:latest` / releases/latest」，下一个正式版会一次性刷回 |
| musl 产物缺失 | 回退 glibc 并打 3 行警告；**发布前必须确认走 musl** |
| SBOM 缺组件/悬空 ref | 生成脚本自检失败 |
| Release 资产 ≠ 13（未签名）/ 17（已签名）（或 deb ≠ 2）| release 作业 `::error::` |
| 联邦模式缺/非法 `rfc5780.altPort`、与非参与者/冲突端口/非法环/非法 IP 等 | helm 模板期 fail（关键字含 `altPort`/`altPeer`/`入度`/`IPv4`/`clusterAddr`/`冲突` 等），`check-helm.sh` 逐条断言 |

## 5. Good / Base / Bad

- **Good**：行为表单一副本 + `check-docs` 守 help/参数/指标/链接；deb 走 musl 并校验；SBOM 全图。
- **Base**：只 `mdbook build` 成功就当文档没问题。
- **Bad**：`target/${ARCH}*-unknown-linux-musl` 这类 glob（`amd64*` 永不匹配，静默打出 glibc 包）；两处维护行为表。

## 6. Tests Required（断言点）

1. `check-docs.sh` 正例 exit 0（扫描 23 个 markdown：`docs/book/src/**/*.md`、仓库根 `*.md`、`docs/{interop-matrix,browser-acceptance,perf}.md`、`contrib/README.md` 与 `script/lab/README.md`）；**反证**：改一个 `--flag`（含 `docs/interop-matrix.md` / `docs/perf.md` / `script/lab/README.md`）、改 help 默认值、改 README→docs 链接、改跨章锚点、改 `docs/interop-matrix.md` 链接、改 `contrib/README.md` 的 flag/链接、改 `script/lab/README.md` 的 flag/链接 → 各 exit 1；`script/lab/README.md` 缺失（同 `contrib/README.md`）→ 显式 fail。
2. `mdbook build docs/book` 成功；`book/` 在 `.gitignore`。
3. `helm template contrib/helm` 默认渲染成功且与改动前**逐字节一致**（单实例路径不受 `cluster.deployments` 影响）；
   自动化子集由 `script/ci/check-helm.sh` 覆盖（CI 的 `helm` job，helm v3.16.4；
   `quality-gates.md` §5.3）：2 Deployment + 2 Service、两成员 `--cluster-peer` 逐行相同、
   `--cluster-listen` 等于各自 `clusterAddr`、`--cluster-instance-id` 各不相同、`nodeSelector` 指向各自节点、
   `--relay-ports`/`--tcp-relay-ports` 按成员渲染、明文 secret 不在 `args`、`existingSecret` → `valueFrom`；
   `service.enabled=false` 时不出 Service；
   **用渲染出的 args 真启动两个二进制**（本地把 IP 换成 127.0.0.1/127.0.0.2）必须都成功并打印多实例启用日志。
   单成员模式负例必须失败：`replicaCount=2`、`replicaCount=2 + cluster.enabled`、
   `cluster.enabled` 缺 `members`、`members` 里有非法条目/重复 id、`cluster.enabled` 缺 `instanceId` /
   `instanceId` 不在 `members` 里 / `cluster.listen` 与推导值不一致、
   `secret` 与 `existingSecret` 都缺或同时给。
   成员模式负例必须失败：与 `enabled` 互斥、重复 id、id 超长、`listen` 端口不一致、`listen` IP 重复、
   `listen` 为通配/主机名、`clusterAddr` 非 IP、`tlsListen` 只写一部分或端口不一致、
   `tcpRelayPorts` 两两重叠、`tcpRelayPorts` 与本成员 `relayPorts` 重叠、缺 node、缺 clusterAddr、
   缺 relayPorts、缺 secret/existingSecret（或同时给）、`clusterAddr` 重复、`hostNetwork=false`、
   集群模式 + `rfc5780.enabled` 而未开联邦、`externalTrafficPolicy != Local`；
   正例渲染出 `--cluster-listen/--cluster-peer×N/--cluster-instance-id/--tcp-relay-ports`
   且密钥只出现在 `RSTUN_CLUSTER_SECRET` 环境变量、不出现在 `args`。
   RFC 5780 联邦正例：`members-federation.yaml`（3 成员环 a→b→c→a，共同 `altPort=3479`，
   existingSecret）渲染 3 Deployment + 3 Service、每成员 `--alt-peer` 按环、`--alt-port=3479`、
   无 `--alt-listen`、Pod 与 Service 都有 `stun-alt-udp`/3479、secret 不进 args；
   `single-federation.yaml`（`cluster.enabled` a→b）渲染 `--alt-peer=b`/`--alt-port=3479`/无
   `--alt-listen`/Pod+Service `stun-alt-udp`、`--cluster-listen` 仍由成员表推导、`secretKeyRef`；
   部分参与（c 留空 `altPeer`、a↔b 成环）c 不渲染 alt 参数/端口；默认渲染与既有非联邦 fixtures
   保持逐字节/断言不变且默认不含 `--alt-peer`/`--alt-port`/`stun-alt-udp`。
   RFC 5780 联邦负例必须失败且含关键字：联邦开启但 `rfc5780.enabled=false`、非集群模式、
   `altListen` 非空、缺/0/>65535/非数字 `altPort`；单成员缺 `altPeer`/自指/不在 members、
   `listen.addresses` 多项/通配/IPv6、自成员地址 IP 与 listen IP 不一致、`altPort` 冲突
   listen / clusterAddr / service.port；多成员非联邦写 `altPeer`、顶层 `federation.altPeer` 非空、
   仅 1 个参与者、自指、目标不存在/非参与者、重复目标（入度 2）、环不完整、参与者 listen
   IPv6/通配、参与者 `clusterAddr` IP 与 listen 不一致、`altPort` 冲突 listen / clusterAddr /
   tlsListen / dtlsListen / service.port。
3. `cargo deny check` 四项 ok；`cargo audit` exit 0。
4. `build-deb.sh`：版本不符 exit 1；`dpkg -c` 权限正确；`systemd-analyze verify` ok。
5. `gen-brew.sh`：`ruby -c` 通过；版本/资产缺失负例 exit 1。
6. `gen-sbom.sh`：`--features lean|full --out …` 产物符合 CycloneDX 1.5，`dependencies` 无悬空。
7. workflow/template YAML 可解析；action SHA 全 40 位且与注释版本一致。
8. `check-examples.sh` 正例 exit 0 且打印断言计数（当前 K8s + Compose 全部不变量）；**反证**：删 `strategy: Recreate`、改 `--alt-peer`、给 compose command 注入明文 secret、制造重复 Deployment 名称/selector 冲突 → exit 1 且 FAIL 行可定位；缺 PyYAML/`docker compose` → exit 2。

## 7. Wrong vs Correct

#### Wrong
```bash
# 架构变量直接拼进 target 三元组：amd64* 永不匹配
BIN="target/${ARCH}*-unknown-linux-musl/release/rstun"
```
```python
# SBOM 只写 root→direct 一条边：其余组件没有入边
dependencies = [{"ref": root, "dependsOn": [direct]}]
```

#### Correct
```bash
case "$ARCH" in
  amd64) TRIPLE=x86_64-unknown-linux-musl ;;
  arm64) TRIPLE=aarch64-unknown-linux-musl ;;
esac
BIN="target/${TRIPLE}/release/rstun"
```
```python
# BFS 全可达图，保留 normal 边，废弃悬空 ref
```
