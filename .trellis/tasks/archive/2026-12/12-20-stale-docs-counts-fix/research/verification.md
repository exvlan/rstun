# 验证证据：修正 README 陈旧测试/供应链/依赖面数字与 issue 模板范围

日期：2026-12-20

## 事实来源与重测

### 1. 测试数（preflight run `50578561286`，`db5a35d` 树）

```text
running 340 tests
test result: ok. 340 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out

running 349 tests
test result: ok. 349 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
```

按测试名解析：lean 340 = `crc32` 3 + `protocol` 30 + `rfc5780` 12（7+5 federation）+
`auth` 19 + `limit` 27 + `ops` 33 + `turn` 69 + `cluster` 40 + `cluster_config_tests` 5 +
`tests`（服务测试）94 + `tests_interop` 8；full 349 = lean 基础上 `tests` 94→102（+8 TLS/DTLS）
与 `ops` 33→34（+1 证书用例）。

### 2. 供应链

- CI run `50578542565`（`db5a35d`）`cargo audit`：`warning: 3 allowed warnings found`
  （bincode 1.3.3 / pin-utils 0.1.1 / rustls-pemfile 2.2.0 三条 unmaintained）。
- `.cargo/audit.toml` 与 `deny.toml` 两处 ignore 均为 `RUSTSEC-2026-0387` 与
  `RUSTSEC-2026-0620`；README 表补第二条依据（x-only 不受影响、AVX-512 需 nightly、
  lean 不含、full 仅 `--turn-dtls-listen` 可达、修复版与 `x25519-dalek ^2` 不兼容）。
- 重复版本：从 CI run `50578542565` 的 deny 日志统计 `warning[duplicate]` 共 **17** 组；
  直接扫描 `Cargo.lock` 全量含 dev 为 **20** 组（多出 `getrandom`/`rand`/`rand_core`）。
- `.cargo/audit.toml` 的 lean 直接依赖注释由 9 改为 10（unix；Windows 9 个）。

### 3. 依赖面与体积（2026-12-20，Linux x86_64，Rust 1.95.0 / cargo 1.95.0）

```text
$ cargo tree -e normal --locked --offline | wc -l
87
$ cargo tree -e normal --locked --offline --format '{p}' | sed 's/^[│├└─ \t]*//' | sort -u | wc -l
65
$ cargo tree -e normal --all-features --locked --offline | wc -l
393
$ cargo tree -e normal --all-features --locked --offline --format '{p}' | sed 's/^[│├└─ \t]*//' | sort -u | wc -l
224
$ cargo tree -e normal --depth 1 --locked --offline | tail -n +2 | wc -l
10
$ cargo tree -e normal --all-features --depth 1 --locked --offline | tail -n +2 | wc -l
15
$ cargo metadata --format-version 1 --locked --offline → packages: 86
$ Cargo.lock 包数: 208；同名多版本组: 20
```

体积（`cargo build --release --locked --offline`，未 strip；以及按 Dockerfile 的
`CARGO_PROFILE_RELEASE_LTO=true CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
CARGO_PROFILE_RELEASE_STRIP=true` LTO+strip）：

```text
lean 未 strip: 4,656,232 bytes = 4.66 MB
full 未 strip: 9,129,096 bytes = 9.13 MB
lean LTO+strip: 2,874,192 bytes = 2.87 MB
full LTO+strip: 5,492,592 bytes = 5.49 MB
```

同步更新：README 依赖面表/说明、`Dockerfile` 顶部注释、`docs/book/src/docker.md`
镜像体积段落、`.github/workflows/release.yml` 发布说明两处未 strip 体积与镜像注释
（full−lean LTO+strip ≈ 2.6 MB）。

### 4. issue 模板

- `feature.yml` 移除「不做 TCP allocation（RFC 6062）」的过期声明，改为与 README /
  文档站一致（RFC 6062 出站+被动双向已支持，`--turn-tcp-relay` 默认关）；TURN 类型选项补
  RFC 6062。
- `bug.yml` 版本示例改为通用 `rstun <version>+<sha6>`，不再写死 `26.410.100`。
- 两个模板经 `yaml.safe_load` 解析通过；`deny.toml`/`.cargo/audit.toml` 经 `tomllib` 解析通过。

## 门禁（本地重跑）

```text
$ bash script/ci/check-docs.sh --no-build
check-docs: 扫描 23 个 markdown（含 contrib/README.md、含 script/lab/README.md）、2 个 help 片段、52 个 flag、20 个指标
✓ 文档与实现一致（help 片段 / 参数名 / 指标名 / 链接）

$ bash script/ci/check-workflows.sh
✓ check-workflows: 416 条断言全部通过（10 个 workflow / 78 个 uses / mdbook / setup-helm / toolchain 固定点）

$ bash script/ci/check-examples.sh
✓ check-examples: 279 条断言全部通过（contrib/k8s/*.yaml 4 个文件 + docker compose config）

$ bash script/ci/check-version-pins.sh
check-version-pins: 6 处钉死点全部 = 26.410.110

$ git diff --check
（exit 0）
```

旧值扫描：README/Dockerfile/`deny.toml`/`.cargo/audit.toml`/issue 模板/workflow 中不再有
`235 个`、`361`、`213`、`3.93/8.16/2.44/4.95/8.15`、`16 处/16 个`、`本仓 77`、
`65 → 201`、`~136 个`、`不做…RFC 6062`、`26.410.100+abc123` 命中（`docs/perf.md` 的
`.104` 历史测量快照按 PRD 不改）。

## 冷上下文复核（trellis-check，只读）

- 第一轮：**0 Blocking / 1 Should-fix / 2 Nit**。
  - Should-fix：README 解释 `cargo metadata` 口径有误——默认 feature 实测 86 包（含
    dev-dependencies 与全平台目标依赖，但**不含**未启用的 optional 依赖）；只有
    `--all-features` 才得 208 包（等于 Cargo.lock）。已按复核建议改写该段。
  - Nit 1：测试数 `94→102` 是净差（实际 `tests` 模块新增 10 个 TLS/DTLS/证书用例、少 2 个
    lean-only 拒绝用例；ops 33→34 新增 1 个证书用例），已写清。
  - Nit 2：「全量 `Cargo.lock` 含 dev 为 20 组」易误读为多出的 3 组来自 dev（实为
    `getrandom`/`rand`/`rand_core`，在 normal full 树中也有）；README 与 `deny.toml` 已改为
    「全量 `Cargo.lock` 统计为 20 组」。
- 复核独立核实的数字与原始证据：`cargo tree` 87/65、393/224、10/15（Windows 9/14）；
  `cargo metadata` 默认 86 / all-features 208；Cargo.lock 208 包、20 组同名多版本；
  `cargo deny` 0 errors / 17 warnings；`cargo audit` 3 条 unmaintained；测试 340/349 与
  模块 breakdown 逐项吻合；体积 4,656,232 / 9,129,096 / 2,874,192 / 5,492,592 字节；
  全部门禁与 YAML/TOML 解析通过；范围无越界。

## 远端 CI（提交 `3360e5a`）

- CI run `50579959947`（https://github.com/exvlan/rstun/actions/runs/50579959947）：success
  （含 `workflow pins`、`docs`、`contrib examples`、`helm chart`、`version pins`、`test` 矩阵、
  `packaging`、`deny` 等全部作业）。
- Docs run `50579959944`（https://github.com/exvlan/rstun/actions/runs/50579959944）：success
  （`docs/book/src/docker.md` 变更命中 `docs/book/**` 路径，重建并部署 Pages）。
- Schedule guard run `50579959945`：success。
