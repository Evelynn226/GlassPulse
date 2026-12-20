# GlassPulse · 桌面性能浮窗

适用于 Windows 11 x64，可作为独立的浮窗放在 RustyFiles Dock 的空白区域。双击 `GlassPulse.exe` 即可运行，设置面板依赖 Microsoft Edge WebView2 Runtime。浮窗使用 Rust、Win32、DirectComposition、DirectWrite 和 rf-glass。关闭面板会释放 WebView，监控继续运行。

## 卸载 LiteMonitor 或迁移到新电脑

**可以单独卸载 LiteMonitor。** GlassPulse 不读取它的文件、接口或进程，IntelMSR 模块和温度采集程序已内嵌。卸载时请保留独立的 **PawnIO** 和 NVIDIA 显卡驱动。若清理工具一并移除了 PawnIO，可用下方安装包恢复。只复制 PawnIOLib.dll 无法安装系统驱动。

在另一台 Windows 11 x64 电脑上，按以下步骤设置。

1. 解压整个便携包。若使用兼容的 Intel CPU 且尚未安装 PawnIO，运行包内的 `Prerequisites\PawnIO_setup.exe`。使用默认的签名驱动和默认目录 `C:\Program Files\PawnIO`，如安装器提示重启，请先重启。已安装可跳过。NVIDIA 显卡数据由显卡驱动提供，设置面板需要 WebView2 运行时。
2. 用当前登录的 Windows 管理员账户正常打开 `GlassPulse.exe`。双击浮窗，进入 **行为与采集 → 温度长期授权 → 启用长期授权**。核对 UAC 所示程序后确认。安装驱动和授权采集是两次不同的操作。
3. 确认界面显示「已启用」且 CPU 封装温度有读数。右键退出，再启动浮窗，温度应自动恢复。需要登录时显示浮窗，可另行勾选「开机静默启动」。

长期授权绑定本机的 Windows 账户。换电脑、重装系统或更换账户后需要重新启用一次。仅复制配置不会迁移授权。若要保留外观，可在两边都退出浮窗后将旧机的 `%LOCALAPPDATA%\GlassPulse\settings.json` 复制到新机同一位置。若屏幕布局变化，可从托盘菜单恢复 Dock 预设位置。

## 快速上手

- **拖动与缩放**　按住浮窗拖到任意显示器，滚轮每格调整 5%。在右键菜单锁定位置和缩放可防止误触。位置按桌面坐标保存。
- **设置**　双击浮窗、单击托盘图标或再次运行程序打开设置。右键可切换始终置顶、恢复 Dock 预设位置、开关全屏隐藏或退出。
- **始终置顶**　默认关闭，普通窗口可盖住浮窗。放在 RustyFiles Dock 上时，建议在右键菜单或“行为与采集”里打开。GlassPulse 会在重叠的 Dock 背景条盖住浮窗时自动恢复层级，无需安装插件。全屏隐藏和锁定位置独立生效。浮窗被遮挡时，从托盘进入设置。
- **文字与布局**　每个指标都能独立改文案和图标。图标框支持 Unicode 符号与表情，清空即隐藏。系统字体、字号、字重、文案颜色和数值颜色可调整。预设参照用户的两行三列截图，过宽时自动缩小。
- **玻璃效果**　磨砂度、折射度、饱和度、染色度、亚克力、边缘光、色调、不透明度和圆角可调。实际光学效果请看桌面浮窗。设置页的预览只模拟部分效果。
- **行为与采集**　默认在同屏前台应用的客户区覆盖整个显示器时隐藏，退出全屏自动恢复。可关闭。开机静默启动默认关闭，开启后写入当前用户的 Windows 登录启动项，登录后只显示浮窗和托盘图标。移动程序前先关闭启动项，再从新位置启用。
- **CPU 温度**　在“行为与采集”中可以选择“仅本次授权”，也可点“启用长期授权”并核对 Windows UAC。未授权、驱动不可用或采集超时会显示“—”。
- **长期授权**　首次启用需要当前登录的管理员账户确认。Windows 计划任务 GlassPulse.Temperature.〔账户 SID〕 只按需运行 Program Files 同名目录里的 GlassPulseReader.exe，不保存密码，不设定时或登录触发器。下次打开浮窗（含静默启动）即可自动读取温度。退出浮窗后采集进程停止，任务保留。
- **撤销**　在“行为与采集 → 温度长期授权”点“撤销授权”，确认 UAC 后移除该账户的计划任务和已安装的采集程序。

## 采集范围

约每秒更新一次。内存和显存指已用容量，按 1024³ 字节换算并沿用截图中的 GB 标签。利用率来自 Windows GetSystemTimes 及 NVIDIA NVML。CPU 读取 Intel 封装温度，需支持封装温度的 Intel CPU 和安装在默认目录的 PawnIO。显卡默认使用 NVML 的第 0 张 NVIDIA 卡。读数精度取决于硬件接口，温度可能仅以整数步进。当前版本未适配 AMD CPU 温度、AMD 或 Intel 显卡采集。

本机验证环境为 Windows 11、Intel Core i5-12400F、NVIDIA RTX 4070 Ti SUPER。独立采集，无需启动 LiteMonitor，也不会修改 RustyFiles。预设位置按参考图顶部空隙的中点计算，Dock 布局变化时请自行拖动。

## 本地数据和图形兼容性

配置保存在 `%LOCALAPPDATA%\GlassPulse\settings.json`，WebView2 数据位于同目录的 WebView 文件夹。移除程序前请先撤销长期授权（如已启用），关闭开机启动并退出浮窗。重置配置时可在退出后将 settings.json 改名备份。

rf-glass 在本机通过 Windows Graphics Capture 或 DXGI 桌面复制采样背景。降级到 DXGI 时浮窗可能不会出现在录屏或截图里。引擎无法使用时会回退到着色背景，关闭玻璃可以减少 GPU 开销。无需向网络上传任何性能或屏幕数据。

## 构建与校验

在含 Rust MSVC x64、Visual Studio C++ Build Tools 和 Windows SDK 的 Windows 环境，从源码根目录执行以下命令。

```powershell
cargo build --release --locked
cargo test --release --locked
cargo clippy --release --locked --no-deps
```

生成文件位于 `target\release\GlassPulse.exe`。首次启动可传入 `--settings` 打开设置，也可传入 `--authorize` 主动请求本次温度授权。也可传入 `--enable-reader` 请求启用长期授权。自启动只传入 `--silent`。

- [rf-glass](https://github.com/gelenmedya/rustyfiles/tree/ef1bb6a6e28c8a36db47745cf823df3bd2cbafc5/crates/rf-glass) 使用指定提交的源码及着色器，保留 MIT 许可证。
- [PawnIO.Modules 0.1.6](https://github.com/namazso/PawnIO.Modules/tree/0.1.6) 的 IntelMSR 签名模块取自 [LibreHardwareMonitor v0.9.6](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/tree/v0.9.6/LibreHardwareMonitorLib/Resources/PawnIo)，对应源码、头文件及 LGPL 许可位于 vendor/pawnio。程序不安装驱动。
- [LiteMonitor](https://github.com/Diorser/LiteMonitor) 用作功能参考。

