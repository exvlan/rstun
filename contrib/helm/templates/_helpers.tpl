{{/*
两个名字宏：`rstun.fullname`（资源名前缀）与 `rstun.labels`。
刻意不引 bitnami/common —— chart 自带所需的一切。
*/}}
{{- define "rstun.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" -}}
{{- end -}}

{{- define "rstun.fullname" -}}
{{- if .Values.fullnameOverride -}}
{{- .Values.fullnameOverride | trunc 63 | trimSuffix "-" -}}
{{- else -}}
{{- $name := default .Chart.Name .Values.nameOverride -}}
{{- if contains $name .Release.Name -}}
{{- .Release.Name | trunc 63 | trimSuffix "-" -}}
{{- else -}}
{{- printf "%s-%s" .Release.Name $name | trunc 63 | trimSuffix "-" -}}
{{- end -}}
{{- end -}}
{{- end -}}

{{- define "rstun.labels" -}}
app.kubernetes.io/name: {{ include "rstun.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
helm.sh/chart: {{ printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" | trunc 63 | trimSuffix "-" }}
{{- end -}}

{{- define "rstun.selectorLabels" -}}
app.kubernetes.io/name: {{ include "rstun.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end -}}

{{/*
多实例模板的地址/端口段校验（全部在模板期 `fail`，别等到 Pod CrashLoop 才发现）。
Go template 的 `=` 赋值可以改外层变量（range 内也生效），下面的累积器都靠这一点。
*/}}

{{/*
解析 `id@host:port` 成员表，返回该 id 的 host:port；找不到返回 ""。
条目缺少 `@` 或同一个 id 出现多次 → fail。
参数：dict "id" <string> "members" <list of "id@host:port">。
*/}}
{{- define "rstun.clusterMemberAddr" -}}
{{- $id := toString .id -}}
{{- $found := "" -}}
{{- $count := 0 -}}
{{- range .members -}}
{{- $parts := splitList "@" (toString .) -}}
{{- if ne (len $parts) 2 -}}
{{- fail (printf "cluster.members 的条目 %q 必须是 id@host:port（例如 a@10.0.0.11:34970）" (toString .)) -}}
{{- end -}}
{{- if eq (index $parts 0) $id -}}
{{- $found = index $parts 1 -}}
{{- $count = add1 $count -}}
{{- end -}}
{{- end -}}
{{- if gt $count 1 -}}
{{- fail (printf "cluster.members 里 id %q 出现了 %d 次 —— 成员 id 必须唯一" $id $count) -}}
{{- end -}}
{{- $found -}}
{{- end -}}

{{/*
十进制解析（Helm 的 `int` 走 base-0：`049152` 会被当八进制甚至解析成 0）。
调用方已用正则确认是纯数字；这里只负责去掉前导零。
*/}}
{{- define "rstun.dec" -}}
{{- $s := toString . -}}
{{- $t := regexReplaceAll "^0+" $s "" -}}
{{- if eq $t "" -}}0{{- else -}}{{ int $t }}{{- end -}}
{{- end -}}

{{/*
校验 IPv6 字面量（**已去掉方括号**）：分组数、每组 1-4 位十六进制、`::` 至多一次。
只做「是不是合法 IPv6 写法」，通配（`::` / 全零）由 requireAddr 另外按「去 0 与冒号后为空」拒绝。

为什么不用一个正则：Go 的 RE2 没有反向引用，`::` 最多一次 + 分组数随是否含 `::` 变化
（有 `::` 时 ≤7、无 `::` 时恰好 8）没法用线性正则表达，只能切开再数。

参数：dict "value" <去括号后的地址> "what" <错误信息前缀，已含 `%s=%q`>。
*/}}
{{- define "rstun.requireIpv6" -}}
{{- $host := toString .value -}}
{{- $what := .what -}}
{{- $halves := splitList "::" $host -}}
{{- if gt (len $halves) 2 -}}
{{- fail (printf "%s 主机部分 %q 不是合法的 IPv6 字面量：`::` 至多出现一次" $what $host) -}}
{{- end -}}
{{- $groups := 0 -}}
{{- range $half := $halves -}}
{{- if ne $half "" -}}
{{- /* 半段里再出现空分组 = 多写了冒号（`1:::2`、`:::`、`1:` 之类）。 */ -}}
{{- if or (hasPrefix ":" $half) (hasSuffix ":" $half) -}}
{{- fail (printf "%s 主机部分 %q 不是合法的 IPv6 字面量：冒号位置不对（`::` 只能压缩一段连续的全零分组）" $what $host) -}}
{{- end -}}
{{- range $group := splitList ":" $half -}}
{{- if not (regexMatch "^[0-9a-fA-F]{1,4}$" $group) -}}
{{- fail (printf "%s 主机部分 %q 不是合法的 IPv6 字面量：分组 %q 必须是 1-4 位十六进制" $what $host $group) -}}
{{- end -}}
{{- $groups = add1 $groups -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- if eq (len $halves) 2 -}}
{{- if gt $groups 7 -}}
{{- fail (printf "%s 主机部分 %q 不是合法的 IPv6 字面量：含 `::` 时最多 7 个分组（当前 %d）" $what $host $groups) -}}
{{- end -}}
{{- else if ne $groups 8 -}}
{{- fail (printf "%s 主机部分 %q 不是合法的 IPv6 字面量：不含 `::` 时必须恰好 8 个分组（当前 %d）" $what $host $groups) -}}
{{- end -}}
{{- end -}}

{{/*
校验一个 `host:port`：host 必须是 IP 字面量（IPv4 或带方括号的 IPv6），端口 1-65535。
默认拒绝通配地址（`0.0.0.0` / `::`）；`wildcard: true` 时放行。
参数：dict "value" <string> "what" <描述> ["wildcard" <bool>]。
*/}}
{{- define "rstun.requireAddr" -}}
{{- $v := toString .value -}}
{{- $what := .what -}}
{{- $host := "" -}}
{{- $port := "" -}}
{{- if hasPrefix "[" $v -}}
{{- $parts := splitList "]:" $v -}}
{{- if ne (len $parts) 2 -}}
{{- fail (printf "%s=%q 必须写成 [IPv6]:port（例如 [::1]:34970）" $what $v) -}}
{{- end -}}
{{- $host = trimPrefix "[" (index $parts 0) -}}
{{- $port = index $parts 1 -}}
{{- include "rstun.requireIpv6" (dict "value" $host "what" (printf "%s=%q" $what $v)) -}}
{{- else -}}
{{- $parts := splitList ":" $v -}}
{{- if ne (len $parts) 2 -}}
{{- fail (printf "%s=%q 必须是 host:port（IPv6 请写成 [addr]:port）" $what $v) -}}
{{- end -}}
{{- $host = index $parts 0 -}}
{{- $port = index $parts 1 -}}
{{- if not (regexMatch "^([0-9]{1,3}\\.){3}[0-9]{1,3}$" $host) -}}
{{- fail (printf "%s=%q 的主机部分不是 IPv4 字面量（不接受 localhost / 主机名）" $what $v) -}}
{{- end -}}
{{- range $octet := splitList "." $host -}}
{{- if not (regexMatch "^(0|[1-9][0-9]{0,2})$" $octet) -}}
{{- fail (printf "%s=%q 的 IPv4 段 %q 不能有前导零（二进制按十进制解析）" $what $v $octet) -}}
{{- end -}}
{{- if gt (int $octet) 255 -}}
{{- fail (printf "%s=%q 的 IPv4 段 %s 超出 0-255" $what $v $octet) -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- if not (regexMatch "^[0-9]+$" $port) -}}
{{- fail (printf "%s=%q 的端口必须是数字" $what $v) -}}
{{- end -}}
{{- $n := include "rstun.dec" $port | int -}}
{{- if or (lt $n 1) (gt $n 65535) -}}
{{- fail (printf "%s=%q 的端口必须在 1-65535" $what $v) -}}
{{- end -}}
{{- if not .wildcard -}}
{{- /* `0.0.0.0` 与任何「去掉 0 和冒号后为空」的 IPv6 写法（`::`、`0:0:…:0`）都是通配。 */ -}}
{{- $onlyZeros := eq (regexReplaceAll "[0:]" $host "") "" -}}
{{- if or (eq $host "0.0.0.0") $onlyZeros -}}
{{- fail (printf "%s=%q 不能是通配地址 —— 多实例需要具体 IP（回程源地址必须稳定）" $what $v) -}}
{{- end -}}
{{- end -}}
{{- end -}}

{{/*
校验整张成员表：每条必须是 `id@host:port`（地址为具体 IP），id 非空且唯一。
单成员模式用它覆盖**全部**条目（不只自己那条）。
参数：成员列表（list of string）。
*/}}
{{- define "rstun.validateMembers" -}}
{{- $ids := dict -}}
{{- range $entry := . -}}
{{- $parts := splitList "@" (toString $entry) -}}
{{- if ne (len $parts) 2 -}}
{{- fail (printf "cluster.members 的条目 %q 必须是 id@host:port（例如 a@10.0.0.11:34970）" (toString $entry)) -}}
{{- end -}}
{{- $id := index $parts 0 -}}
{{- if eq $id "" -}}
{{- fail (printf "cluster.members 的条目 %q 缺少成员 id" (toString $entry)) -}}
{{- end -}}
{{- if hasKey $ids $id -}}
{{- fail (printf "cluster.members 的 id 重复：%s" $id) -}}
{{- end -}}
{{- $_ := set $ids $id true -}}
{{- include "rstun.requireAddr" (dict "value" (index $parts 1) "what" (printf "cluster.members 里成员 %s 的地址" $id)) -}}
{{- end -}}
{{- end -}}

{{/* `host:port` → host（调用方已用 rstun.requireAddr 校验过格式）。 */}}
{{- define "rstun.addrHost" -}}
{{- $v := toString . -}}
{{- if hasPrefix "[" $v -}}
{{- trimPrefix "[" (index (splitList "]:" $v) 0) -}}
{{- else -}}
{{- index (splitList ":" $v) 0 -}}
{{- end -}}
{{- end -}}

{{/* `host:port` → port。 */}}
{{- define "rstun.addrPort" -}}
{{- splitList ":" (toString .) | last -}}
{{- end -}}

{{/*
校验 `lo-hi` 端口段，返回 `"lo hi"`（空格分隔，调用方 splitList 取回）。
参数：dict "value" <string> "what" <描述>。
*/}}
{{- define "rstun.portRange" -}}
{{- $v := toString .value -}}
{{- $what := .what -}}
{{- $parts := splitList "-" $v -}}
{{- if ne (len $parts) 2 -}}
{{- fail (printf "%s=%q 必须是 lo-hi（例如 51000-51099）" $what $v) -}}
{{- end -}}
{{- $lo := index $parts 0 -}}
{{- $hi := index $parts 1 -}}
{{- if or (not (regexMatch "^[0-9]+$" $lo)) (not (regexMatch "^[0-9]+$" $hi)) -}}
{{- fail (printf "%s=%q 的 lo/hi 必须是数字" $what $v) -}}
{{- end -}}
{{- $l := include "rstun.dec" $lo | int -}}
{{- $h := include "rstun.dec" $hi | int -}}
{{- if or (lt $l 1) (gt $h 65535) (gt $l $h) -}}
{{- fail (printf "%s=%q 必须满足 1 <= lo <= hi <= 65535" $what $v) -}}
{{- end -}}
{{- printf "%d %d" $l $h -}}
{{- end -}}

{{/*
RFC 5780 联邦：要求具体 IPv4 `host:port`（复用 requireAddr，额外拒绝 IPv6；通配/主机名已由
requireAddr 拒绝）。参数：dict "value" <string> "what" <描述>。
*/}}
{{- define "rstun.requireIpv4Addr" -}}
{{- $v := toString .value -}}
{{- $what := .what -}}
{{- include "rstun.requireAddr" (dict "value" $v "what" $what) -}}
{{- if hasPrefix "[" $v -}}
{{- fail (printf "%s=%q 必须是具体 IPv4 地址（RFC 5780 联邦只支持 IPv4）" $what $v) -}}
{{- end -}}
{{- end -}}

{{/*
RFC 5780 联邦的 `rfc5780.altPort`：必填、十进制 1-65535（`rstun.dec` 去前导零），返回规范化
十进制字符串。缺失/空/非数字/越界一律 fail（不回退 listen+1）。
参数：dict "value" <any> "what" <描述>。
*/}}
{{- define "rstun.federationAltPort" -}}
{{- $v := .value -}}
{{- $what := .what | default "rfc5780.altPort" -}}
{{- if or (kindIs "invalid" $v) (and (kindIs "string" $v) (eq (trim (toString $v)) "")) -}}
{{- fail (printf "%s 必填：RFC 5780 联邦需要显式端口（1-65535，不回退 listen+1；所有参与者必须相同）" $what) -}}
{{- end -}}
{{- $s := toString $v -}}
{{- if not (regexMatch "^[0-9]+$" $s) -}}
{{- fail (printf "%s=%q 必须是十进制端口（1-65535）" $what $s) -}}
{{- end -}}
{{- $n := include "rstun.dec" $s | int -}}
{{- if or (lt $n 1) (gt $n 65535) -}}
{{- fail (printf "%s=%q 必须在 1-65535" $what $s) -}}
{{- end -}}
{{- include "rstun.dec" $s -}}
{{- end -}}

{{/*
altPeer 值规范化：缺失/null/空字符串视为「未参与」返回 ""；非空只接受**字符串**成员 id
（数字 0、布尔 false、列表/映射一律 fail —— Go template 的 `if` 会把它们当假值静默跳过）。
参数：dict "value" <any> "what" <描述，含 altPeer>。
*/}}
{{- define "rstun.altPeer" -}}
{{- $v := .value -}}
{{- $what := .what | default "altPeer" -}}
{{- if kindIs "invalid" $v -}}
{{- else if not (kindIs "string" $v) -}}
{{- fail (printf "%s 必须是字符串成员 id，不接受数字/布尔/列表/映射（当前值 %v，类型 %s）" $what $v (kindOf $v)) -}}
{{- else -}}
{{- $v -}}
{{- end -}}
{{- end -}}

{{/*
RFC 5780 集群联邦的共享模板期校验（不产出任何 YAML；调用方用 `include` 触发）。
- 关闭联邦：拒绝 stray altPeer；拒绝集群模式 + 单实例 rfc5780.altListen；
- 开启联邦：要求 rfc5780.enabled=true、altListen 为空、集群模式恰好其一、altPort 必填合法；
  - cluster.enabled（单成员/每成员一份 release）：altPeer 必填/非自指/在 members；
    listen.addresses 恰 1 个 concrete IPv4；自成员地址 IP == listen IP；altPort 不与
    listen / cluster-listen / service.port 冲突；
  - cluster.deployments（一个 release 多成员）：顶层 altPeer 留空；参与者 >=2；
    参与者 listen concrete IPv4、clusterAddr IP == listen IP、altPeer 非自指且目标存在且是
    参与者；每个参与者入度恰为 1（置换环）；altPort 不与 listen / 参与者 clusterAddr /
    tlsListen / dtlsListen / service.port 冲突。
*/}}
{{- define "rstun.validateRfc5780Federation" -}}
{{- $root := . -}}
{{- $rfc := $root.Values.rfc5780 -}}
{{- $fed := $rfc.federation | default (dict "enabled" false "altPeer" "") -}}
{{- $fedEnabled := $fed.enabled | default false -}}
{{- $deps := $root.Values.cluster.deployments | default (list) -}}
{{- $hasDeps := gt (len $deps) 0 -}}
{{- $clusterEnabled := $root.Values.cluster.enabled | default false -}}
{{- $clusterMode := or $clusterEnabled $hasDeps -}}
{{- $topAltPeer := include "rstun.altPeer" (dict "value" $fed.altPeer "what" "rfc5780.federation.altPeer") -}}
{{- if not $fedEnabled -}}
{{- if ne $topAltPeer "" -}}
{{- fail (printf "设置了 rfc5780.federation.altPeer=%q 但 rfc5780.federation.enabled=false —— 联邦需要同时开启 rfc5780.federation.enabled=true 与 rfc5780.enabled=true（或清空 altPeer）" $topAltPeer) -}}
{{- end -}}
{{- range $m := $deps -}}
{{- $mA := include "rstun.altPeer" (dict "value" $m.altPeer "what" (printf "成员 %s 的 altPeer" $m.id)) -}}
{{- if ne $mA "" -}}
{{- fail (printf "成员 %s 设置了 altPeer=%q 但 rfc5780.federation.enabled=false —— 需要同时开启 rfc5780.federation.enabled=true 与 rfc5780.enabled=true" $m.id $mA) -}}
{{- end -}}
{{- end -}}
{{- if and $rfc.enabled $clusterMode -}}
{{- fail "rfc5780.enabled=true 不能用于集群模式（单实例 rfc5780.altListen 形态需要本机两个 IP）：集群 RFC 5780 请使用 rfc5780.federation.enabled=true（配合 rfc5780.altPort 与 altPeer），或关闭 rfc5780" -}}
{{- end -}}
{{- else -}}
{{- if not $rfc.enabled -}}
{{- fail "rfc5780.federation.enabled=true 需要 rfc5780.enabled=true（联邦是 RFC 5780 的集群形态，模板不隐式推断）" -}}
{{- end -}}
{{- if $rfc.altListen -}}
{{- fail "rfc5780.altListen 与联邦互斥：联邦使用 --alt-peer/--alt-port，不能同时设置 rfc5780.altListen" -}}
{{- end -}}
{{- if not $clusterMode -}}
{{- fail "rfc5780.federation 需要集群模式：请启用 cluster.enabled=true（单成员/每成员一份 release）或 cluster.deployments（一个 release 多成员）" -}}
{{- end -}}
{{- if and $clusterEnabled $hasDeps -}}
{{- fail "cluster.deployments 与 cluster.enabled 互斥：前者自动渲染每个成员；后者用于「每个成员各装一份 release」" -}}
{{- end -}}
{{- $altPortStr := include "rstun.federationAltPort" (dict "value" $rfc.altPort "what" "rfc5780.altPort") -}}
{{- $altPort := int $altPortStr -}}
{{- if not $hasDeps -}}
{{- $instanceId := toString $root.Values.cluster.instanceId -}}
{{- $peer := $topAltPeer -}}
{{- if eq $peer "" -}}
{{- fail "rfc5780.federation.enabled=true 且 cluster.enabled=true 时 rfc5780.federation.altPeer 必填（本实例联邦后继成员 id）" -}}
{{- end -}}
{{- if eq $peer $instanceId -}}
{{- fail (printf "rfc5780.federation.altPeer=%q 不能指向自己（cluster.instanceId=%q）—— 联邦环需要不同成员作为另一 IP" $peer $instanceId) -}}
{{- end -}}
{{- $peerAddr := include "rstun.clusterMemberAddr" (dict "id" $peer "members" $root.Values.cluster.members) -}}
{{- if not $peerAddr -}}
{{- fail (printf "rfc5780.federation.altPeer=%q 不在 cluster.members 里 —— 成员表必须包含完整集群（含联邦后继）" $peer) -}}
{{- end -}}
{{- $addrs := $root.Values.listen.addresses | default (list) -}}
{{- if ne (len $addrs) 1 -}}
{{- fail (printf "RFC 5780 联邦要求 listen.addresses 恰好 1 个具体 IPv4（当前 %d 项）—— 参与者只能有一个 concrete IPv4 作为 listen_ipv4" (len $addrs)) -}}
{{- end -}}
{{- $listen := toString (index $addrs 0) -}}
{{- include "rstun.requireIpv4Addr" (dict "value" $listen "what" "RFC 5780 联邦的 listen.addresses[0]") -}}
{{- $selfAddr := include "rstun.clusterMemberAddr" (dict "id" $instanceId "members" $root.Values.cluster.members) -}}
{{- if not $selfAddr -}}
{{- fail (printf "cluster.instanceId=%q 不在 cluster.members 里 —— RFC 5780 联邦需要本实例的成员地址" $instanceId) -}}
{{- end -}}
{{- $selfHost := include "rstun.addrHost" $selfAddr -}}
{{- $listenHost := include "rstun.addrHost" $listen -}}
{{- if ne $selfHost $listenHost -}}
{{- fail (printf "本实例在 cluster.members 的地址 %q 的 IP %q 与 listen %q 的 IPv4 %q 不一致 —— 联邦要求成员的 --cluster-peer IP 等于自身 --listen IPv4" $selfAddr $selfHost $listen $listenHost) -}}
{{- end -}}
{{- $listenPort := include "rstun.dec" (include "rstun.addrPort" $listen) | int -}}
{{- if eq $altPort $listenPort -}}
{{- fail (printf "rfc5780.altPort=%d 与 listen 端口 %d 冲突 —— CHANGE-REQUEST 需要第二个端口" $altPort $listenPort) -}}
{{- end -}}
{{- $selfPort := include "rstun.dec" (include "rstun.addrPort" $selfAddr) | int -}}
{{- if eq $altPort $selfPort -}}
{{- fail (printf "rfc5780.altPort=%d 与 cluster-listen/clusterAddr 端口 %d 冲突 —— 请选一个独立端口" $altPort $selfPort) -}}
{{- end -}}
{{- if $root.Values.service.enabled -}}
{{- $svcPort := include "rstun.dec" $root.Values.service.port | int -}}
{{- if eq $altPort $svcPort -}}
{{- fail (printf "rfc5780.altPort=%d 与 service.port=%d 冲突 —— Service 端口名/数值需要独立" $altPort $svcPort) -}}
{{- end -}}
{{- end -}}
{{- else -}}
{{- $topPeer := $topAltPeer -}}
{{- if ne $topPeer "" -}}
{{- fail "cluster.deployments 模式下 rfc5780.federation.altPeer 必须留空 —— 请改为在每个参与者条目写 cluster.deployments[].altPeer" -}}
{{- end -}}
{{- $ids := dict -}}
{{- range $m := $deps -}}
{{- $_ := set $ids $m.id true -}}
{{- end -}}
{{- $participants := dict -}}
{{- $plist := list -}}
{{- range $m := $deps -}}
{{- $mA := include "rstun.altPeer" (dict "value" $m.altPeer "what" (printf "成员 %s 的 altPeer" $m.id)) -}}
{{- if ne $mA "" -}}
{{- $_ := set $participants $m.id $m -}}
{{- $plist = append $plist $m -}}
{{- end -}}
{{- end -}}
{{- if lt (len $plist) 2 -}}
{{- fail (printf "rfc5780.federation.enabled=true 需要至少 2 个联邦参与者（cluster.deployments[].altPeer 非空；当前 %d 个）—— 置换环至少两个成员" (len $plist)) -}}
{{- end -}}
{{- $indegree := dict -}}
{{- range $p := $plist -}}
{{- $_ := set $indegree $p.id 0 -}}
{{- end -}}
{{- range $m := $plist -}}
{{- include "rstun.requireIpv4Addr" (dict "value" $m.listen "what" (printf "联邦参与者 %s 的 listen" $m.id)) -}}
{{- $listenHost := include "rstun.addrHost" $m.listen -}}
{{- include "rstun.requireIpv4Addr" (dict "value" $m.clusterAddr "what" (printf "联邦参与者 %s 的 clusterAddr" $m.id)) -}}
{{- $clusterHost := include "rstun.addrHost" $m.clusterAddr -}}
{{- if ne $listenHost $clusterHost -}}
{{- fail (printf "成员 %s 的 clusterAddr=%q 的 IP %q 与 listen=%q 的 IPv4 %q 不一致 —— 联邦要求 clusterAddr IP 等于 listen IP（否则 --cluster-peer IP 无法对齐 alt_other_ipv4）" $m.id $m.clusterAddr $clusterHost $m.listen $listenHost) -}}
{{- end -}}
{{- $peer := include "rstun.altPeer" (dict "value" $m.altPeer "what" (printf "成员 %s 的 altPeer" $m.id)) -}}
{{- if eq $peer $m.id -}}
{{- fail (printf "成员 %s 的 altPeer=%q 不能指向自己 —— 联邦环需要不同成员作为另一 IP" $m.id $peer) -}}
{{- end -}}
{{- if not (hasKey $ids $peer) -}}
{{- fail (printf "成员 %s 的 altPeer=%q 不在 cluster.deployments 里 —— 联邦目标必须存在于本列表" $m.id $peer) -}}
{{- end -}}
{{- if not (hasKey $participants $peer) -}}
{{- fail (printf "成员 %s 的 altPeer=%q 不是联邦参与者（该成员未设置 altPeer）—— 非参与者不能被指向" $m.id $peer) -}}
{{- end -}}
{{- $_ := set $indegree $peer (add1 (int (get $indegree $peer))) -}}
{{- end -}}
{{- range $p := $plist -}}
{{- $n := int (get $indegree $p.id) -}}
{{- if gt $n 1 -}}
{{- fail (printf "联邦环非法：参与者 %s 的入度为 %d（应恰好为 1）—— 有多个参与者重复指向同一目标" $p.id $n) -}}
{{- end -}}
{{- if lt $n 1 -}}
{{- fail (printf "联邦环非法：参与者 %s 的入度为 %d（应恰好为 1）—— 缺少前驱，不是完整置换环" $p.id $n) -}}
{{- end -}}
{{- end -}}
{{- range $m := $deps -}}
{{- $lp := include "rstun.dec" (include "rstun.addrPort" $m.listen) | int -}}
{{- if eq $altPort $lp -}}
{{- fail (printf "rfc5780.altPort=%d 与成员 %s 的 listen 端口 %d 冲突 —— CHANGE-REQUEST 需要第二个端口" $altPort $m.id $lp) -}}
{{- end -}}
{{- if $m.tlsListen -}}
{{- $tp := include "rstun.dec" (include "rstun.addrPort" $m.tlsListen) | int -}}
{{- if eq $altPort $tp -}}
{{- fail (printf "rfc5780.altPort=%d 与成员 %s 的 tlsListen 端口 %d 冲突 —— 请选一个独立端口" $altPort $m.id $tp) -}}
{{- end -}}
{{- end -}}
{{- if $m.dtlsListen -}}
{{- $dp := include "rstun.dec" (include "rstun.addrPort" $m.dtlsListen) | int -}}
{{- if eq $altPort $dp -}}
{{- fail (printf "rfc5780.altPort=%d 与成员 %s 的 dtlsListen 端口 %d 冲突 —— 请选一个独立端口" $altPort $m.id $dp) -}}
{{- end -}}
{{- end -}}
{{- $mA := include "rstun.altPeer" (dict "value" $m.altPeer "what" (printf "成员 %s 的 altPeer" $m.id)) -}}
{{- if ne $mA "" -}}
{{- $cp := include "rstun.dec" (include "rstun.addrPort" $m.clusterAddr) | int -}}
{{- if eq $altPort $cp -}}
{{- fail (printf "rfc5780.altPort=%d 与参与者 %s 的 clusterAddr 端口 %d 冲突 —— 请选一个独立端口" $altPort $m.id $cp) -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- if $root.Values.service.enabled -}}
{{- $svcPort := include "rstun.dec" $root.Values.service.port | int -}}
{{- if eq $altPort $svcPort -}}
{{- fail (printf "rfc5780.altPort=%d 与 service.port=%d 冲突 —— Service 端口名/数值需要独立" $altPort $svcPort) -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- end -}}
