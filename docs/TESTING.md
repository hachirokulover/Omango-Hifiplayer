# Omango-Hifiplayer 2.0.0 验证记录

2026-12-13，Windows x64，Rust 1.100.1，GNU 工具链，Release 构建。测试使用临时数据库和合成音频。

| 检查 | 结果 |
| --- | --- |
| 格式与静态检查 | cargo fmt 和 Clippy 通过，启用全部项目特性，警告视为错误 |
| 7 项 Rust 测试 | 全部通过，含 3 项需要额外准备的测试 |
| 24 位 / 96 kHz | 同一段双声道波形分别保存为 WAV 和 FLAC，解码后各 288,000 帧，逐样本结果相同。CUE 截取和轨内跳转与完整解码的对应片段相同 |
| CUE 和旧曲库 | 从旧表升级，保留收藏和模式，直接导入与目录扫描去重，分轨改名后保留收藏，错误时间不覆盖有效记录，移除 CUE 后恢复整轨 |
| 播放队列 | 顺序停止、循环首尾、单曲手动跳过、随机 35 轮、历史回退和前进、单曲与空列表通过 |
| 实际输出 | 系统默认 WASAPI 共享、TOPPING USB DAC 的 WASAPI 独占、Topping USB Audio Device 的 ASIO 均通过 48 kHz 双声道、1% 软件音量的分轨播放、暂停、轨内跳转、恢复、自然结束与停止检查 |
| 曲库 | 10 万条合成记录，读取全部可见 ID 并统计专辑约 33.3 ms。搜索 Track 999 并统计专辑约 20.7 ms，返回 111 项 |
| 界面 | 用独立样例库运行，检查简体中文、日文、英文、封面、CUE 轨号、播放控制和输出选择区域。预览图通过 egui 的截图接口生成 |

曲库数值是一次本机测量，包含数据库统计，不含扫描、从文件读取标签、搜索防抖和界面绘制。音频测试验证程序处理、设备打开与播放状态，不测量模拟输出音质。未逐一验证其他 ASIO 驱动、所有压缩格式或多屏 DPI 配置。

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

设备测试会播放短测试音。默认使用 WASAPI 共享。指定设备时，名称与播放器下拉菜单中的完整名称一致。

```powershell
cargo test --release --locked tests::output -- --ignored --nocapture
$env:OMANGO_OUTPUT = "ASIO · Topping USB Audio Device"
cargo test --release --locked tests::output -- --ignored --nocapture
```
