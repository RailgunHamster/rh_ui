# 屏幕服务 v1

原生入口为上游 Cordis 的 `cordis_plugin_v2`。插件标识 `rh.ui`，服务标识 `ui.screen.v1`。与其他宿主自定义的插件表没有隐含的二进制兼容性。每个插件实例管理自己的视图。原生调用不得跨线程并发销毁实例，宿主须先等所有调用结束。

浏览器用 wasm-bindgen 创建 `Screens`，通过 `call(Uint8Array)` 发送同样的消息，释放实例时调用 `free()`。原生插件用互斥锁串行处理同一实例的调用，写回数据前会释放锁。界面由宿主驱动，不在后台计时或刷新。

## 消息

请求使用 UTF-8 JSON，大小上限为 32 MiB。原生 JSON 错误带有 `error` 字段，浏览器通过 JS 异常报告错误。窗口编号为宿主分配的 u32，坐标和尺寸使用逻辑像素。只加载可信模板、字体和插件。

```json
{"op":"create","view":1,"width":640,"height":360}
{"op":"vm","view":1,"values":{"Vm.Title":"选择项目"}}
{"op":"load","view":1,"rhui":"<Button class='item' id='go' @click='open'><Text>{{Vm.Title}}</Text></Button>","rhss":".item { width:180px; height:60px; background:#347d71; }"}
{"op":"frame","view":1,"dt":0.016}
{"op":"click","view":1,"x":24,"y":20}
{"op":"close","view":1}
```

每行是一次独立调用。实际可运行的示例见 [host](../examples/host/src/main.rs)。

| op | 字段 | 用途 |
| --- | --- | --- |
| create / close | width、height 仅创建时需要 | 分配或释放独立视图 |
| resize | width、height、dpi | 更新逻辑尺寸和物理像素比例 |
| load | rhui、可选 rhss | 更新模板与样式，省略 rhss 表示清空样式 |
| vm | values | 更新布尔值、数值、字符串或字符串列表 |
| click / hover | x、y | 返回命中结果或悬停节点 |
| pointer | x、y、down | 按下、持续拖动和抬起 |
| wheel / scroll | x、y、delta 或 id、offset | 按位置滚动或定位到指定偏移 |
| focus / key | id 或 combo | 选择控件或输入快捷键，id 为 null 时取消焦点 |
| compose | text、cursor、selection | 输入法预编辑，偏移量与选区长度为 UTF-8 字节 |
| commit | text | 确认输入，返回更新的绑定和值 |
| frame | dt、可选 atlas | 时间增量以秒为单位，成功时返回 RHF1 字节流 |

字体上传单独使用二进制消息。依次为 ASCII `FONT`、小端 u32 视图编号、小端 u32 字体集合索引及字体文件字节。在网页端先创建视图，再加载需要的字库。

## 绘制数据

RHF1 只在同机小端环境间传递。解码器必须按视图隔离，关闭、重新创建或替换插件时丢弃解码器和 GPU 缓存。

| 字节偏移 | 内容 |
| --- | --- |
| 0 | ASCII RHF1 |
| 4 | 字形图集代号 u64 |
| 12 | 逻辑宽、高各 f32 |
| 20 | 绘制命令数、字形字节数、面板字节数、已持有图集元素数、图集总元素数，各 u32 |
| 40 | 命令数组，每项含类型、起点、终点三个 u32。0 为文字，1 为面板，终点不包含在内 |
| 后续 | 字形实例、面板实例、图集新增元素。每个字形 176 字节，每个面板 304 字节，每个图集元素 8 字节 |

首次请求省略 atlas。接收者成功解码后可将 `DecodedFrame::atlas()` 返回的二元组作为下一次的 atlas。丢失缓存时省略 atlas 重新获取全量数据。JS 宿主如无法精确表示 u64，也应省略 atlas。只有可信发布者的已校验数据可以交给 GPU，运行时对象、字体指针及 GPU 设备句柄不跨插件边界传递。

## 诊断和辅助技术

构建帧后发送 `{"view":1,"op":"inspect"}` 读取缓存预算、字体修订号和语义树审计。响应不含输入文本。发送 `{"view":1,"op":"accessibility"}` 读取角色、可访问名称、父节点、屏幕边界、选中和焦点状态。标识符是十进制字符串，避免 JavaScript 丢失 64 位精度。控件值、预编辑和描述不写入审计。仅向可信的同进程宿主开放操作，如 `{"view":1,"op":"assist","node":"123","action":"Focus"}`。调用方须检查 handled 并在下一帧刷新状态。

RHF1 编解码验证横纵带、双向曲线索引和二次曲线数据完整性。原生合成器专用的世界面板、指针覆盖、蒙版和复杂特效仍会返回错误。不可将这种错误当作空帧或验收成功。
