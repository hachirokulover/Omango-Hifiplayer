# Omango-Hifiplayer

**把整张专辑放进曲库，直接从想听的那一首开始。**

Omango-Hifiplayer 是一款用 Rust 编写的 Windows 本地音乐播放器。它能直接播放 DSF、DFF，还能把 SACD ISO 或带 CUE 的整轨音频显示成一首首歌，让你按专辑、演唱者或文件夹查找音乐。日常听歌可以使用系统默认输出，连接 USB DAC 后也能选择 WASAPI 独占或 ASIO。

[下载 Windows x64 版](https://github.com/hachirokulover/Omango-Hifiplayer/releases/latest) · [项目介绍](docs/INTRO.md) · [测试记录](docs/TESTING.md)

![Omango-Hifiplayer 的曲库界面，展示 DSD64 播放、实时声谱图、FFT 大小和音频输出](docs/player.png)

*上图来自运行中的 2.1 版。截图时播放合成的 DSD64 测试音，播放器音量为零，声谱取自调节音量前的信号。*

## 第一次播放

1. 在 [Releases](https://github.com/hachirokulover/Omango-Hifiplayer/releases/latest) 下载文件名以 `Windows-x64.zip` 结尾的压缩包。解压后双击 **Omango-Hifiplayer.exe**。普通使用无需安装 Rust。
2. 点击右上角的 **添加文件夹**，也可以把音乐目录拖进窗口。扫描会在后台进行。
3. 双击曲目播放。单击可以选中，右键可以收藏。点击表头可改变排序。
4. 点击曲库上方的 **全部音乐**，可按专辑、演唱者、文件夹筛选，也能查看收藏和高解析音乐。
5. 左下角选择音频输出，右下角选择播放模式。程序会记住这两项设置。

适用于 Windows 10 / 11 x64。需要可用的 OpenGL 图形驱动和 Windows 媒体组件。中文界面优先使用系统中的微软雅黑。

## 一张整轨专辑怎么听

把 `Album.cue` 和它引用的 `Album.flac` 放在一起，然后添加目录或点击 **导入 CUE / ISO**。原来的音频文件会留在磁盘上，曲库只显示分轨。每一轨都能单独收藏、跳转和循环。删除 CUE 后刷新，已经添加到曲库的文件夹会重新显示整轨。

- 支持一份 CUE 引用多个音频文件。每轨从 `INDEX 01` 开始，到同一文件的下一轨 `INDEX 01` 或文件末尾结束。不会合成额外的静音。
- 如果音频从 WAV 转成了 FLAC，但 CUE 里仍写着 WAV，程序会尝试匹配唯一的同名音频。
- CUE 支持 UTF-8、带字节序标记的 UTF-16、GB18030 和 Shift-JIS。旧标签或曲名显示异常时，在 **标签编码** 中改选对应编码。原标签中已丢失的文字无法还原，损坏的曲名会尽量回退到文件名。

## 播放 DSD 和 SACD ISO

- 把单曲文件 `.dsf`、`.dff` 或 `.dsdiff` 拖进窗口即可试听。要保留在曲库中，添加它所在的目录。支持以 44.1 kHz 为基准的 DSD64、128、256、512，DFF 中的 DST 压缩音频限 DSD64、75 帧/秒。
- 播放整张 SACD 时，点击 **导入 CUE / ISO**，选择未加密的 SACD `.iso`，也可以拖入镜像或添加目录。播放器按镜像目录读取曲名、演唱者、专辑和轨号，双击任意一轨即可播放。无需挂载或提取文件。支持 DSD64 和 DST 压缩的 SACD 音轨。扫描文件夹时会跳过普通数据 ISO。
- 双区镜像优先读取立体声区，避免同一曲目列两次。仅有多声道区时保留原声道，最多六声道。播放器不主动混成立体声，设备和驱动需支持对应输出。
- DSD 经低通滤波后转换为 **88.2 kHz PCM**，底部状态栏会标明转换和输出方式。当前不支持原生 DSD 直通或 DoP。独占或 ASIO 无法打开时，可尝试 WASAPI 共享。

## 看懂左侧声谱图

上方柱状图显示当前频谱，下方显示随时间变化的声谱，最新的一行在底部。横向从低频到高频，采用对数刻度，最高显示到 20 kHz 或采样率的一半。颜色从深蓝到橙色对应 −90 至 0 dBFS。将鼠标移到图上可查看频率和电平估计值。暂停时画面冻结，停止后清空。

在 **FFT 大小** 中选择 512、1024、2048、4096、8192、16384 或 32768。默认 4096，选择后立即生效并保存。观察鼓点可选 1024，分辨相邻低音可试 16384。下方的 Δf 表示频点间距，窗长表示每次分析覆盖的时间。调整 FFT 不改变音频输出。

## 选择输出方式

| 使用场景 | 建议选择 | 特点 |
| --- | --- | --- |
| 听歌时还要接收系统声音 | WASAPI 共享 | Windows 可混音和重采样 |
| 希望播放器单独使用声卡 | WASAPI 独占 | 按解码后的采样率协商，设备需要支持该格式 |
| 声卡或 DAC 提供 ASIO 驱动 | ASIO | 需厂商的 64 位驱动，按解码后的采样率和驱动首选缓冲区输出 |

FLAC、WAV、MP3 使用 Symphonia 解码。M4A、AAC、WMA 使用 Windows Media Foundation，实际支持取决于系统和文件中的编码。封面优先从音乐标签读取，也可在同一目录放置 `cover.jpg`、`folder.png`、`front.jpg`、`album.jpg`、`封面.jpg` 或与音乐文件同名的图片。

内部使用 Float32 PCM。降低音量会改变样本值。切换曲目会重新打开输出设备，暂不保证无缝衔接。当前不支持 APE 或 WV。

## 控制播放

| 模式 | 一首歌结束后 |
| --- | --- |
| 顺序播放 | 播放下一首，末尾停止。CUE 和 SACD ISO 按同一文件内的轨号继续 |
| 列表循环 | 按当前搜索、筛选和排序播放，到末尾回到第一首 |
| 单曲循环 | 重复当前曲目（含 CUE 和 ISO 分轨），仍可手动切歌 |
| 随机播放 | 在当前列表内打乱顺序，一轮内不重复。上一首可回到播放历史 |

| 快捷键 | 操作 |
| --- | --- |
| 空格 / Esc | 播放或暂停 / 停止 |
| Enter | 播放选中的曲目 |
| Ctrl + ← / → | 上一首 / 下一首 |
| Ctrl + M | 切换播放模式 |
| Ctrl + F | 搜索 |
| Ctrl + O / Ctrl + Shift + O | 添加文件夹 / 导入 CUE 或 SACD ISO |
| Ctrl + R | 刷新曲库或取消扫描 |

## 从旧版升级

关闭旧版后运行新版。默认继续使用 `%LOCALAPPDATA%\Omango\library.sqlite3`，保留导入目录、收藏和设置。从 1.3 升级时会重新读取音频标签。从 2.0 升级后会自动扫描已添加目录内的 DSD 文件和 SACD 镜像，按文件大小和修改时间增量更新。程序不会改写音乐文件。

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
