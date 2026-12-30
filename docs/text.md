# 多语言文字与字体包

`shape_text_styled` 接收逻辑顺序的 UTF-8。段落先按双向级别排序，按字素、书写系统和字体组织连续文本，再用 Rustybuzz 排版。字形的 `cluster` 是原字符串的字节偏移。同一字素可有多个字形。需要指定段落方向时使用 `directional_runs`。断行先取 UAX #14 机会，再根据字素和标点禁则收紧。东南亚文字按簇保护，未提供词典断词。

## Android 符号后备

调用 `install_platform_fallbacks()` 时，首次使用的进程会按系统配置顺序读取 `/system/etc/font_fallback.xml`、`/system/etc/fonts.xml` 和 `/product/etc/fonts_customization.xml` 的常规符号字面。各目录也会探测常见的 Noto 符号文件名。系统拆分的多个符号子集可同时生效。单个配置上限为 1 MiB，新增的符号字面合计最多 12 个、16 MiB，其他窗口复用已加载的字体。缺失或无法解析的候选会被跳过。

应用需要固定的图标字形时，先注册带许可的应用字体，再追加系统后备。验证覆盖时使用 `inspect_coverage`，因为排版得到的非零编号也可能是缺字替代符。

## 添加字体

宿主可以用 `new_empty()` 建立确定的字体集合，通过 `register_font` 传入字体字节。需要系统后备字库时调用 `install_platform_fallbacks()`。桌面默认预设可以在启动前设置环境变量 `RH_TEXT_FONT_PACK` 指向下列格式的 UTF-8 JSON 文件。也可显式调用 `load_font_pack` 并检查返回值。

```json
{
  "locale": "zh-CN",
  "fonts": [
    {
      "name": "Project variable",
      "path": "fonts/MyVariable.ttf",
      "family": "Ui",
      "index": 0,
      "weight": 450,
      "instance": {
        "axes": { "wght": 450 },
        "features": { "liga": 1 },
        "preferred": true,
        "ranges": [[32, 126]]
      }
    },
    {
      "name": "Project icons",
      "path": "fonts/Icons.otf",
      "instance": { "preferred": true, "ranges": [[57344, 63743]], "palette": 0 }
    }
  ]
}
```

文件名相对清单目录。集合中的字面按零起始编号选择，范围为十进制闭区间，空范围允许完整字符表。每包 1 至 256 个字面，每个文件最多 64 MiB，累计最多 256 MiB。无效路径、轴或字体会使整包失败。换字体后使用新的 `font_revision()` 重新布局并丢弃旧纹理。自定义字体授权由项目核对。库不会下载字体或上传文本。

`inspect_coverage` 逐字素返回 UTF-8 区间、命中的字体索引和逐字体探测结果。配合 `font_names()` 可定位范围限制、缺字、变体退回基本字形与分解表情。仅在排障时调用。字体缺少某个序列时无法保证合字，更不能保证所有 Unicode 字符都有图形。

`rasterize_color_rgba` 返回直通 Alpha 的 sRGB 像素及定位信息。COLR v0 与 CPAL 支持逐层矢量绘制。混合字体在 GPU 矢量模式下优先使用该字形已有的平面矢量层。COLR v1 的轮廓、裁剪、变换、三种渐变和图层合成在 CPU 上栅格化，与彩色位图共用宿主 RGBA 纹理路径。超出单字形像素或绘制预算时可能回退。默认 Cargo 功能 `svg` 支持 OpenType SVG 和 SVGZ 的静态几何、局部复用及渐变。禁止外链、脚本、图像、文本和滤镜。解压前后各限 512 KiB，每个字形最多 1,048,576 像素。小字号单色文字仍可使用 `rasterize_hinted_coverage_r8`。

## 可选全球字体包

在有网的准备机运行 `node scripts/font-pack.mjs OUT --download --all`。也可将 `--download` 换成 `--source DIR`，从 [Google Fonts](https://github.com/google/fonts/tree/d50d12f162efc7bde4ce60f64b03949c56c9f317/ofl) 的对应目录读取。省略 `--all` 安装 16 个常用字体，或传入清单内的名称，例如 `NotoSans NotoSansSC NotoColorEmoji`。OUT 必须是新目录。安装器核验固定版本的 162 个可选字面和每份 OFL，随包保留许可证。运行时只需设置 `RH_TEXT_FONT_PACK` 指向 `OUT/pack.json`，无需联网。APK 和 Web 可用 `load_font_pack_with` 从宿主提供的资源加载。包内路径用正斜杠，提供 `sha256` 时在注册前校验。请保留项目自定义图标字体和私用区映射。

`memory_stats()` 输出字体字节、解析缓存项数和排版缓存的逻辑载荷。排版缓存默认 8 MiB，`set_shape_cache_budget(0)` 禁用它，`trim_text_caches()` 用于系统低内存事件。这些数字不含分配器开销、GPU 和宿主。用 `shape_ellipsized` 按字素截短，保留省略号的实际宽度。

## 离线验收

* `RH_TEXT_WORLD` 指向完整 162 个字体的 `OUT/pack.json`。

在 Windows 安装多语种补充字体后设置以下变量，运行 `node scripts/test-text.mjs`。脚本验证语料摘要，运行工作区和包括外部样本在内的全部文字测试。缺少必需的样本会失败。数据和字体不随仓库分发。

* `RH_TEXT_UCD` 目录下放置 [GraphemeBreakTest 17](https://www.unicode.org/Public/17.0.0/ucd/auxiliary/GraphemeBreakTest.txt)、[LineBreakTest 15](https://www.unicode.org/Public/15.0.0/ucd/auxiliary/LineBreakTest.txt)、[BidiTest 16](https://www.unicode.org/Public/16.0.0/ucd/BidiTest.txt) 和 [BidiCharacterTest 16](https://www.unicode.org/Public/16.0.0/ucd/BidiCharacterTest.txt)。版本对应各自依赖的数据表。断行采用数字表达式定制规则。
* `RH_TEXT_COLOR_STRIKE` 指向 [Noto Color Emoji 固定样本](https://github.com/googlefonts/noto-emoji/blob/3f09871afd5de7289104b2feb6192f5c196af32a/2D/fonts/NotoColorEmoji.ttf)。
* `RH_TEXT_COLR_V1` 指向 [Noto COLRv1 固定样本](https://github.com/googlefonts/noto-emoji/blob/3f09871afd5de7289104b2feb6192f5c196af32a/2D/fonts/Noto-COLRv1.ttf)。可选的 `RH_TEXT_DIAGNOSTICS` 指向已创建的诊断目录，用于保存原始 RGBA 样本。
* `RH_TEST_CJK_TTC` 指向 Android 的 NotoSansCJK-Regular.ttc，`RH_TEST_FONT_PRESETS` 指向编辑器预设字体目录。

## 国旗后备字库

系统字体缺少完整旗帜序列时，平台后备集合还包含未修改的 [Google Noto Color Emoji Flags](https://github.com/googlefonts/noto-emoji/blob/3f09871afd5de7289104b2feb6192f5c196af32a/2D/fonts/NotoColorEmoji-flagsonly.ttf)。版权和授权元数据保留在字体中，[随附的 SIL OFL 1.1](../modules/rh_text/src/NotoColorEmoji-LICENSE.txt) 也可由宿主通过 `NOTO_FLAGS_LICENSE` 读取。字体的 SHA-256 为 `6d3b266ee9631119cd6fea9eea7ea2226874a441532e18908c5b839322f3c5dd`。
