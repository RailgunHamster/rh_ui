# rh_ui

一个独立的 Rust 工作区，同时维护 UI 运行时、文字、屏幕绘制后端和 Cordis 接入。所有模块同步版本。默认构建不创建窗口，不启动游戏循环，也不链接 GPU 后端。

| 模块 | 用途 |
| --- | --- |
| `rh_text` | [字体选择、多语言排版、彩色字形和字体包](docs/text.md) |
| `rh_ui` | UniversalUiRuntime、RHUI、RHSS、布局、控件、输入法、焦点、滚动和可访问性 |
| `rh_ui_frame` | 屏幕绘制指令、字形图集增量和 RHF1 二进制编解码 |
| `rh_ui_cordis` | Windows DLL、Android SO 及浏览器 WASM 入口 |
| `rh_ui_wgpu` | 使用宿主的 wgpu 30 设备、队列和纹理 |
| `rh_ui_vulkan` | 原生 Vulkan 管线和命令录制，复用相同的屏幕着色器 |
| `examples/host` | 仅依赖 Cordis 和绘制协议的独立宿主示例 |

## 构建

本仓库用自己的 Cargo 工作区构建。已验证 Rust 1.99.0、Windows MSVC、Android arm64 API 26 和 wasm32-unknown-unknown。原生版需要 C++17 编译器，MSDF 所用的 msdfgen 已随源码提供。字体由宿主或操作系统提供。

```sh
cargo test --locked --workspace --all-features
cargo build --locked -p rh_ui_cordis
cargo run --locked -p rh_ui_host_example -- target/debug/rh_ui_cordis.dll
node scripts/audit.mjs
```

在具备 Vulkan 驱动及中英文字体的机器上追加两个 GPU 测试。

```sh
cargo test --locked -p rh_ui_wgpu -- --ignored
cargo test --locked -p rh_ui_vulkan --test device -- --ignored
```

字体测试另有两个需要 Android 区域字库的用例。提供 `RH_TEST_CJK_TTC` 及 `RH_TEST_FONT_PRESETS` 后运行 `cargo test --locked -p rh_text -- --ignored`。测试字体不随仓库分发。

## 选择接入方式

- 直接使用 Rust API 时，创建 `rh_ui::UniversalUiRuntime`，设置视口、样式、模板和视图数据。使用 `build_frame` 推进时间。宿主通过 `rh_ui::screen::screen_frame` 获得可移植的屏幕绘制指令。
- 通过插件共享时，原生宿主加载可信动态库，检查 Cordis ABI v2，绑定 `ui.screen.v1`。每个窗口各用一个视图编号和解码缓存。示例见 [独立宿主](examples/host/src/main.rs) 和 [接口说明](docs/protocol.md)。
- 仅使用字库时，直接使用 `rh_text`。它不需要 UI、GPU 或插件宿主。
- 仅消费绘制指令时，使用 `rh_ui_frame`，再选 wgpu 或 Vulkan。wgpu 模块可关闭默认特性，只启用 `dx12`、`metal`、`vulkan`、`gles` 或 `webgpu`。启用 `runtime` 才会加入对 UI 实现的直接依赖。
- 原生 Vulkan 模块通过 Naga 从共享 WGSL 生成 SPIR-V。宿主提供帧资源、描述符、渲染通道和同步。参见 [ScreenPass](modules/rh_ui_vulkan/src/lib.rs)。

## 移动端和浏览器

Android 需要 NDK 和 cargo-ndk。网页需要匹配 Cargo.lock 的 wasm-bindgen CLI。通过网络向浏览器提供 web 目录中的 JS 和 WASM。Node 测试还需要一个本地字体文件。

```sh
cargo ndk -t arm64-v8a -p 26 build --locked -p rh_ui_cordis
cargo build --locked -p rh_ui_cordis --target wasm32-unknown-unknown
wasm-bindgen target/wasm32-unknown-unknown/debug/rh_ui_cordis.wasm --target web --out-dir target/web
wasm-bindgen target/wasm32-unknown-unknown/debug/rh_ui_cordis.wasm --target nodejs --out-dir target/node
node scripts/test-web.cjs target/node/rh_ui_cordis.js /path/to/font.ttf
```

## 模块边界

屏幕 UI 用 `Vm.*` 更新普通视图数据。需要结构化数据时，Rust 宿主可提供 [DataSource](modules/rh_ui/src/data.rs) 的不可变快照。新模板可写 `context="Data.Selected"`，兼容原有 `World.*` 选择器。宿主负责字段可见性和对象生命周期。示例见 [数据绑定测试](modules/rh_ui/tests/data_source.rs)。

通用运行时提取自 RHEngine 已有的 UI 和文字模块。游戏场景、世界状态、引擎专用 Cordis 包装、窗口创建及业务逻辑留在各自宿主。RHF1 目前覆盖普通面板、圆角、边框、裁剪及矢量文字。复杂材质、遮罩、模糊、场景叠加等指令会显式返回不支持，宿主需要专用合成器。当前插件重载后由宿主恢复模板和视图数据。

## 第三方代码

msdfgen 的 [来源与版本](modules/rh_text/third_party/msdfgen/UPSTREAM.txt) 和 [许可证](modules/rh_text/third_party/msdfgen/LICENSE) 随源码保留。仓库自身的许可条款待作者确定。
