# 第七轮：修正 README 陈旧测试/供应链/依赖面数字与 issue 模板范围

## Goal

把与当前树/当前门禁输出不一致的用户可见文档、配置注释与 issue 模板同步到真实事实，
避免发布前用户按过期数字/范围判断项目能力。

## Requirements

- **README 测试数**（实测 preflight run 50578561286：`cargo test --no-default-features` 340、
  `--all-features` 349；原写 235/235）：
  - 更新两行命令注释为 340 / 349，并更新按模块分布注释（以实际测试名统计为准，含
    cluster/turn 等新模块，不再沿用旧 breakdown）。
- **README 供应链**：
  - 原句「唯一一条漏洞公告」改为两条（`.cargo/audit.toml` 当前 ignore
    `RUSTSEC-2026-0387` 与 `RUSTSEC-2026-0620`），表格补 `RUSTSEC-2026-0620`
    （curve25519-dalek 4.1.3，AVX-512 后端缺陷；公告 x-only 不受影响、需 nightly+AVX-512、
    lean 不含、full 仅 `--turn-dtls-listen` 可达、上游修复版与 `x25519-dalek ^2` 不兼容）。
  - 重复版本说明由 16 处更新为当前事实：`cargo deny` 报 17 组重复警告，全量 `Cargo.lock`
    含 dev 共 20 组（举例 `digest` 0.10/0.11、`sha2` 0.10/0.11、`x509-parser` 0.16/0.18、
    `windows-sys` 0.52/0.61）；同步更新 `deny.toml` 的同一注释。
  - `.cargo/audit.toml` 豁免前提注释里「lean 只有 9 个直接依赖」改为 unix 10（Windows 9）。
- **README 依赖面/体积**（当前树实测 2026-12-20 linux x86_64 / Rust 1.95）：
  - 依赖树行数 90/361 → **87/393**；唯一 crate 数 66/213 → **65/224**；
  - release 未 strip 3.93/8.16 MB → **4.66/9.13 MB**；
  - Docker LTO+strip 2.44/4.95 MB → **2.87/5.49 MB**（按 Dockerfile 的
    `CARGO_PROFILE_RELEASE_{LTO,CODEGEN_UNITS,STRIP}` 实测）；
  - `cargo metadata` 包数 77 → **86**；full 比 lean 多行 271（361−90）→ **306（393−87）**；
  - 传递 crate 65→201 / ~136 → **65→224 / ~159**。
  - 表头日期更新为 2026-12-20（Linux x86_64, Rust 1.95）。
  - 同步 `Dockerfile` 顶部体积注释与 `.github/workflows/release.yml` 发布说明中的
    lean/full 未 strip 体积（4.66/9.13 MB）。
- **issue 模板**：
  - `.github/ISSUE_TEMPLATE/feature.yml` 范围声明移除「不做 RFC 6062 TCP allocation」，
    改为与 README/文档站一致（RFC 6062 已支持出站与被动双向，`--turn-tcp-relay` 默认关；
    不做 ACME/OCSP、租户/数据库/配置文件），TURN 类型选项补 RFC 6062；
  - `.github/ISSUE_TEMPLATE/bug.yml` 的版本示例从固定 `26.410.100` 改为通用
    `rstun <version>+<sha6>`，避免继续过期。

## Out of Scope

- 不改 `src/**`、`contrib/helm/**`、`Cargo.toml`/`Cargo.lock`、版本钉死点、`docs.yml`。
- 不改 `docs/perf.md` 的 `.104` 历史测量快照（明确标注的被测版本与日期）。
- 不改任何 workflow 运行逻辑（`release.yml` 仅改发布说明两处数字文本）。

## Acceptance Criteria

- [ ] README 中 grep 不到 235/361/213/201/77/3.93/8.16/2.44/4.95/16 处 等同位置旧值；
      新值与本地实测/CI 日志一致。
- [ ] README 供应链表含两个 ignore 公告与三个 unmaintained 警告；`deny.toml` /
      `.cargo/audit.toml` 注释与 README 一致。
- [ ] `feature.yml` 不再说「不做 RFC 6062」；`bug.yml` 不含易过期的固定版本示例。
- [ ] `bash script/ci/check-docs.sh --no-build`、`check-workflows.sh`（416 断言）、
      `check-examples.sh`、`check-version-pins.sh`、`bash -n`/YAML 解析相关项目、`git diff --check`
      全绿；提交推送后 CI/Docs/归档 CI 全绿。
