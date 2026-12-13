# Omango-Hifiplayer 2.1.0 验证记录

2026-12-13，Windows x64，Rust 1.100.1，GNU 工具链，Release 构建。测试使用临时数据库和合成音频。

| 检查 | 结果 |
| --- | --- |
| 格式与静态检查 | cargo fmt 和 Clippy 通过，启用全部项目特性，警告视为错误 |
| 10 项 Rust 测试 | 全部通过，含 4 项需要额外准备的测试 |
| 24 位 / 96 kHz | 同一段双声道波形分别保存为 WAV 和 FLAC，解码后各 288,000 帧，逐样本结果相同。CUE 截取和轨内跳转与完整解码的对应片段相同 |
| CUE 和旧曲库 | 从旧表升级，保留收藏和模式，直接导入与目录扫描去重，分轨改名后保留收藏，错误时间不覆盖有效记录，移除 CUE 后恢复整轨 |
| 播放队列 | 顺序停止、循环首尾、单曲手动跳过、随机 35 轮、历史回退和前进、单曲与空列表通过 |
| 实际输出 | 系统默认 WASAPI 共享、TOPPING USB DAC 的 WASAPI 独占、Topping USB Audio Device 的 ASIO 均通过 48 kHz WAV 和 DSD64 转 88.2 kHz PCM 双声道、1% 软件音量的分轨播放、暂停、轨内跳转、恢复、自然结束与停止检查 |
| DSF 和 DFF | DSD64、128、256、512 的合成 1.2 kHz 双声道信号，两种 DSF 位序和 DFF 的解码结果逐样本一致。覆盖 DSD64 的 DST 容器直存帧、ID3 读取、截断文件和轨内跳转 |
| SACD ISO | 5 个合成镜像共 13 轨。覆盖 DSD、DST、2048 和 2064 字节扇区、双区优先立体声、仅五声道、文字元数据和曲库索引。分别解码每轨和从轨内中点跳转的结果与整张镜像相应片段逐样本一致。普通 ISO 在目录扫描中跳过，直接导入时报告错误 |
| 声谱 | 7 档 FFT 均能识别左右声道反相的 1.5 kHz 测试信号，峰值约 −6.02 dBFS，暂停保持和停止清空通过 |
| 曲库 | 10 万条合成记录，读取全部可见 ID 并统计专辑约 33.3 ms。搜索 Track 999 并统计专辑约 20.4 ms，返回 111 项 |
| 界面 | 用独立样例库运行，检查简体中文、日文、英文、封面、CUE 轨号、实时声谱、FFT 大小、DSD 格式、播放控制和输出选择区域。预览图通过 egui 的截图接口生成 |

曲库数值是一次本机测量，包含数据库统计，不含扫描、从文件读取标签、搜索防抖和界面绘制。音频测试验证程序处理、设备打开与播放状态，不测量模拟输出音质。多声道验证到解码阶段，未连接多声道音响。镜像为小型合成样本，未使用商业 SACD 镜像。未逐一验证其他 ASIO 驱动、所有压缩格式或多屏 DPI 配置。

## 复现

以下命令在项目根目录的 PowerShell 中执行。默认测试不打开音频设备。

```powershell
cargo fmt --check
cargo clippy --release --all-features --all-targets --locked -- -D warnings
cargo test --release --locked
cargo test --release --locked large_library -- --ignored --nocapture
```

无损解码测试使用 Python 生成一对包含相同 PCM 采样的文件。

```powershell
python -m pip install numpy soundfile
python tools/make-fixtures.py target/fixtures
$env:OMANGO_FIXTURES = (Resolve-Path target/fixtures).Path
cargo test --release --locked lossless -- --ignored
```

ISO 测试使用 [scarletbook 1.3.2 的合成镜像](https://github.com/aclater/scarletbook-rs/tree/v1.3.2/corpus/images)。将 `full-text.iso`、`dsd-stereo-mch-2048.iso`、`dst-features-2ch-6ch.iso`、`dsd-5ch-only.iso` 和 `dst-stereo-5ch-2064.iso` 放在同一目录。

```powershell
$env:OMANGO_ISO = (Resolve-Path target/iso-samples).Path
cargo test --release --locked sacd_images -- --ignored --nocapture
```

设备测试会播放短测试音。默认使用 WASAPI 共享。指定设备时，名称与播放器下拉菜单中的完整名称一致。

```powershell
cargo test --release --locked tests::output -- --ignored --nocapture
$env:OMANGO_TEST_DSD = "1"
cargo test --release --locked tests::output -- --ignored --nocapture
$env:OMANGO_OUTPUT = "ASIO · Topping USB Audio Device"
cargo test --release --locked tests::output -- --ignored --nocapture
```

## 格式参考

[DSF 格式规范](https://dsd-guide.com/sites/default/files/white-papers/DSFFileFormatSpec_E.pdf) · [DSDIFF 1.5 格式规范](https://www.sonicstudio.com/pdf/dsd/DSDIFF_1.5_Spec.pdf) · [SACD 读取和 DST 解码库](https://github.com/aclater/scarletbook-rs/tree/v1.3.2)
