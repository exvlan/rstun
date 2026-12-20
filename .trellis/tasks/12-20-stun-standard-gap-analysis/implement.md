# 执行计划：标准 STUN server 缺口盘点

1. **收集现状证据**
   - 读 README 范围声明与依赖面、`docs/book/src/protocol.md`、`auth.md`、`nat-discovery.md`、
     `rate-limit.md`、`docs/interop-matrix.md`、`script/lab/README.md`。
   - 在 `src/**` 与 tests 中定位 STUN Binding、属性解析、认证、FINGERPRINT、RFC 5780、
     错误码、TCP 行为、限速/反射防护的实现与测试。
2. **采集外部基准**
   - RFC 5389 / RFC 8489（STUN）条款与属性/认证/错误码要求；可用 RFC Editor 文本核对。
   - RFC 5780（NAT behavior discovery）要求与安全考量。
   - coturn 官方文档 STUN 相关配置/行为（记录版本/来源）。
3. **逐项对照**
   - 按基准分层生成对照表：已支持 / 部分支持 / 未实现（刻意不做）/ 真实缺口 / 待验证；
     每项附仓库证据（file:line / 测试名 / 命令）与外部依据（RFC 章节 / coturn 文档）。
   - 重点关注：RFC 8489 新认证属性与 nonce 安全特性、RFC 5389 属性/错误码遗漏、RFC 5780
     四地址/攻击面限制、coturn 的 STUN 监听/认证/安全/运维配置与小规模定位的取舍。
4. **写研究文档与摘要**
   - 写入本任务 `research/stun-standard-gap-analysis.md`；
   - 给出 Top 缺口、建议优先级、哪些明确不建议做、后续实现任务候选。
5. **验收与归档**
   - 冷复核（证据/范围/是否越过只读）；确认 `git status` 只含任务目录；
   - 提交规划/研究/归档（显式文件清单），必要时等待 CI；归档任务。
