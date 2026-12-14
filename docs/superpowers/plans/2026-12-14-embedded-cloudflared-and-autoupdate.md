# 内嵌 cloudflared 与更新提示 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use subagent-driven-development (recommended) or executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `cfp` 编译期内嵌 cloudflared、启动时提示新版本、`cfp update` 显式升级，并由 `v*` tag 自动发布带校验和的各平台版本。

**Architecture:** 内嵌逻辑放在 `cloudpipe` CLI crate：`build.rs` 按 `TARGET` 获取并校验固定版本的 cloudflared，gzip 后编入二进制；运行时解压到 `<config_dir>/bin` 并用 stamp 复用。更新检查在 CLI 启动时进行，只提示；`cfp update` 按用户要求下载、校验并替换自身。SDK 与 Node 保持原有下载路径。

**Tech Stack:** Rust 2021、tokio、reqwest、flate2、sha2、semver、self-replace、GitHub Actions。

**Spec:** `docs/superpowers/specs/2026-12-14-embedded-cloudflared-and-autoupdate-design.md`

## Global Constraints

- 固定 cloudflared 版本：`2025.11.1`（来自 `crates/cloudpipe-sdk/src/binary.rs`）。
- 版本统一为 `0.3.1`；tag 必须是 `v0.3.1`。
- 发布版 `cfp` 不得在运行时下载 cloudflared。
- 更新只提示，不自动替换；`CFP_NO_UPDATE=1` 可关闭检查。
- 所有网络请求必须设置 `User-Agent: cfp/<version>`。
- 不新增绕过摘要校验的构建/测试开关。
- 工作区 lint：`unsafe_code = deny`、`await_holding_lock = deny`、clippy `-D warnings`。

## Review Focus

- 断网且 `<config_dir>/bin` 不存在时首启：必须解压并成功 spawn，不得触网。
- 两个 `cfp` 同时首启：临时文件按 PID 隔离，`rename` 后双方都得到可执行文件。
- 用户 `PATH` 上已有自定义 cloudflared：必须优先，不能被内嵌版本覆盖。
- `CFP_CONFIG_DIR` 指向自定义目录：解压位置、stamp、配置文件必须一致。
- GitHub API 403/404/限流：静默跳过，不得误报新版本；`cfp update` 资产或校验和缺失时必须失败且不覆盖当前程序。

---

### Task 1: 统一版本到 0.3.1

**Files:**
- Modify: `crates/cloudpipe/Cargo.toml`
- Modify: `crates/cloudpipe-sdk/Cargo.toml`
- Modify: `crates/cloudpipe-node-core/Cargo.toml`
- Modify: `crates/cloudpipe-node/Cargo.toml`
- Modify: `crates/cloudpipe-node/package.json`
- Modify: `Cargo.toml`（workspace 的 `cloudpipe-sdk` 版本）
- Modify: `Cargo.lock`（由 cargo 生成）

**Interfaces:**
- Produces: 所有 crate 与 npm 包版本 `0.3.1`，供 Task 5 的 tag guard 使用。

- [ ] **Step 1: 修改版本号**

把上述 5 个 manifest 的 `version` 改为 `0.3.1`，并把根 `Cargo.toml` 中
`cloudpipe-sdk = { path = "crates/cloudpipe-sdk", version = "0.3.1" }`。

- [ ] **Step 2: 更新锁文件**

Run: `cargo check --workspace`
Expected: 成功，`Cargo.lock` 中 `cloudpipe-sdk` 为 0.3.1。

- [ ] **Step 3: 验证版本一致**

Run: `cargo metadata --no-deps --format-version 1 | python -c "import json,sys;d=json.load(sys.stdin);print(sorted((p['name'],p['version']) for p in d['packages']))"`
Expected: `cfp`、`cloudpipe-sdk`、`cloudpipe-node-core`、`cloudpipe-node` 均为 `0.3.1`。

- [ ] **Step 4: Commit**

```bash
git add Cargo.toml Cargo.lock crates/*/Cargo.toml crates/cloudpipe-node/package.json
git commit -m "chore: unify workspace versions at 0.3.1"
```

---

### Task 2: 构建期内嵌 cloudflared

**Files:**
- Create: `crates/cloudpipe/build.rs`
- Create: `crates/cloudpipe/src/cloudflared_meta.rs`
- Create: `scripts/fetch-cloudflared.sh`
- Modify: `crates/cloudpipe/Cargo.toml`（build-dependencies）
- Modify: `crates/cloudpipe/src/main.rs`（`#[cfg(test)] mod cloudflared_meta;`）
- Modify: `.gitignore`（`/vendor`）

**Interfaces:**
- Produces: 构建产物 `OUT_DIR/cloudflared.gz` 与 rustc env：
  `CFP_CLOUDFLARED_ASSET`、`CFP_CLOUDFLARED_VERSION`、`CFP_CLOUDFLARED_SHA256`、
  `CFP_CLOUDFLARED_EMBEDDED`（`"1"`/`"0"`）。
- Produces: `cloudflared_meta::{target_asset, parse_version, parse_digest}`。
- Consumes: `crates/cloudpipe-sdk/src/binary.rs` 中的版本与摘要表（解析，不复制）。

- [ ] **Step 1: 写失败测试**

在 `crates/cloudpipe/src/cloudflared_meta.rs` 写：

```rust
pub(crate) fn target_asset(triple: &str) -> Option<&'static str> { todo!() }
pub(crate) fn parse_version(source: &str) -> Option<&str> { todo!() }
pub(crate) fn parse_digest<'a>(source: &'a str, asset: &str) -> Option<&'a str> { todo!() }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_every_release_target() {
        assert_eq!(target_asset("x86_64-unknown-linux-musl"), Some("cloudflared-linux-amd64"));
        assert_eq!(target_asset("aarch64-unknown-linux-gnu"), Some("cloudflared-linux-arm64"));
        assert_eq!(target_asset("x86_64-apple-darwin"), Some("cloudflared-darwin-amd64.tgz"));
        assert_eq!(target_asset("aarch64-apple-darwin"), Some("cloudflared-darwin-arm64.tgz"));
        assert_eq!(target_asset("x86_64-pc-windows-msvc"), Some("cloudflared-windows-amd64.exe"));
        assert_eq!(target_asset("i686-pc-windows-msvc"), Some("cloudflared-windows-386.exe"));
        assert_eq!(target_asset("riscv64-unknown-linux-gnu"), None);
    }

    #[test]
    fn parses_the_pinned_metadata() {
        let source = include_str!("../../cloudpipe-sdk/src/binary.rs");
        assert_eq!(parse_version(source), Some("2025.11.1"));
        let digest = parse_digest(source, "cloudflared-linux-amd64").unwrap();
        assert_eq!(digest.len(), 64);
        assert!(digest.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(parse_digest(source, "cloudflared-nope"), None);
    }
}
```

在 `main.rs` 加 `#[cfg(test)] mod cloudflared_meta;`。

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test -p cfp cloudflared_meta`
Expected: FAIL（`todo!()` 或模块未声明）。

- [ ] **Step 3: 实现纯函数**

`target_asset` 用 `match triple` 覆盖：
`*-linux-gnu|musl`、`*-apple-darwin`、`*-windows-msvc|gnu`，按 arch 返回上表资产；
其余返回 `None`。

`parse_version` 查找行首 `pub const CLOUDFLARED_VERSION: &str = "`；
`parse_digest` 先定位 `"<asset>",` 行，再取其后的 64 位十六进制字符串行。

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test -p cfp cloudflared_meta`
Expected: PASS

- [ ] **Step 5: 写 build.rs**

`crates/cloudpipe/build.rs`：

```rust
include!("src/cloudflared_meta.rs");

fn main() {
    // 读取 TARGET；不支持的目标直接失败并列出支持的 triple。
    // 资产来源：CFP_CLOUDFLARED_BUNDLE -> vendor/cloudflared/<asset> -> 下载。
    // 下载候选：CFP_GITHUB_PROXY/<direct> 然后 direct。
    // 校验：sha2::Sha256 必须等于 binary.rs 中的摘要。
    // macOS .tgz：用 tar + flate2 解出名为 cloudflared 的条目。
    // gzip 压缩：flate2::write::GzEncoder，压缩级别 6（体积/构建时间平衡）。
    // 输出 OUT_DIR/cloudflared.gz，并 emit 四个 rustc-env。
    // 取不到且未设置 CFP_CLOUDFLARED_ALLOW_MISSING=1 时 panic!；
    // 设置时写空 gz 并 emit CFP_CLOUDFLARED_EMBEDDED=0。
    // 所有读取的 env 加 cargo:rerun-if-env-changed。
}
```

依赖加到 `[build-dependencies]`：`flate2`、`sha2`、`tar`、`ureq = { version = "2", default-features = false, features = ["tls"] }`。

- [ ] **Step 6: 写预取脚本并忽略 vendor**

`scripts/fetch-cloudflared.sh`：解析 `binary.rs` 的版本/资产/摘要（可复用现有
`gen-cloudflared-checksums.sh` 的 sed/awk 片段），支持无参数（当前平台）与
`--all`；下载到 `vendor/cloudflared/<asset>`，已存在且摘要匹配则跳过。
`.gitignore` 追加 `/vendor`。

- [ ] **Step 7: 构建并验证内嵌**

Run: `cargo build -p cfp`
Expected: 成功；`target/debug/build/cfp-*/out/cloudflared.gz` 大于 1MB。

Run: `target/debug/cfp --version`
Expected: 输出 `cfp 0.3.1`。

- [ ] **Step 8: Commit**

```bash
git add .gitignore scripts/fetch-cloudflared.sh crates/cloudpipe/build.rs crates/cloudpipe/src/cloudflared_meta.rs crates/cloudpipe/src/main.rs crates/cloudpipe/Cargo.toml Cargo.lock
git commit -m "feat(cfp): embed a verified cloudflared at build time"
```

---

### Task 3: 运行时解压与复用

**Files:**
- Create: `crates/cloudpipe/src/embedded.rs`
- Modify: `crates/cloudpipe/src/main.rs`
- Modify: `crates/cloudpipe/src/config.rs`（`ConfigStore::dir()`）
- Modify: `crates/cloudpipe-sdk/src/lib.rs`（导出 `find_in_path`）
- Modify: `crates/cloudpipe/Cargo.toml`（`flate2` 运行时依赖）

**Interfaces:**
- Consumes: Task 2 的 rustc env 与 `OUT_DIR/cloudflared.gz`。
- Produces: `embedded::ensure(config_dir: &Path) -> anyhow::Result<Option<PathBuf>>`（async）。
  `None` 表示无内嵌或用户 `PATH` 已有 cloudflared。
- Produces: `embedded::install(dir: &Path, payload: &[u8], meta: &EmbeddedMeta) -> anyhow::Result<PathBuf>`
  （测试可注入合成 payload）。
- Produces: `ConfigStore::dir(&self) -> &Path`。
- Produces: `cloudpipe_sdk::find_in_path() -> Option<PathBuf>`。

- [ ] **Step 1: 写失败测试**

`embedded.rs` 测试：

```rust
#[test]
fn extracts_and_reuses_without_touching_the_payload_again() {
    let tmp = tempfile::tempdir().unwrap();
    let payload = gzip(b"fake-cloudflared");
    let meta = EmbeddedMeta { asset: "a", version: "1", sha256: "00" };
    let first = install(tmp.path(), &payload, &meta).unwrap();
    assert_eq!(std::fs::read(&first).unwrap(), b"fake-cloudflared");
    // 第二次给空 payload：stamp 命中就必须直接复用，不再解压。
    let second = install(tmp.path(), b"", &meta).unwrap();
    assert_eq!(first, second);
}

#[test]
fn a_corrupt_payload_leaves_no_binary() {
    let tmp = tempfile::tempdir().unwrap();
    let meta = EmbeddedMeta { asset: "a", version: "1", sha256: "00" };
    assert!(install(tmp.path(), b"not gzip", &meta).is_err());
    assert!(!tmp.path().join("bin/cloudflared").exists());
}
```

辅助 `fn gzip(bytes: &[u8]) -> Vec<u8>` 用 `flate2::write::GzEncoder`。

- [ ] **Step 2: 运行确认失败**

Run: `cargo test -p cfp embedded`
Expected: FAIL（`install` 不存在）。

- [ ] **Step 3: 实现 embedded.rs**

- 常量：
  `EMBEDDED: bool = env!("CFP_CLOUDFLARED_EMBEDDED") == "1"`；
  `ASSET/VERSION/SHA256` 来自 `env!`；
  `PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/cloudflared.gz"))`。
- `ensure(config_dir) -> Result<Option<PathBuf>>`（async）：若 `!EMBEDDED` 或
  `cloudpipe_sdk::find_in_path().is_some()` 返回 `Ok(None)`；否则把 `install`
  放进 `tokio::task::spawn_blocking`，结果 `map(Some)`。
- `install(dir, payload, meta)`（同步，测试可直接调用）：
  1. `dir/bin` 创建；`desired = "{asset}\n{version}\n{sha256}\n"`。
  2. stamp 匹配且可执行 → 直接返回。
  3. `GzDecoder` 解压到 `cloudflared.part.<pid>`，`sync_all`，
     Unix `chmod 0755`，`rename` 到 `cloudflared`。
  4. stamp 写临时文件后 `rename`。
  5. 任一步失败清理临时文件。
- `#[cfg(unix)]` 权限设置，Windows 空实现。

- [ ] **Step 4: 接线**

- `ConfigStore::dir()` 返回 `&self.dir`。
- `main.rs` 的 `run_tunnel_command` 在 `ctx.zone()` 之后：
  `if let Some(path) = embedded::ensure(ctx.store.dir())? { builder = builder.cloudflared_path(path); }`。
- SDK `lib.rs`：`pub use binary::{find_in_path, ALL_ASSETS};`。

- [ ] **Step 5: 运行测试**

Run: `cargo test -p cfp embedded`
Expected: PASS

Run: `cargo build -p cfp && target/debug/cfp --version`
Expected: `cfp 0.3.1`

- [ ] **Step 6: Commit**

```bash
git add crates/cloudpipe/src/embedded.rs crates/cloudpipe/src/main.rs crates/cloudpipe/src/config.rs crates/cloudpipe/Cargo.toml crates/cloudpipe-sdk/src/lib.rs
git commit -m "feat(cfp): extract the embedded cloudflared on first use"
```

---

### Task 4: 更新检查与 `cfp update`

**Files:**
- Create: `crates/cloudpipe/src/update.rs`
- Modify: `crates/cloudpipe/src/main.rs`
- Modify: `crates/cloudpipe/src/cli.rs`
- Modify: `crates/cloudpipe/Cargo.toml`（`reqwest`、`semver`、`self-replace`、`sha2`）

**Interfaces:**
- Produces: `update::check_and_notify(cli: &Cli).await`，启动时调用。
- Produces: `update::run(check_only: bool) -> anyhow::Result<()>`。
- Produces: `Command::Update { check: bool }`。
- Produces 纯函数（测试用）：
  `parse_release(&str) -> Result<Release>`、
  `cfp_asset_for(platform, arch) -> Option<&'static str>`、
  `parse_sha256sums(&str) -> HashMap<String, String>`、
  `is_newer(latest: &str, current: &str) -> bool`。

- [ ] **Step 1: 写失败测试**

```rust
#[test]
fn release_json_yields_tag_and_assets() {
    let json = r#"{"tag_name":"v0.3.1","assets":[{"name":"cfp-linux-amd64"},{"name":"SHA256SUMS"}]}"#;
    let release = parse_release(json).unwrap();
    assert_eq!(release.tag, "v0.3.1");
    assert!(release.assets.contains(&"cfp-linux-amd64".to_string()));
}

#[test]
fn version_comparison_uses_semver() {
    assert!(is_newer("v0.3.1", "0.3.1"));
    assert!(!is_newer("v0.3.1", "0.3.1"));
    assert!(!is_newer("v0.2.9", "0.3.1"));
    assert!(!is_newer("not-a-version", "0.3.1"));
}

#[test]
fn checksums_are_parsed_by_file_name() {
    let text = "abc  cfp-linux-amd64\nDEF *cfp-windows-amd64.exe\n";
    let map = parse_sha256sums(text);
    assert_eq!(map["cfp-linux-amd64"], "abc");
    assert_eq!(map["cfp-windows-amd64.exe"], "def");
}

#[test]
fn every_supported_target_has_an_update_asset() {
    for (os, arch, asset) in [
        ("linux", "x86_64", "cfp-linux-amd64"),
        ("linux", "aarch64", "cfp-linux-arm64"),
        ("macos", "x86_64", "cfp-darwin-amd64"),
        ("macos", "aarch64", "cfp-darwin-arm64"),
        ("windows", "x86_64", "cfp-windows-amd64.exe"),
    ] {
        assert_eq!(cfp_asset_for(os, arch), Some(asset));
    }
    assert_eq!(cfp_asset_for("linux", "riscv64"), None);
}
```

- [ ] **Step 2: 运行确认失败**

Run: `cargo test -p cfp update`
Expected: FAIL（模块不存在）。

- [ ] **Step 3: 实现纯函数与 CLI 参数**

`cli.rs` 增加：

```rust
Update {
    /// Only print the latest and current version.
    #[arg(long)]
    check: bool,
},
```

`update.rs` 实现上述纯函数；`is_newer` 用 `semver::Version` 解析，失败返回 false。

- [ ] **Step 4: 实现启动提示**

`main::run` 开头（`Ctx::load` 前）先取出 `cfp update`，再检查更新：

```rust
let mut cli = cli;
if let Some(Command::Update { check }) = cli.command.take() {
    return update::run(check).await;
}
update::check_and_notify().await;
```

`check_and_notify()`：

- `cfg!(debug_assertions)` 或 `CFP_NO_UPDATE` 非空 → 返回。
- 2 秒超时客户端，显式 `User-Agent: cfp/{CARGO_PKG_VERSION}`。
- GET `https://api.github.com/repos/xinggaoya/cloudpipe/releases/latest`。
- 非 2xx、解析失败、无更新 → 静默返回（`tracing::debug!`）。
- 有更新：`eprintln!("A newer cfp is available: {tag} (current v{version}). Run `cfp update` to install it.")`。

- [ ] **Step 5: 实现 `cfp update`**

`run(check_only)`：

1. 获取 latest release；404 → `ui::note("No published cfp release found.")` 并返回。
2. `--check`：打印最新/当前版本，返回。
3. 选择当前平台资产；缺失 → 报错并列出该 Release 的资产名。
4. 下载 `SHA256SUMS` 与资产（先镜像、后直连），300 秒超时，`User-Agent`。
5. 摘要不匹配 → `bail!`，不写任何文件。
6. 写临时文件（Unix `0755`），`self_replace::self_replace(&temp)?`；
   打印 `Updated to {tag}. Restart cfp to use the new version.`。
7. 清理临时文件（失败忽略）。

- [ ] **Step 6: 运行测试与帮助检查**

Run: `cargo test -p cfp update`
Expected: PASS

Run: `cargo run -p cfp -- update --help`
Expected: 显示 `--check`，且不触发启动更新检查。

- [ ] **Step 7: Commit**

```bash
git add crates/cloudpipe/src/update.rs crates/cloudpipe/src/main.rs crates/cloudpipe/src/cli.rs crates/cloudpipe/Cargo.toml Cargo.lock
git commit -m "feat(cfp): notify about new releases and add an explicit update command"
```

---

### Task 5: GitHub 发布流水线

**Files:**
- Modify: `.github/workflows/release.yml`
- Modify: `.github/workflows/npm.yml`
- Modify: `.github/workflows/ci.yml`

**Interfaces:**
- Consumes: Task 1 的 0.3.1 版本；Task 2 的构建期下载与 `vendor/cloudflared` 缓存。
- Produces: tag Release 资产 `cfp-*` + `SHA256SUMS`，供 Task 4 的 `cfp update` 使用。

- [ ] **Step 1: 加版本 guard**

`release.yml` 新增 job `guard`（ubuntu-latest）：

```yaml
  guard:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
      - name: Tag matches cfp version
        if: startsWith(github.ref, 'refs/tags/v')
        shell: bash
        run: |
          set -euo pipefail
          tag="${GITHUB_REF_NAME#v}"
          ver=$(cargo metadata --no-deps --format-version 1 | jq -r '.packages[] | select(.name=="cfp") | .version')
          test "$tag" = "$ver" || { echo "::error::tag v$tag does not match cfp $ver"; exit 1; }
```

`build` 增加 `needs: guard`；`workflow_dispatch` 时 guard 的检查步骤跳过，
构建照常进行。

- [ ] **Step 2: 缓存 cloudflared 并生成校验和**

`build` job 在 checkout 后加：

```yaml
- uses: actions/cache@v4
  with:
    path: vendor/cloudflared
    key: cloudflared-${{ hashFiles('crates/cloudpipe-sdk/src/binary.rs') }}
```

`release` job 在下载 artifacts 后加：

```yaml
- name: Generate SHA256SUMS
  shell: bash
  run: |
    cd dist
    sha256sum cfp-* > SHA256SUMS
    cat SHA256SUMS
```

`softprops/action-gh-release` 的 `files` 保持 `dist/*`。

- [ ] **Step 3: npm 发布加版本 guard**

`npm.yml` 新增 job 并让 `publish` 依赖它的 output：

```yaml
  version-check:
    runs-on: ubuntu-latest
    outputs:
      publish: ${{ steps.check.outputs.publish }}
    steps:
      - uses: actions/checkout@v4
      - id: check
        shell: bash
        run: |
          set -euo pipefail
          if [[ "$GITHUB_REF" != refs/tags/v* ]]; then
            echo "publish=true" >> "$GITHUB_OUTPUT"
            exit 0
          fi
          tag="${GITHUB_REF_NAME#v}"
          ver=$(node -p "require('./package.json').version")
          if [ "$tag" = "$ver" ]; then
            echo "publish=true" >> "$GITHUB_OUTPUT"
          else
            echo "publish=false" >> "$GITHUB_OUTPUT"
            echo "::notice::tag v$tag does not match @xinggao/cloudpipe $ver; skipping npm publish"
          fi
```

`publish` 改为 `needs: [version-check, build, smoke]`，并在原 `if` 前加
`needs.version-check.outputs.publish == 'true' && `。

- [ ] **Step 4: CI 覆盖**

`ci.yml` 的 `test` job 加 cloudflared 缓存，并新增：

```yaml
- uses: actions/cache@v4
  with:
    path: vendor/cloudflared
    key: cloudflared-${{ hashFiles('crates/cloudpipe-sdk/src/binary.rs') }}
```

```yaml
- name: CLI help still works
  shell: bash
  run: |
    cargo run -p cfp -- --version
    cargo run -p cfp -- update --help
```

- [ ] **Step 5: 静态校验 YAML**

Run: `python -c "import yaml" 2>/dev/null && python -c "import yaml,glob; [yaml.safe_load(open(p)) for p in glob.glob('.github/workflows/*.yml')]" || echo "pyyaml unavailable"`
Expected: 无解析错误；若环境没有 PyYAML，人工复核缩进与表达式。

- [ ] **Step 6: Commit**

```bash
git add .github/workflows/release.yml .github/workflows/npm.yml .github/workflows/ci.yml
git commit -m "ci: publish per-platform binaries with checksums on tag"
```

---

### Task 6: 文档

**Files:**
- Modify: `README.md`
- Modify: `crates/cloudpipe-sdk/README.md`
- Modify: `crates/cloudpipe-node/README.md`

- [ ] **Step 1: 更新 README**

替换 “cloudflared 首次运行下载” 为：编译期内嵌、首启解压到
`~/.cfp/bin`、无运行时下载、体积约 +15–20MB；新增启动提示与
`cfp update [--check]`；环境变量表加 `CFP_NO_UPDATE`；
“How it works” 流程图改为 “Ensure embedded cloudflared (extract once)”。

- [ ] **Step 2: 更新 SDK / Node README**

SDK README 说明 SDK 本身仍会下载（未内嵌）；Node README 明确
prebuilt addon 仍按需下载，并说明原因（npm 包体积）。

- [ ] **Step 3: 拼写与链接检查**

Run: `grep -n "downloaded on first use\|auto-download" README.md crates/cloudpipe-sdk/README.md crates/cloudpipe-node/README.md`
Expected: 只保留 Node/SDK 的准确描述，不残留 `cfp` 的下载说法。

- [ ] **Step 4: Commit**

```bash
git add README.md crates/cloudpipe-sdk/README.md crates/cloudpipe-node/README.md
git commit -m "docs: describe the embedded cloudflared and update flow"
```

---

### Task 7: 全量验证

- [ ] **Step 1: 格式化**

Run: `cargo fmt --all -- --check`
Expected: PASS（如失败先 `cargo fmt --all`）。

- [ ] **Step 2: Clippy**

Run: `cargo clippy --workspace --all-targets -- -D warnings`
Expected: PASS

- [ ] **Step 3: 测试**

Run: `cargo test --workspace --all-targets`
Expected: PASS

- [ ] **Step 4: 构建发布版并检查体积**

Run: `cargo build -p cfp --release`
Expected: 成功；Windows 产物约 20–30MB，`target/release/cfp --version` 输出 `cfp 0.3.1`。

- [ ] **Step 5: 手工验证内嵌字节**

Run（Git Bash）：

```bash
tmp=$(mktemp -d)
# 直接复用单元测试的合成 payload 路径，验证解压/复用。
cargo test -p cfp embedded
```

另用 `CFP_CONFIG_DIR="$tmp"` 跑一次需要隧道的命令不可行（需要 token），
因此首启解压由 `embedded` 单测覆盖；发布前再用真实账号执行一次
`cfp 8080`，确认 `<tmp>/bin/cloudflared` 生成且无网络下载。

- [ ] **Step 6: 提交修复（如有）**

```bash
git add -A
git commit -m "test: verify the embedded cloudflared and update flow"
```

若前五步无需修改，本任务不产生空提交。

---

## 发布步骤（人工）

1. 确认 `cfp` 版本为 `0.3.1`。
2. `git tag v0.3.1 && git push origin v0.3.1`。
3. Actions 产出 5 个 `cfp-*` 与 `SHA256SUMS`。
4. 旧版本 `cfp` 启动时显示升级提示；`cfp update` 校验后替换。
