# 内嵌 cloudflared 与自动检测更新设计

日期：2026-12-14
状态：待批准

## 目标

1. `cfp` 不再在首次运行时下载 `cloudflared`，单个可执行文件即可离线使用。
2. 每次启动检查是否有新版本，**只提示**，不自动替换。
3. 打 `v*` tag 时由 GitHub Actions 自动构建并发布各平台版本，发布物带校验和。
4. `cfp update` 作为用户显式触发的升级入口。

## 非目标

- 不用 Rust 重新实现 Cloudflare 隧道协议。
- 不做后台静默升级、不做启动时自动替换、不自动重启。
- 不改变 Node 绑定的运行时下载行为。
- 不做代码签名 / 签名校验（本轮只做 SHA-256 完整性校验）。

## 可行性结论

`cloudflared` 是 Cloudflare 边缘的官方客户端，使用私有 QUIC 注册协议，
仓库规模十几万行 Go，Rust 生态没有可复用的实现。自行实现等于重写
`cloudflared`，风险和工期都不可接受，因此采用**内嵌官方二进制**。

## 范围与架构决策

| 产物 | cloudflared 来源 | 说明 |
|---|---|---|
| `cfp` CLI | 编译期内嵌 | 单文件、离线可用，不保留运行时下载 |
| Rust SDK | 保持不变 | 库的体积由使用方决定 |
| Node 绑定 | 保持运行时下载 | 5 个平台各内嵌约 18MB 会让 npm 包接近 100MB 实际上限 |

内嵌逻辑放在 **`cloudpipe`（CLI）crate**，不放进 SDK：

- 避免 cargo feature 统一后把 `.node` 产物也撑大；
- 避免 SDK 的构建脚本引入网络依赖；
- `cfp` 通过已有的 `TunnelBuilder::binary_path(...)` 把解压后的路径交给 SDK。

## 方案

### 1. 构建期获取并嵌入（`crates/cloudpipe/build.rs`）

1. 由 `TARGET` 三元组映射到上游资产名（linux/darwin/windows × amd64/arm64/arm/386）。
2. 资产来源优先级：
   - `CFP_CLOUDFLARED_BUNDLE` 指定的本地文件；
   - `vendor/cloudflared/<asset>` 本地缓存（`/vendor` 加入 `.gitignore`，
     由 `scripts/fetch-cloudflared.sh` 预热，CI 用 `actions/cache` 缓存）；
   - 从固定版本 URL 下载，`CFP_GITHUB_PROXY` 镜像优先、GitHub 兜底。
3. 版本、资产名、SHA-256 仍以 `crates/cloudpipe-sdk/src/binary.rs` 为唯一来源；
   `build.rs` 和现有 `scripts/gen-cloudflared-checksums.sh` 一样解析该文件，
   不新增 lock 文件，也不改变 SDK 的公开常量与 semver。
4. 原始资产的 SHA-256 必须匹配固定摘要；macOS 的 `.tgz` 先解出 `cloudflared`。
5. gzip 压缩后写入 `OUT_DIR/cloudflared.gz`，同时写入
   `OUT_DIR/cloudflared.meta`（版本、资产名、摘要）；
   `include_bytes!` 编进 `cfp`。
6. 获取失败默认**构建失败**，错误信息给出三条解决路径：
   设置 `CFP_CLOUDFLARED_BUNDLE`、预热 `vendor/cloudflared`、设置镜像。
   只有显式设置 `CFP_CLOUDFLARED_ALLOW_MISSING=1` 才允许产出无内嵌构建，
   此时回退到 SDK 原有下载逻辑；发布流水线不设置该变量。

### 2. 运行期解压（`crates/cloudpipe/src/embedded.rs`）

`cfp` 启动隧道前调用：

1. 若 `PATH` 上已有 `cloudflared` → 不干预，继续走 SDK 的 PATH 查找。
2. 否则检查内容寻址路径 `<config_dir>/bin/cloudflared-<摘要前缀>` 与标记文件
   `<config_dir>/bin/cloudflared.stamp`；标记内容匹配当前资产名 + 版本 + 摘要时直接复用。
   内容寻址避免升级时覆盖 Windows 上仍在运行的旧 `cloudflared.exe`。
3. 不匹配则在 `spawn_blocking` 中解压到带 PID 的临时文件，`chmod 0755`、
   `sync_all`、原子 `rename`，最后写标记文件。
4. 不尝试网络下载；失败直接报错。
5. `config_dir` 遵循 `CFP_CONFIG_DIR`（新增 `ConfigStore::dir()` 访问器），
   与配置文件位置保持一致。

### 3. 启动时检测更新（只提示）

新增 `crates/cloudpipe/src/update.rs`：

- 每个命令启动时（`cfp update` 除外；`--version`/`--help` 由 clap 提前退出）
  检查一次 `https://api.github.com/repos/xinggaoya/cloudpipe/releases/latest`。
- 请求必须带 `User-Agent: cfp/<version>`；总超时 2 秒；离线、限流、404
  均静默跳过（`CFP_LOG=debug` 时记录原因）。
- 用 `semver` 比较 `tag_name` 与 `CARGO_PKG_VERSION`，仅比较同一条版本轨。
- 有新版本时向 stderr 打一行：
  `A newer cfp is available: v0.3.4 (current v0.3.4). Run \`cfp update\` to install it.`
- `CFP_NO_UPDATE=1` 关闭检查；debug 构建不检查，避免覆盖开发产物。
- 检查与命令并发执行，首启不因网络阻塞 cloudflared 解压；命令结束前最多等
  2 秒（与检查超时一致）让提示输出。检查失败静默。

`cfp update [--check]`：

- `--check` 只打印最新版本与当前版本。
- 无参数时从 GitHub 官方地址获取 `SHA256SUMS`（不经第三方镜像），
  对应平台资产可走 `CFP_GITHUB_PROXY`；校验后替换当前可执行文件：
  Unix 用同目录原子 `rename`，Windows 用 `self-replace`；
  替换成功提示“重启后生效”，不自动重启、不自动替换。
- 下载地址遵循 `CFP_GITHUB_PROXY`。

### 4. 版本与发布

- 当前版本不一致（cfp/sdk 0.1.0、node 0.2.0），本轮统一升到 **0.3.4**：
  `cfp`、`cloudpipe-sdk`、`cloudpipe-node-core`、`cloudpipe-node`、
  `package.json`，并更新 workspace 依赖版本与 `Cargo.lock`。
- `release.yml` 仍由 `v*` tag 触发，新增版本一致性检查：
  tag 去掉 `v` 必须等于 `cargo metadata` 里 `cfp` 的 version，否则失败。
- 构建矩阵保持 5 个平台；构建前用 `actions/cache` 缓存
  `vendor/cloudflared`（key 含 cloudflared 版本），减少重复下载。
- 构建后把 `cfp-*` 收集到 `dist/`，发布 job 生成 `SHA256SUMS`
  （覆盖所有 `cfp-*` 资产），与二进制一起上传。
- `npm.yml` 在 tag 触发时比较 tag 与 `package.json` 版本；
  不一致时跳过发布并输出 notice，避免 npm 版本冲突。
- 新增 `scripts/fetch-cloudflared.sh`：按当前平台或 `--all` 预取并校验资产。

### 5. 文档

更新 README、SDK README、Node README：

- `cfp` 为单文件、离线可用，首次运行只解压不下载；
- 体积增加约 15–20MB；
- 启动更新提示与 `cfp update`；
- Node/SDK 仍为下载模式及原因；
- 发布流程：修改版本 → 打 `v*` tag → Actions 发布。

## 测试

- `embedded` 模块：用合成 gzip 数据测试解压、权限、原子替换、stamp 复用；
  不引入绕过摘要校验的测试开关。
- 真实内嵌链路由 CI 的 `cargo build -p cfp` 覆盖；测试断言内嵌 payload
  解压后的 SHA-256 与固定摘要一致。
- `update` 模块：解析 Release JSON、semver 比较、平台资产映射、
  `SHA256SUMS` 解析、摘要不匹配时不替换；HTTP 层不 mock，纯函数优先。
- `build.rs` 的 target 映射与 `binary.rs` 的 `download_asset_name` 保持
  同一张表，用单测钉住。

## 安全与失败处理

- 内嵌资产在构建期按固定摘要校验，运行期只解压构建期已校验的字节。
- 更新资产通过 HTTPS 获取，并用同一 Release 的 `SHA256SUMS` 校验；
  校验失败不替换。
- 解压/替换失败不破坏旧文件：写入临时文件后原子替换。
- 构建期网络不可用：显式失败并提示本地 bundle / 缓存方案，
  不静默产出“会联网下载”的发布包。

## 风险

- `cfp` 体积从约 7MB 增至约 25MB（Windows 最大），首启解压约 0.5–1 秒。
- 构建机需要访问 GitHub 下载 cloudflared；CI 中由缓存和镜像缓解。
- GitHub API / 下载在中国大陆可能不可达：更新检查静默跳过，
  `cfp update` 支持 `CFP_GITHUB_PROXY`。
- 首个 tag 必须与 0.3.4 对齐；老 tag `v0.1.0`/`v0.2.0` 在旧历史上，不会被本次流水线重跑。

## 验收

1. 断网环境下 `cfp <port>` 能解压并使用内嵌 cloudflared 建立隧道。
2. `<config_dir>/bin` 缺失时首次运行自动生成，第二次启动不再重复解压。
3. 打 `v0.3.4` tag 后 Actions 产出 5 个 `cfp-*` 资产 + `SHA256SUMS`。
4. 存在更高版本 Release 时，任意 `cfp` 命令启动打印升级提示，且不自动替换。
5. `cfp update --check` 正确显示版本；`cfp update` 校验失败时不覆盖当前程序。
