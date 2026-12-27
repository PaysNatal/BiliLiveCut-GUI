# BiliLiveCut-GUI 设计说明

面向 [StarGazerQQD/BiliLiveCut](https://github.com/StarGazerQQD/BiliLiveCut) 的 Windows 桌面版设计：以原生外壳托管上游运行时并内嵌完整控制台，同时围绕「找爆点」与「释放笑点」对上游审片和叙事编辑组件做增量增强。

## 架构与职责划分

```text
desktop/（桌面外壳，留在 fork）
  └─ 安装部署 · 进程与托盘托管 · 桌面系统集成 · 外接剪辑导出

frontend/ & app/（上游业务，增量共建优先提 PR）
  └─ 录制 · 转写 · 高光与编辑判断 · 审片与叙事剪辑 · 渲染与投稿
```

- 窗口内直接承载完整上游 Web 控制台，保持同步上游零阻塞。
- 业务侧交互升级直接落在上游现有组件与既有 API 之上。

## 一、桌面外壳能力（`desktop/`）

| 模块 | 做法 | 状态 |
| --- | --- | --- |
| 启动器托管与宿主协议 | `BLC_PROGRESS=1` 接管六步进度、结构化模型下载进度与 `stdin` 优雅停止；按 `.env` 关闭超时计算运行期宽限 | 已完成 |
| 环境与网络配置 | 自检完整包组件（随包 Python / 离线依赖 `vendor/wheels` / 随包 FFmpeg / 磁盘 / 目录权限与 OneDrive 路径）；提供 `HF_ENDPOINT` 模型镜像、工具箱维护与中途取消 | 已完成 |
| 完整包一键构建 | `build.ps1` 与 CI 手动工作流统一产出完整桌面包（内置 Python 3.12、哈希锁定离线 wheels、FFmpeg/FFprobe 与可选 Engine Pack），不提供 Lite 版 | 已完成 |
| 内嵌控制台外链、下载与完整兜底 | `on_new_window` 将外链转交系统浏览器、`on_download` 不覆盖落盘并记录日志；工具箱提供 `plugins` 目录、编辑 `.env` 与自动注入 `.venv` + Runtime 的受管终端 | 已完成 |
| 系统通知 | Rust 侧订阅本机 `/api/events` SSE，在开播开录、新候选待审、渲染完成、投稿需核对时发系统通知，点击跳转对应页面 | 待开发 |
| 原生文件拖放 | 监听桌面窗口文件拖放，接收本地录播视频与 XML/ASS 弹幕并直接交给上游录播导入流程 | 待开发 |
| 外部剪辑衔接 | 一键打开切片/原片/Shotcut 导出目录；提供将 `NarrativeDraft` + 词级 SRT 转为剪映 PC 草稿（`draft_content.json`）的本地导出工具 | 待开发 |
| 安装与升级 | 打包 Windows 安装程序（含 WebView2 检测），支持替换新版上游完整运行时包平滑升级 | 待开发 |

## 二、审片与叙事交互增强（贴合上游组件）

围绕“看清笑点前因”与“快速卡准喜剧节奏”，在上游既有前端组件上推进 4 项独立增量：

1. **审片页边界与切点微调（`frontend/src/pages/review/review-editor-page.tsx`）**
   - 在现有音频波形上增加入点/出点拖拽把手（支持吸附自然静音点），底层继续调用 `POST /review/api/{id}/adjust`。
   - 支持在词级转写中直接点选起始词 / 结束词设定边界。
   - 增加 `← / →` 0.1 秒步进微调与 `L` 键「切点前后 2 秒循环试听」。

2. **多段跳播无缝预览（`frontend/src/components/narrative-preview.tsx`）**
   - 同分段内的多段跳剪复用同一 `<video>` 实例直接调整 `currentTime`。
   - 跨分段切换使用双 `<video>` 预加载下一段首帧，消除切段黑屏与缓冲停顿。

3. **逐字稿划词去水与回旋镖插入（`frontend/src/components/narrative-editor.tsx`）**
   - 在现有区间列表旁增加逐字稿编辑视图：划选废话或冷场一键剔除（无损拆分为多段 `CutRange`），点击可恢复。
   - 复用组件内已接入的 `/api/history/search`（FTS5 全文检索），搜索结果支持原地 3 秒试听与一键插为前奏段，快速拼接“立 Flag → 翻车”反差片段。

4. **审片页内联互动弹幕（复用 `/api/sessions/{sid}/interactions`）**
   - 在审片上下文转写旁直接挂出该时段触发主播回应的观众弹幕 / SC 便签，一键辅助判断笑点来源。

## 三、推进顺序

1. **上游合入宿主协议**：将 `packaging/portable` 中的 `host_link.py` 与进度协议补丁单独提 PR 给上游，让 `desktop/` 成为零冲突纯外壳。
2. **补齐外壳桌面集成**：依次完成系统通知、文件拖放导入、剪映草稿本地导出与安装包。
3. **分项向前端推进交互增量**：按「切点波形拖拽与循环试听 → `NarrativePreview` 无缝跳播 → 逐字稿划词去水与回旋镖插入 → 互动弹幕便签」的顺序拆成独立小 PR 迭代。
