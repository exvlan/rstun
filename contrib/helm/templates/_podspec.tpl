{{- /*
一处定义、两处使用：单实例 Deployment 与 cluster.deployments 的每个成员。
参数：dict "root" $ "member" (dict | nil)。
member 非空时可覆盖 listen / tlsListen / dtlsListen / relayPorts / tcpRelayPorts / node / extraArgs；
member 为空时走 .Values.* 的单实例形态（与 M1 行为逐字一致）。
*/ -}}
{{- define "rstun.podSpec" -}}
{{- $root := .root -}}
{{- $m := .member -}}
{{- $fedEnabled := and $root.Values.rfc5780.enabled $root.Values.rfc5780.federation.enabled -}}
{{- $memberAltPeer := "" -}}
{{- if $m -}}
{{- $memberAltPeer = include "rstun.altPeer" (dict "value" $m.altPeer "what" (printf "成员 %s 的 altPeer" $m.id)) -}}
{{- end -}}
{{- $federationAltPeer := "" -}}
{{- if not $m -}}
{{- $federationAltPeer = include "rstun.altPeer" (dict "value" $root.Values.rfc5780.federation.altPeer "what" "rfc5780.federation.altPeer") -}}
{{- end -}}
{{- with $root.Values.imagePullSecrets }}
imagePullSecrets:
  {{- toYaml . | nindent 2 }}
{{- end }}
{{- if $root.Values.hostNetwork }}
hostNetwork: true
dnsPolicy: {{ $root.Values.dnsPolicy }}
{{- end }}
terminationGracePeriodSeconds: {{ $root.Values.terminationGracePeriodSeconds }}
securityContext:
  {{- toYaml $root.Values.podSecurityContext | nindent 2 }}
containers:
  - name: rstun
    image: "{{ $root.Values.image.repository }}:{{ $root.Values.image.tag }}"
    imagePullPolicy: {{ $root.Values.image.pullPolicy }}
    args:
      - server
      {{- if $m }}
      - --listen={{ $m.listen }}
      {{- if $m.tlsListen }}
      - --turn-tls-listen={{ $m.tlsListen }}
      {{- end }}
      {{- if $m.dtlsListen }}
      - --turn-dtls-listen={{ $m.dtlsListen }}
      {{- end }}
      {{- else }}
      {{- range $root.Values.listen.addresses }}
      - --listen={{ . }}
      {{- end }}
      {{- range $root.Values.listen.v6 }}
      - --listen-v6={{ . }}
      {{- end }}
      {{- end }}
      {{- if $root.Values.listen.tcp }}
      - --tcp
      {{- end }}
      {{- if $fedEnabled }}
      {{- if $m }}
      {{- if $memberAltPeer }}
      - --alt-peer={{ $memberAltPeer }}
      - --alt-port={{ include "rstun.federationAltPort" (dict "value" $root.Values.rfc5780.altPort "what" "rfc5780.altPort") }}
      {{- end }}
      {{- else }}
      - --alt-peer={{ $federationAltPeer }}
      - --alt-port={{ include "rstun.federationAltPort" (dict "value" $root.Values.rfc5780.altPort "what" "rfc5780.altPort") }}
      {{- end }}
      {{- else if $root.Values.rfc5780.enabled }}
      {{- if not $root.Values.rfc5780.altListen }}
      {{- fail "rfc5780.enabled=true 需要 rfc5780.altListen（第二个公网 IP）" }}
      {{- end }}
      - --alt-listen={{ $root.Values.rfc5780.altListen }}
      {{- if $root.Values.rfc5780.altPort }}
      - --alt-port={{ $root.Values.rfc5780.altPort }}
      {{- end }}
      {{- end }}
      {{- if $root.Values.health.enabled }}
      - --health-listen={{ $root.Values.health.listen }}
      {{- end }}
      - --drain-timeout={{ $root.Values.drainTimeoutSeconds }}
      {{- if $root.Values.abuse.rateLimit }}
      - --rate-limit={{ $root.Values.abuse.rateLimit }}
      {{- end }}
      {{- if $root.Values.abuse.rateLimitPort }}
      - --rate-limit-port={{ $root.Values.abuse.rateLimitPort }}
      {{- end }}
      {{- if $root.Values.abuse.globalRate }}
      - --global-rate={{ $root.Values.abuse.globalRate }}
      {{- end }}
      {{- if $root.Values.abuse.maxInflight }}
      - --max-inflight={{ $root.Values.abuse.maxInflight }}
      {{- end }}
      {{- if $root.Values.abuse.reflectRatio }}
      - --reflect-ratio={{ $root.Values.abuse.reflectRatio }}
      {{- end }}
      {{- range $root.Values.abuse.allow }}
      - --allow={{ . }}
      {{- end }}
      {{- range $root.Values.abuse.deny }}
      - --deny={{ . }}
      {{- end }}
      {{- if $m }}
      {{- if $m.relayPorts }}
      - --relay-ports={{ $m.relayPorts }}
      {{- end }}
      {{- range $root.Values.extraArgs }}
      - {{ . }}
      {{- end }}
      {{- range $m.extraArgs }}
      - {{ . }}
      {{- end }}
      {{- if $m.tcpRelayPorts }}
      - --tcp-relay-ports={{ $m.tcpRelayPorts }}
      {{- end }}
      - --cluster-listen={{ $m.clusterAddr }}
      {{- range $root.Values.cluster.deployments }}
      - --cluster-peer={{ .id }}@{{ .clusterAddr }}
      {{- end }}
      - --cluster-instance-id={{ $m.id }}
      {{- else }}
      {{- range $root.Values.extraArgs }}
      - {{ . }}
      {{- end }}
      {{- if $root.Values.cluster.enabled }}
      {{- $clusterListen := include "rstun.clusterMemberAddr" (dict "id" $root.Values.cluster.instanceId "members" $root.Values.cluster.members) }}
      - --cluster-listen={{ $clusterListen }}
      {{- range $root.Values.cluster.members }}
      - --cluster-peer={{ . }}
      {{- end }}
      {{- if $root.Values.cluster.instanceId }}
      - --cluster-instance-id={{ $root.Values.cluster.instanceId }}
      {{- end }}
      {{- if $root.Values.cluster.tcpRelayPorts }}
      - --tcp-relay-ports={{ $root.Values.cluster.tcpRelayPorts }}
      {{- end }}
      {{- end }}
      {{- end }}
    ports:
      {{- if $m }}
      {{- $port := splitList ":" $m.listen | last }}
      - name: stun-udp
        containerPort: {{ include "rstun.dec" $port }}
        protocol: UDP
      {{- if $root.Values.listen.tcp }}
      - name: stun-tcp
        containerPort: {{ include "rstun.dec" $port }}
        protocol: TCP
      {{- end }}
      {{- if $m.tlsListen }}
      - name: turn-tls
        containerPort: {{ include "rstun.dec" (splitList ":" $m.tlsListen | last) }}
        protocol: TCP
      {{- end }}
      {{- if $m.dtlsListen }}
      - name: turn-dtls
        containerPort: {{ include "rstun.dec" (splitList ":" $m.dtlsListen | last) }}
        protocol: UDP
      {{- end }}
      {{- else }}
      {{- range $index, $address := $root.Values.listen.addresses }}
      {{- $port := 3478 }}
      {{- if contains ":" $address }}
      {{- $port = (splitList ":" $address | last) }}
      {{- end }}
      - name: {{ if eq $index 0 }}stun-udp{{ else }}stun-udp-{{ $index }}{{ end }}
        containerPort: {{ include "rstun.dec" $port }}
        protocol: UDP
      {{- if $root.Values.listen.tcp }}
      - name: {{ if eq $index 0 }}stun-tcp{{ else }}stun-tcp-{{ $index }}{{ end }}
        containerPort: {{ include "rstun.dec" $port }}
        protocol: TCP
      {{- end }}
      {{- end }}
      {{- end }}
      {{- if and $root.Values.rfc5780.enabled $root.Values.rfc5780.altPort (or (not $m) (and $root.Values.rfc5780.federation.enabled $memberAltPeer)) }}
      - name: stun-alt-udp
        containerPort: {{ include "rstun.dec" $root.Values.rfc5780.altPort }}
        protocol: UDP
      {{- end }}
      {{- if $root.Values.health.enabled }}
      - name: http-ops
        containerPort: {{ include "rstun.dec" (splitList ":" $root.Values.health.listen | last) }}
        protocol: TCP
      {{- end }}
    {{- $clustered := or $m $root.Values.cluster.enabled }}
    {{- $plainSecret := $root.Values.cluster.secret }}
    {{- $existingSecret := $root.Values.cluster.existingSecret }}
    {{- if $clustered }}
    {{- if and $plainSecret $existingSecret }}
    {{- fail "cluster.secret 与 cluster.existingSecret 互斥：只能二选一（同名的 env 会覆盖 envFrom，混用会让 Secret 永远不生效）" }}
    {{- end }}
    {{- if not (or $plainSecret $existingSecret) }}
    {{- fail "集群模式需要 cluster.existingSecret（推荐：valueFrom 注入 RSTUN_CLUSTER_SECRET）或 cluster.secret（明文便捷路径，仅本地/测试）—— chart 对所有集群模式强制 secret（比二进制更严）" }}
    {{- end }}
    {{- end }}
    {{- $clusterEnv := and $clustered (or $plainSecret $existingSecret) }}
    {{- if or $root.Values.env $clusterEnv }}
    env:
      {{- range $name, $value := $root.Values.env }}
      - name: {{ $name }}
        value: {{ $value | quote }}
      {{- end }}
      {{- if $clusterEnv }}
      - name: RSTUN_CLUSTER_SECRET
        {{- if $existingSecret }}
        valueFrom:
          secretKeyRef:
            name: {{ $existingSecret | quote }}
            key: {{ $root.Values.cluster.existingSecretKey | default "RSTUN_CLUSTER_SECRET" | quote }}
        {{- else }}
        value: {{ $plainSecret | quote }}
        {{- end }}
      {{- end }}
    {{- end }}
    {{- with $root.Values.envFrom }}
    envFrom:
      {{- toYaml . | nindent 6 }}
    {{- end }}
    {{- if $root.Values.health.enabled }}
    readinessProbe:
      httpGet:
        path: {{ $root.Values.health.path }}
        port: http-ops
      initialDelaySeconds: 2
      periodSeconds: 5
      timeoutSeconds: 2
      failureThreshold: 3
    livenessProbe:
      httpGet:
        path: {{ $root.Values.health.path }}
        port: http-ops
      initialDelaySeconds: 10
      periodSeconds: 20
      timeoutSeconds: 2
      failureThreshold: 6
    {{- end }}
    resources:
      {{- toYaml $root.Values.resources | nindent 6 }}
    securityContext:
      {{- toYaml $root.Values.securityContext | nindent 6 }}
{{- $nodeSelector := dict }}
{{- with $root.Values.nodeSelector }}
{{- $nodeSelector = merge (deepCopy .) $nodeSelector }}
{{- end }}
{{- if $m }}
{{- with $m.node }}
{{- $_ := set $nodeSelector "kubernetes.io/hostname" . }}
{{- end }}
{{- end }}
{{- with $nodeSelector }}
nodeSelector:
  {{- toYaml . | nindent 2 }}
{{- end }}
{{- with $root.Values.affinity }}
affinity:
  {{- toYaml . | nindent 2 }}
{{- end }}
{{- with $root.Values.tolerations }}
tolerations:
  {{- toYaml . | nindent 2 }}
{{- end }}
{{- end }}
