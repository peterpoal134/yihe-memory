# 构建、测试与打包

[回到首页](../README.md) · [使用手册](guide.md) · [接入指南](../agents/智能体接入.md)

## 源码构建

在 Windows x64 上使用 MSVC 工具链、Windows SDK 和最新的 Rust 稳定版（2024 edition）。请在仓库根目录用 PowerShell 运行命令。项目使用 `Cargo.lock` 固定 Rust 依赖。首次构建需要能取得依赖，已有缓存可在 Cargo 命令中增加 `--offline`。

```powershell
cargo build --release --locked --bins
```

默认会在 `target\release` 生成 `yihe.exe` 和 `yihe-launch.exe`。如果设置过 `CARGO_TARGET_DIR`，请相应修改下文路径。启动器与主程序应放在同一目录。

| 文件或目录 | 用途 |
| --- | --- |
| `src/main.rs`、`src/bin/yihe-launch.rs` | 主程序和 Windows 启动器 |
| `src/archive_import.rs`、`agents/migrate.py` | 从经过筛选的 SQLite 副本导入，并在切换前重开核对 |
| `src/memory.rs`、`src/knowledge.rs`、`src/segments.rs` | 原始记录、知识与分段存储 |
| `src/recall.rs`、`src/fusion.rs`、`src/timeline_graph.rs` | 检索排序、证据和带时间的关系 |
| `src/embeddings.rs`、`src/vector_cache.rs` | 可选语义检索与向量缓存 |
| `src/http_admin.rs`、`src/console.rs`、`src/memory_console.html` | 本机服务和管理界面 |
| `src/agent_mcp.rs`、`src/agent_api.rs`、`src/sharing.rs` | 智能体协议、检索与授权 |
| `agents/` | 接入文档、OpenAPI、DSH 适配器、迁移向导和用量面板 |
| `bge/`、`packaging/` | 可选嵌入服务与 Windows 程序包构建脚本 |

## 版本标识

程序版本由 `Cargo.toml` 中的 `package.version` 决定。可以运行 `yihe.exe --version` 查询，或在控制台侧栏、回环地址 `GET /health` 的 `version` 字段和 MCP 握手中的程序信息里查看。查看 `--help`、`--version` 不会打开或初始化数据目录。

OpenAPI 的 `info.version` 标识接口文档，MCP 的 `protocolVersion` 用于协商通信协议。两者独立于程序版本。原话、索引与设置文件的格式标记用于兼容读写，发布时不要批量替换。DSH 适配器的适用范围见[接入说明](../agents/智能体接入.md)。

## 隔离验证

只想体验源码时，先运行下面的集成测试。它为本次进程创建临时目录，依次运行 `demo`、两次 `demo-link` 和 `tasks`，最后检查重启后的结果。无需登录、模型、令牌或管理员权限，需允许进程在本机回环地址通信。

```powershell
cargo test --locked --test demo
```

`demo` 验证本机模拟任务的成功、失败和记忆隔离。`demo-link` 用本机模拟 HTTP 服务和 MCP 子进程验证协议，工具返回错误时保留待核验状态。工具可能已产生效果，请先核验，再决定是否重试。

若要直接阅读命令输出，可为 **主程序** 指定新的绝对路径。以下代码只在本次 PowerShell 进程中临时改变环境变量，结束后保留演示目录供检查。

```powershell
$previous = $env:YIHE_GENERAL_DATA
$demoDir = Join-Path ([IO.Path]::GetTempPath()) ("yihe-demo-" + [guid]::NewGuid())
try {
    $env:YIHE_GENERAL_DATA = $demoDir
    .\target\release\yihe.exe demo
    .\target\release\yihe.exe demo-link
    .\target\release\yihe.exe tasks
    Write-Output $demoDir
} finally {
    $env:YIHE_GENERAL_DATA = $previous
}
```

`yihe-launch.exe` 固定使用 `%LOCALAPPDATA%\YiheGeneral` 和回环端口 `47638`。它会给子进程设置自己的数据目录。请勿用启动器来验证上面的临时库。数据目录为空时自动初始化，已有内容时需要有效标记。默认目录已有资料时，建议先完整备份。

## 验证全部组件

发布前用同一套稳定版工具链检查格式和所有目标。使用 rustup 的环境若缺少组件，可运行 `rustup component add rustfmt clippy`。

```powershell
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
```

先执行源码构建。下列测试使用合成记录和本机模拟服务。生命周期测试在临时目录启动刚构建的程序，使用随机端口，检查重复启动和停止。未指定测试程序时，该用例会提前返回。

```powershell
$previous = $env:YIHE_GENERAL_LAUNCH_TEST_EXE
try {
    $env:YIHE_GENERAL_LAUNCH_TEST_EXE = (Resolve-Path .\target\release\yihe.exe).Path
    cargo test --locked -- --test-threads=4
} finally {
    $env:YIHE_GENERAL_LAUNCH_TEST_EXE = $previous
}
```

使用 Windows x64 的 Python 3.11 或更新版本和上面编译出的 `yihe.exe`，可验证迁移向导的复制、筛选、重开核验和重复导入回退。该用例在临时目录内生成测试库，不需要已有数据。自定义构建目录时请先设置 `YIHE_GENERAL_LAUNCH_TEST_EXE`。

```powershell
py -3.11 -I -B -X utf8 tests/test_migration.py -v
```

接入组件的测试使用 Node.js 内置的测试框架，无需安装 npm 包。可使用 Node.js 24 运行。

```powershell
node --test agents/auto-memory.test.cjs agents/pending.test.cjs agents/tool-policy.test.cjs
```

常规测试会跳过以下两组专项。第一组压测原话重开与 24,000 条合成向量。第二组需要本机已有兼容的 BGE-M3 向量服务。`TEST_LOCAL_BGE_PORT` 应设为该服务实际使用的本机端口。无需配置对话模型。

```powershell
cargo test --release --locked --bin yihe stress_ -- --ignored --test-threads=1 --nocapture
```

```powershell
cargo test --release --locked --bin yihe -- --ignored --test-threads=1 --nocapture installed_bge_qq_original_recall real_large_recall
```

## 运行与配置

- **日常使用**　运行 `.\target\release\yihe-launch.exe start`。首次运行需在交互式 Windows 控制台设密码。设置完成后可用 `start --no-open` 省略浏览器。`status` 查看状态，`stop` 按提示停止。
- **独立服务**　开发时可为 `yihe.exe serve <端口>` 指定 `YIHE_GENERAL_DATA` 和 `YIHE_GENERAL_ADMIN_PASSWORD`。使用新目录和未占用的本机端口。通过本机私密配置提供临时凭据，避免在命令行、脚本或终端历史中记录明文。
- **本机对话**　用控制台配置，或成对设置 `YIHE_GENERAL_MODEL_NAME` 和 `YIHE_GENERAL_MODEL_PORT`。未配置生成模型时仍可录入原话和检索。
- **语义检索**　直接编译后默认没有随包模型。可用 `YIHE_GENERAL_EMBEDDING_NAME` 和 `YIHE_GENERAL_EMBEDDING_PORT` 接入本机兼容的嵌入服务。随包向量服务支持通过 `YIHE_GENERAL_BGE=off` 停用。控制台也可切换至仅关键词模式。
- **跨端记忆**　权限和协议见[智能体接入指南](../agents/智能体接入.md)。标准 MCP 与自动记忆适配器的调用时机不同。自动化接入应为每个客户端独立配置授权。

## 可选的 Windows 程序包

仅使用核心时无需打包。发布脚本另外需要 Python 3.11 或更高版本、Windows .NET Framework 4.x 的 64 位 C# 编译器，以及可用于本地部署的 Visual C++ x64 CRT 目录。程序包会包含 `忆核用量.exe`、两项中文向导及其所需解释器。请先核对[第三方组件说明](../licenses/说明.md)。

先构建两项 Rust 程序。新建干净的输出路径，把下面的 CRT 路径替换成自己的路径。脚本会按 `packaging/runtime.json` 下载缺少的依赖并校验 SHA-256。缓存完整时可离线使用。已有同名发行文件时脚本会停止，避免覆盖。

```powershell
$crt = 'C:\path\to\Microsoft.VC143.CRT'
py -3.11 .\packaging\release.py --out .\dist --cache .\vendor-cache --crt $crt
```

若要同时生成标准版和离线完整版，另选空输出目录，增加 `--model`。该目录需含 `tokenizer.json` 和 `model_quantized.onnx`。版本、长度及摘要见 [provider.py](../bge/provider.py)。如构建输出不在默认目录，增加 `--binaries` 指向两个 EXE 所在的文件夹。

```powershell
py -3.11 .\packaging\release.py --out .\dist\both --cache .\vendor-cache --crt $crt --model 'C:\path\to\verified-model'
```

内置服务会比较随包 `provider.py` 和编译时嵌入的文件内容。请从同一份源码编译和打包，并保留仓库的换行设置。仅发布源码时，无需附带运行时、缓存或模型权重。
