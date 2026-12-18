# VODKA 简体中文本地化（zh-CN）

上游：[skuza/vodka](https://git.gtahub.st/skuza/vodka)　基线：`v0.7.7`
这个分支加的是运行时语言包加载与宿主字体渲染；不设 `LARP_LOCALE` 时界面英文与上游逐字一致。

游戏本体不在本仓库内，也不应随本仓库分发。

## 与上游的差异

1. **运行时语言包**：新增 `crates/larp-core/src/locale.rs`，程序启动后按 `LARP_LOCALE` 从 `locales\<code>.txt` 读「英文 = 译文」，缺失条目回退英文。语言包是纯文本，改文案不需要重新编译。
2. **汉字字体渲染**：`crates/larp-gpu/src/overlay/font.rs` 原来只有 95 个手绘 ASCII 点阵，非 ASCII 一律画成空心方框。现在 ASCII 仍走点阵（观感不变），非 ASCII 走 GDI 系统字体（`Microsoft YaHei UI` → `Microsoft YaHei` → `SimHei` → `Segoe UI`），字宽按全角两格排版。
3. **文案接入**：F10 设置面板（含 81 项游戏设置的标题与说明）、操作页键位、提示行、`Preparing pipelines...` 启动进度屏、F9 性能面板的标签与限制行提示，全部改走语言包。
4. **调试开关**（可选）：设 `LARP_OVERLAY_DUMP=<目录>` 会把面板渲染结果按 BMP 落盘，方便没有屏幕时核对字形。

语言包 `locales\zh-CN.txt` 现有 500 余条，覆盖面板、键位、游戏设置项、进度屏与性能面板。

## 使用

把 `locales\zh-CN.txt` 放到 `vodka.exe` 同级的 `locales\` 目录，启动前设环境变量：

```powershell
$env:LARP_LOCALE = 'zh-CN'
```

`LARP_LOCALE` 留空或设 `auto` 时按 `LANG` 猜语言；Windows 上通常没有 `LANG`，所以显式写 `zh-CN` 更可靠。语言包目录也可以用 `LARP_LOCALE_DIR` 指定。

改文案只需编辑 `zh-CN.txt` 并重启游戏，不影响管线缓存。

## 增加别的语言

复制 `locales\zh-CN.txt` 为 `locales\<code>.txt`，改右侧译文，启动时把 `LARP_LOCALE` 设成同样的 `<code>`。右侧可以重排 `{}` 占位符的位置，也可以整段不写 `{}` 把它省掉。

## 编译

与上游一致（Rust + MSVC + Windows SDK，`dxc.exe` 需在 `PATH`）：

```powershell
cargo build -p larp --release
```

注意两点：

- 二进制旁边需要 `D3D12\D3D12Core.dll`，否则启动报 `0x887E0003`。
- 管线缓存的签名包含 `vodka.exe` 整个文件的 blake3。**重新编译就会让缓存失效**，首次启动要重建约十万条管线（8 GB 显存的笔记本显卡约 25–27 分钟，尾部受内存守卫限制会掉到 1–2 线程）。只改语言包不会触发重建。

## 许可

沿用上游的许可与声明，见仓库内 `LICENSE` 等文件。
