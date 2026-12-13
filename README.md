# Omango-Hifiplayer

**把整张专辑放进曲库，直接从想听的那一首开始。**

Omango-Hifiplayer 是一款用 Rust 编写的 Windows 本地音乐播放器。它可以把一份 CUE 和整轨音频显示成一首首歌，让你按专辑、演唱者或文件夹查找音乐。日常听歌可以使用系统默认输出，连接 USB DAC 后也能选择 WASAPI 独占或 ASIO。

[下载 Windows x64 版](https://github.com/hachirokulover/Omango-Hifiplayer/releases/latest) · [项目介绍](docs/INTRO.md) · [测试记录](docs/TESTING.md)

![Omango-Hifiplayer 的曲库界面，展示 CUE 分轨、专辑封面、音频输出和播放模式](docs/player.png)

*上图来自运行中的 2.0 版，曲名和专辑为演示数据。*

## 第一次播放

1. 在 [Releases](https://github.com/hachirokulover/Omango-Hifiplayer/releases/latest) 下载文件名以 `Windows-x64.zip` 结尾的压缩包。解压后双击 **Omango-Hifiplayer.exe**。普通使用无需安装 Rust。
2. 点击右上角的 **添加文件夹**，也可以把音乐目录拖进窗口。扫描会在后台进行。
3. 双击曲目播放。单击可以选中，右键可以收藏。点击表头可改变排序。
4. 左下角选择音频输出，右下角选择播放模式。程序会记住这两项设置。

适用于 Windows 10 / 11 x64。需要可用的 OpenGL 图形驱动和 Windows 媒体组件。中文界面优先使用系统中的微软雅黑。

## 一张整轨专辑怎么听

把 `Album.cue` 和它引用的 `Album.flac` 放在一起，然后添加目录或点击 **导入 CUE**。原来的音频文件会留在磁盘上，曲库只显示分轨。每一轨都能单独收藏、跳转和循环。删除 CUE 后刷新，已经添加到曲库的文件夹会重新显示整轨。

- 支持一份 CUE 引用多个音频文件。每轨从 `INDEX 01` 开始，到同一文件的下一轨 `INDEX 01` 或文件末尾结束。不会合成额外的静音。
- 如果音频从 WAV 转成了 FLAC，但 CUE 里仍写着 WAV，程序会尝试匹配唯一的同名音频。
- CUE 支持 UTF-8、带字节序标记的 UTF-16、GB18030 和 Shift-JIS。旧标签或曲名显示异常时，在 **标签编码** 中改选对应编码。原标签中已丢失的文字无法还原，损坏的曲名会尽量回退到文件名。

## 选择输出方式

| 使用场景 | 建议选择 | 特点 |
| --- | --- | --- |
| 听歌时还要接收系统声音 | WASAPI 共享 | Windows 可混音和重采样 |
| 希望播放器单独使用声卡 | WASAPI 独占 | 按音源采样率协商，设备需要支持该格式 |
| 声卡或 DAC 提供 ASIO 驱动 | ASIO | 需厂商的 64 位驱动，按源采样率和驱动首选缓冲区输出 |

FLAC、WAV、MP3 使用 Symphonia 解码。M4A、AAC、WMA 使用 Windows Media Foundation，实际支持取决于系统和文件中的编码。封面优先从音乐标签读取，也可在同一目录放置 `cover.jpg`、`folder.png`、`front.jpg`、`album.jpg`、`封面.jpg` 或与音乐文件同名的图片。

内部使用 Float32 PCM。降低音量会改变样本值。切换曲目会重新打开输出设备，暂不保证无缝衔接。当前不支持 APE、WV、DSD 或 DoP。

## 控制播放

| 模式 | 一首歌结束后 |
| --- | --- |
| 顺序播放 | 播放下一首，末尾停止。CUE 按同一份文件内的轨号继续 |
| 列表循环 | 按当前搜索、筛选和排序播放，到末尾回到第一首 |
| 单曲循环 | 重复当前曲目或当前 CUE 分轨，仍可手动切歌 |
| 随机播放 | 在当前列表内打乱顺序，一轮内不重复。上一首可回到播放历史 |

| 快捷键 | 操作 |
| --- | --- |
| 空格 / Esc | 播放或暂停 / 停止 |
| Enter | 播放选中的曲目 |
| Ctrl + ← / → | 上一首 / 下一首 |
| Ctrl + M | 切换播放模式 |
| Ctrl + F | 搜索 |
| Ctrl + O / Ctrl + Shift + O | 添加文件夹 / 导入 CUE |
| Ctrl + R | 刷新曲库或取消扫描 |

## 从 Omango 1.3 升级

关闭旧版后运行新版。默认继续使用 `%LOCALAPPDATA%\Omango\library.sqlite3`，保留导入目录、收藏和设置。首次运行会重新读取音频标签，之后按文件大小和修改时间增量扫描。程序不会改写音乐文件。

如需独立曲库，可指定数据目录。此前用过 `--data` 的用户可继续指定原目录。

```powershell
.\Omango-Hifiplayer.exe --data "D:\MusicLibrary\Omango"
```

## 从源码构建

在 Windows x64 安装稳定版 Rust 和对应的链接工具。MSVC 工具链需要 Visual Studio C++ 构建工具与 Windows SDK，GNU 工具链需要 MinGW-w64。实际发布包使用 Rust 1.100.1 和 x86_64-pc-windows-gnu 构建。

```powershell
git clone https://github.com/hachirokulover/Omango-Hifiplayer.git
cd Omango-Hifiplayer
cargo test --release --locked
cargo build --release --locked
.\target\release\omango-hifiplayer.exe
```

SQLite 随依赖编译。ASIO 接口在 Rust 中实现，无需另外下载 ASIO SDK。音频设备、无损样本比对和大曲库测试的运行方法见 [测试记录](docs/TESTING.md)。

## 许可

By KAMIJIN STUDIO · [GPL-3.0-only](LICENSE) · [第三方依赖与许可](THIRD_PARTY_NOTICES.txt)
