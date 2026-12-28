# rh_ui 1.0 候选验收

从同一提交的干净检出运行，使用 Rust 1.99、Node 22 或更新版本，先准备锁定依赖。输出目录必须在仓库外，每轮单独保存。多个平台产出的同名文件禁止相互覆盖。

| 目标 | 命令 | 前提与覆盖 |
| --- | --- | --- |
| Windows | `node scripts/accept.mjs windows DIR` | [离线语料、字体包](text.md)、Vulkan 设备、工程 GPU 独占租约。工作区测试、完整文字测试、帧编码和实际图集复用 |
| Android | `node scripts/accept.mjs android DIR` | 设备互斥租约、显式 `RH_UI_ADB_SERIAL`、NDK、cargo-ndk、Android 26+ ARM64 或 x86_64。验证推送摘要并记录 ABI、API 和单项统计，结束后移除本次二进制 |
| Web | `node scripts/accept.mjs web DIR` | wasm32-unknown-unknown、与锁文件一致的 `WASM_BINDGEN`、`RH_UI_WEB_FONT`。从源码编译和运行 Node WASM，检查语义树、焦点、按钮、字体和画帧 |
| macOS | `node scripts/accept.mjs macos DIR` | 在 Darwin 上运行工作区和完整文字测试，需要与 Windows 相同的离线输入 |

将同一提交的各平台 json 与 log 放在同一证据目录后运行 `node scripts/accept.mjs check DIR`。要求各项退出码为零、回执匹配提交、原始日志摘要一致并包含必测断言。缺失、篡改、失败或陈旧的结果均返回非零。摘要用于检测文件不一致，发布控制器仍须独立管理可信执行环境。宿主还应核实实际浏览器、桌面会话、目标硬件、发行包、辅助技术桥与回滚。模拟器记录只适用于所列 ABI。
