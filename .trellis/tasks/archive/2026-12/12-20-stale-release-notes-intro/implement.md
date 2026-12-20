# 执行计划：修正 Release 说明开场白并清理临时文件

1. 编辑 `.github/workflows/release.yml` 的 Render release notes 开场白：
   `独立 STUN/TURN 服务器 rstun（RFC 5389 Binding；RFC 5780 可选：单实例 --alt-listen 或集群 --alt-peer 联邦）`
   （避免再写「需 --alt-listen」）。
2. 复核其他同区文案/断言无同源旧说法（`grep` release.yml / scripts）。
3. 跑本地门禁：`check-workflows.sh`、`check-docs.sh --no-build`、`check-examples.sh`、
   `check-version-pins.sh`、`git diff --check`、PyYAML 解析 release.yml。
4. 冷复核（只读）后显式文件清单提交、推送，等 CI（和按 paths 触发的 Docs）全绿，写
   `research/verification.md` 后归档并推送归档提交，等归档 CI。
5. 清理临时文件（已确认非软链）：`rm -f /tmp/opencode/rstun-lean-lto
   /tmp/opencode/rstun-full-lto`，`rm -rf /tmp/opencode/rstun-turn`（仅真实目录、无尾斜杠），
   删后 `ls -ld` 确认不存在。
