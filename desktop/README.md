# BiliLiveCut 桌面版（Tauri 外壳 · 完整包）

给 [BiliLiveCut](https://github.com/StarGazerQQD/BiliLiveCut) 打造的 **Windows x64 完整桌面版**：
随包内置 Python 3.12、哈希锁定离线依赖与 FFmpeg/FFprobe，解压后双击即可用；就绪后上游 Web 控制台直接嵌在同一个窗口里。

> 业务能力（录制、转写、高光识别、剪辑、投稿）全部来自上游 Python 运行时，本目录只负责桌面外壳与完整包组装。

## 它解决什么

上游的 Portable 启动器是控制台程序：必须开着黑窗口、进度只有滚动文字、需手动打开浏览器、停止依赖 Ctrl+C。桌面版把完整运行时包与原生外壳合二为一：

| 上游 Portable | 桌面版 |
|---|---|
| 黑窗口，关掉即停 | 原生窗口；关闭时先等录制收尾再停止服务；可最小化到托盘继续录制 |
| 解压缺文件或目录权限受限时异常退出 | 启动前完整包自检（Python / 离线依赖 / FFmpeg / 磁盘 / 目录权限），缺项直接定位 |
| 文字进度 | 六步时间线 + 语音模型真下载进度条 + 可过滤日志 |
| 手抄 `http://127.0.0.1:8000` | 控制台作为第二个 webview 嵌进同一窗口，就绪即显示，支持外链转浏览器与文件下载 |
| `--with-model` / `--offline` / `--engine-pack` / `--torch-runtime` | 设置面板与工具箱里的开关和按钮 |
| `--doctor` / `--verify-*` / `--repair` / 受管 CLI | 工具箱按钮与一键“受管终端”，输出原地展示 |

## 架构

```text
┌─ BiliLiveCut-GUI.exe（Tauri，本目录）─────────────────────────────┐
│  main webview     外壳 UI（React）    标题栏 / 时间线 / 设置 / 工具箱 │
│  console webview  上游 Web 控制台     http://127.0.0.1:<port>        │
│  Rust 后端：进程托管 · 事件解析 · 就绪探测 · 托盘 · 设置持久化         │
└──────────────────────────────┬────────────────────────────────────┘
                               │ 以 BLC_PROGRESS=1 作为子进程启动，stdin 可发 stop
┌─ BiliLiveCut-Portable.exe + 完整运行环境（上游 Full Bundle）───────┐
│  portable-python/ · vendor/wheels/ · bin/ffmpeg.exe & ffprobe.exe  │
│  释放 Payload → .venv → 离线安装依赖（--no-index）→ 语音模型 → Web   │
└────────────────────────────────────────────────────────────────────┘
```

设计原则是**不重写部署逻辑**。上游启动器（原子安装、哈希校验、断点续跑、重启预算）已有完整测试覆盖，
外壳只负责进程生命周期、界面、完整包自检与系统集成。

### 宿主协议（对上游启动器的唯一改动）

设置环境变量 `BLC_PROGRESS=1` 后，启动器额外做三件事；不设置时行为与原来完全一致。

1. 每个阶段边界在 stdout 追加一行 `BLC_EVENT=<json>`：
   `{"type":"step","index":3,"total":6,"state":"start|done|failed|cancelled","label":"准备 Python 环境"}`、
   `{"type":"progress","phase":"download","label":...,"percent":...,"rate_bps":...,"eta_s":...}`、
   `{"type":"url","url":...,"port":...}`、`{"type":"ready","url":...}`、`{"type":"error","message":...,"log":...}`、
   `{"type":"service","state":"restarting",...}`、`{"type":"trace","message":...}`、`{"type":"stopped"}`、
   `{"type":"exited","code":0}`。
2. stdin 读到一行 `stop` 或 EOF 时，等同于 Ctrl+C：运行中的服务走同一条有界收尾路径，部署中的子进程树被回收。
3. 子服务日志转发到 stdout，外壳没有控制台也能显示。

**硬约束**：宿主模式下启动器有一个线程阻塞读取 stdin，**任何继承这根管道的子进程都会在启动时挂住**。
因此启动器里每一个 `subprocess.run` / `spawn_owned` 都必须显式写 `stdin=subprocess.DEVNULL`（服务进程刻意用 `PIPE` 走关闭协议）。
`test_host_link.py::test_launcher_children_never_inherit_stdin` 用 AST 静态守住这条规则。

对应代码：`packaging/portable/src/blc_portable/launcher/host_link.py`，
以及 `launcher/main.py`、`launcher/progress.py`、`console.py` 中的小改动；测试在 `packaging/portable/tests/test_host_link.py`。

## 目录

```text
desktop/
├── src/                      React 外壳
│   ├── components/           TitleBar · StepTimeline · PreflightPanel · LogConsole · SettingsSheet · ToolboxSheet · Home
│   ├── lib/                  ipc.ts（命令与事件封装）· store.ts（zustand）
│   └── types.ts              与 Rust serde 结构一一对应
├── src-tauri/
│   ├── src/
│   │   ├── lib.rs            应用装配、窗口事件（关闭 = 停止、尺寸同步）
│   │   ├── launcher.rs       子进程托管、事件解析、就绪探测、停止宽限、工具取消
│   │   ├── console.rs        内嵌控制台 webview（Window::add_child、外链与下载处理）
│   │   ├── preflight.rs      完整包自检（Python / 离线依赖 / FFmpeg / 磁盘 / 目录权限）
│   │   ├── settings.rs       gui-settings.json、launcher.json 端口、启动器定位
│   │   ├── commands.rs       前端可调用的全部命令（含编辑 .env 与受管终端）
│   │   ├── tray.rs           托盘菜单与动态状态提示
│   │   ├── state.rs          Snapshot / Phase / Settings / 日志环
│   │   └── util.rs           HTTP 探测、隐藏窗口子进程、.env 读取、磁盘空间
│   ├── capabilities/         只给外壳 webview 授权；控制台 webview 没有 IPC 权限
│   └── tauri.conf.json       decorations=false、visible=false（首帧后再显示）
├── scripts/
│   ├── build.ps1             一键构建完整版（Full 运行时包 + Tauri 外壳 + 可选 ZIP / Engine Pack）
│   ├── make_icons.py         纯标准库生成 PNG / ICO
│   └── 使用说明.txt           随分发包给用户
└── release/BiliLiveCut-GUI/  完整版构建产物
```

## 构建

前置：Windows x64、[uv](https://docs.astral.sh/uv/)、Node ≥ 24、Rust（MSVC 工具链）。
Payload 构建会跑 `npm ci` 与 `cargo build`，因此两者都必须可用。

```powershell
pwsh desktop\scripts\build.ps1                   # 构建完整版目录（含 Python / 离线 wheels / FFmpeg / 外壳）
pwsh desktop\scripts\build.ps1 -Zip              # 同步打包 desktop\release\BiliLiveCut-GUI-x64.zip 与 SHA256SUMS.txt
pwsh desktop\scripts\build.ps1 -WithEnginePack   # 额外随包放入离线语音模型包（首次启动完全免联网）
pwsh desktop\scripts\build.ps1 -SkipBundle       # 已有 Full 运行时包，只重建 Tauri 外壳
pwsh desktop\scripts\build.ps1 -Debug            # 调试版外壳
pwsh desktop\scripts\build.ps1 -OfficialNetwork  # 使用官方 PyPI / npm 源
```

脚本默认固化了国内网络镜像（uv / pip 阿里云并设置 `NO_PROXY=*`、npm 走 npmmirror、crates.io 走 rsproxy）。
Payload 构建会校验工作区的业务源码与 HEAD 一致，根目录 `README.md` 也在校验范围内；
改了这些文件要先提交，再用 `-Fresh` 重新构建。

也可以在 GitHub Actions 中手动触发 `Desktop GUI` 工作流并勾选 `build_bundle`，直接在云端构建并下载完整的 `BiliLiveCut-GUI-x64.zip`。

开发时改前端：

```powershell
cd desktop
npm run tauri:dev    # Vite 热更新；可用 BLC_LAUNCHER_EXE 指定测试用启动器
```

## 分发结构

将 `desktop\release\BiliLiveCut-GUI\` 整个目录（或 `-Zip` 生成的压缩包）分发给用户即可：

```text
BiliLiveCut-GUI/
├── BiliLiveCut-GUI.exe          Tauri 桌面外壳
├── BiliLiveCut-Portable.exe     上游启动器（带宿主协议补丁与内置源码 Payload）
├── portable-python/             随包可迁移 Python 3.12
├── vendor/wheels/               哈希锁定离线依赖包（首次部署无需联网 pip install）
├── bin/                         随包 FFmpeg 9.1 与 FFprobe
├── LICENSE.txt                  MIT 许可证
├── checksums.json               上游 Full 校验清单
├── 使用说明.txt
└── （首次启动后自动生成）runtime/ .venv/ models/ storage/ config/ logs/ .env
```

- 语音模型默认首次联网准备（Fun-ASR-Nano 来自 ModelScope；可选 Qwen3-ASR 可在“设置 → 模型下载镜像”切换 `HF_ENDPOINT`），也可放入 `BiliLiveCut-EnginePack-*.zip` 离线导入。
- GUI 偏好保存在 `config\gui-settings.json`；Web 端口沿用上游契约 `config\launcher.json`（`{"schema":1,"web_port":N}`）。

## 已知边界

- `Window::add_child` 需要 Tauri 的 `unstable` feature，且在 Windows 上必须从非主线程调用；所有入口均遵守此约束。
- 内嵌控制台加载的是本机 HTTP 地址（`127.0.0.1`），不拥有任何 Tauri IPC 权限。
- 审片与叙事交互增强的规划见 [DESIGN.md](DESIGN.md)。
