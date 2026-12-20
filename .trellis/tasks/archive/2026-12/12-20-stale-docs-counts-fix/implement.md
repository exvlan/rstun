# 执行计划：同步陈旧文档数字与 issue 模板范围

1. `README.md`：
   - 测试段 340/349 与模块分布；
   - 供应链段两条公告 + `RUSTSEC-2026-0620` 表格行 + 重复版本 17/20；
   - 依赖面表格与说明：87/393、65/224、4.66/9.13、2.87/5.49、metadata 86、+306 行、159 传递。
2. `Dockerfile` 顶部体积注释（5.49 / 2.87 / 9.13 MB）。
3. `.github/workflows/release.yml` 发布说明中 lean/full 未 strip 体积（4.66 / 9.13 MB）。
4. `deny.toml` 重复版本注释（17 组 / lock 20 组）与 `.cargo/audit.toml` 直接依赖注释（10/9）。
5. `.github/ISSUE_TEMPLATE/feature.yml` 范围声明与 TURN 类型；`bug.yml` 版本示例通用化。
6. 验证：grep 旧值清零、`cargo tree`/Cargo.lock/metadata 重新核对数字、
   `bash script/ci/check-docs.sh --no-build`、`check-workflows.sh`、`check-examples.sh`、
   `check-version-pins.sh`、PyYAML 解析改动 workflow、`git diff --check`；提交/推送/归档并等 CI。
