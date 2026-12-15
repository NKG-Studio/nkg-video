![Video 概念图：桌面播放器，分屏对照视频，独立播放，逐帧查看](docs/assets/concept.webp)

# NKG Video

Windows 视频播放器，支持多路视频分屏、独立播放、逐帧前进和后退，也能预览透明视频、调整曝光。

## 安装与使用

需要 Windows 10/11 x64 和支持 Direct3D 12 的显卡及驱动。[下载 Windows x64 压缩包](https://github.com/NKG-Studio/nkg-video/releases/latest)，完整解压后运行 `nkg-video.exe`。请保留同目录的 FFmpeg 等依赖文件。

- 按 `Ctrl+O` 打开视频，拖动标签到窗口边缘分屏。点击画面选中要控制的视频。
- 空格播放或暂停，`→` 前进一帧，暂停时按 `←` 后退一帧。按 `F11` 全屏，`Esc` 退出。

从源码启动需要 Rust MSVC 和 Visual Studio C++ Build Tools。在仓库根目录用 PowerShell 运行：

```powershell
./scripts/setup-ffmpeg.ps1
./scripts/setup-ffmpeg-native.ps1
cargo run --release
```
