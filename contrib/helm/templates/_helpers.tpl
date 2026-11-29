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
