# BiliLiveCut 桌面版（Tauri 外壳）

给 [BiliLiveCut](https://github.com/StarGazerQQD/BiliLiveCut) 的 Windows Portable 版做一个**新手能用的桌面程序**：
双击一个 exe，看到进度条而不是黑窗口，就绪后 Web 控制台直接出现在同一个窗口里。

> 业务能力（录制、转写、高光识别、剪辑）全部来自上游 Python 运行时，这个目录只有外壳。

## 它解决什么

上游的 Portable 启动器是一个控制台程序：必须一直开着黑窗口、要求机器已装好 Python 3.11/3.12 和 FFmpeg、
进度只有滚动文字、不会自动打开浏览器、停止只能 Ctrl+C。对外壳做的改动全部针对这些点：

| 上游 Portable | 桌面版 |
|---|---|
| 黑窗口，关掉即停 | 原生窗口；关闭时先优雅停止服务；可最小化到托盘继续录制 |
| 缺 Python / FFmpeg 时异常退出 | 启动前环境预检，缺什么给一键引导（下载页、放置位置） |
| 文字进度 | 六步时间线 + 可折叠日志 + 预计耗时 |
| 手抄 `http://127.0.0.1:8000` | 控制台作为第二个 webview 嵌进同一窗口，就绪即显示 |
| `--with-model` / `--offline` / `--engine-pack` / `--torch-runtime` | 设置面板与工具箱里的开关和按钮 |
| `--doctor` / `--verify-*` / `--repair` | 工具箱按钮，输出原地展示 |

## 架构

```
┌─ BiliLiveCut-GUI.exe（Tauri，本目录）─────────────────────────────┐
│  main webview  外壳 UI（React）       标题栏 / 时间线 / 设置 / 工具箱 │
│  console webview  上游 Web 控制台      http://127.0.0.1:<port>       │
│  Rust 后端：进程托管 · 事件解析 · 就绪探测 · 托盘 · 设置持久化        │
└──────────────────────────────┬────────────────────────────────────┘
                               │ 以 BLC_PROGRESS=1 作为子进程启动，stdin 可发 stop
┌─ BiliLiveCut-Portable-Lite-*.exe（上游启动器 + 宿主协议补丁）───────┐
│  释放 Payload → .venv → pip（哈希锁定）→ 模型 → 启动 Web 服务      │
└────────────────────────────────────────────────────────────────────┘
```

设计原则是**不重写部署逻辑**。上游那 1700 行启动器（原子安装、哈希校验、断点续跑、重启预算）有大量测试，
外壳只做它擅长的事：进程生命周期、界面、系统集成。上游更新时直接换掉 Lite exe 即可。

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

**一条硬约束**：宿主模式下启动器有一个线程阻塞读取 stdin，**任何继承这根管道的子进程都会在启动时挂住**
（实测：`python -c` 永远跑不到第一行代码，直到超时被杀）。所以启动器里每一个 `subprocess.run` /
`spawn_owned` 都必须显式写 `stdin=subprocess.DEVNULL`（服务进程刻意用 `PIPE` 走关闭协议）。
`test_host_link.py::test_launcher_children_never_inherit_stdin` 用 AST 静态守住这条规则，同步上游新增 spawn 时会直接报错。

对应代码：`packaging/portable/src/blc_portable/launcher/host_link.py`（新文件），
以及 `launcher/main.py`、`launcher/progress.py`、`console.py` 里的小改动；测试在 `packaging/portable/tests/test_host_link.py`。

外壳也兼容**未打补丁**的官方 Lite exe：退化为解析 `[N/6]` 文本行，停止只能强制结束进程树。

## 目录

```
desktop/
├── src/                      React 外壳
│   ├── components/           TitleBar · StepTimeline · PreflightPanel · LogConsole · SettingsSheet · ToolboxSheet · Home
│   ├── lib/                  ipc.ts（命令与事件封装）· store.ts（zustand）
│   └── types.ts              与 Rust serde 结构一一对应
├── src-tauri/
│   ├── src/
│   │   ├── lib.rs            应用装配、窗口事件（关闭 = 停止、尺寸同步）
│   │   ├── launcher.rs       子进程托管、事件解析、就绪探测、停止宽限
│   │   ├── console.rs        内嵌控制台 webview（Window::add_child）
│   │   ├── preflight.rs      环境预检（Python / FFmpeg / 磁盘）
│   │   ├── settings.rs       gui-settings.json、launcher.json 端口、启动器定位
│   │   ├── commands.rs       前端可调用的全部命令
│   │   ├── tray.rs           托盘菜单
│   │   ├── state.rs          Snapshot / Phase / Settings / 日志环
│   │   └── util.rs           HTTP 探测、隐藏窗口子进程、磁盘空间
│   ├── capabilities/         只给外壳 webview 授权；控制台 webview 没有 IPC 权限
│   └── tauri.conf.json       decorations=false、visible=false（首帧后再显示）
├── scripts/
│   ├── build.ps1             一键构建启动器 + 外壳并组装分发目录
│   ├── make_icons.py         纯标准库生成 PNG / ICO
│   └── 使用说明.txt           随分发包给用户
└── release/BiliLiveCut-GUI/  构建产物
```

## 构建

前置：Windows x64、[uv](https://docs.astral.sh/uv/)、Node ≥ 24、Rust（MSVC 工具链）。
Payload 构建会跑 `npm ci` 与 `cargo build`，所以两者都必须可用。

```powershell
pwsh desktop\scripts\build.ps1              # 全部
pwsh desktop\scripts\build.ps1 -SkipLite    # 已有启动器，只重建外壳
pwsh desktop\scripts\build.ps1 -Debug       # 调试版外壳
```

脚本已经固化了国内网络的配置：uv/pip 走阿里云镜像并设置 `NO_PROXY=*`
（uv 会读取系统里残留的 WinINet 代理设置，哪怕它已停用），npm 走 npmmirror，
crates.io 走 rsproxy（`src-tauri/.cargo/config.toml`）。

Payload 构建会校验工作区的业务源码与 HEAD 一致，根目录 `README.md` 也在校验范围内；
改了这些文件要先提交，再用 `-Fresh` 重新构建。

开发时改前端：

```powershell
cd desktop
npm run tauri:dev    # Vite 热更新；外壳默认从 GUI 同目录找启动器，可用 BLC_LAUNCHER_EXE 指定
```

## 分发

把 `desktop\release\BiliLiveCut-GUI\` 整个目录打包即可。运行时布局：

```
BiliLiveCut-GUI/
├── BiliLiveCut-GUI.exe                      Tauri 外壳（约 7 MB）
├── BiliLiveCut-Portable-Lite-*.exe          上游启动器（带宿主协议补丁）
├── 使用说明.txt
└── （首次启动后由启动器生成）runtime/ .venv/ models/ storage/ config/ logs/
```

- Lite 与 Full 两种上游布局都能用：目录里有 `portable-python\` 和 `vendor\wheels\` 时外壳自动识别为 Full 并跳过 Python/FFmpeg 检查。
- 托管 venv 的 pip 镜像可在“设置 → 依赖下载源”切换（默认阿里云）；Hugging Face 模型下载镜像可在“设置 → 模型下载镜像”切换（透传为 `HF_ENDPOINT`）。
- 用户自己的偏好保存在 `config\gui-settings.json`；Web 端口沿用上游契约 `config\launcher.json`（`{"schema":1,"web_port":N}`）。

## 已知边界

- `Window::add_child` 需要 Tauri 的 `unstable` feature，且在 Windows 上必须从非主线程调用；所有入口都遵守了这一点。
- 内嵌控制台加载的是远程 URL（`127.0.0.1`），它拿不到任何 Tauri IPC 权限，这是刻意的。
- 第二期计划：把上游“候选审核”页重做成剪映式时间线工作台。那属于 `frontend/`（会进 Payload），需要单独设计。
