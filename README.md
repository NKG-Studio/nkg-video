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

<details>
<summary>播放区域与分辨率</summary>

- 视频右键菜单「播放区域与分辨率…」支持分别输入左上、右上、左下、右下四角的 X/Y 纹素坐标和分辨率缩放值，点击「应用并预览」生效，暂停时也可调整。坐标基于旋转后的源视频，以左上为原点、X 向右、Y 向下，使用纹素边界：完整 1920×1080 视频为 `(0,0)`、`(1920,0)`、`(0,1080)`、`(1920,1080)`。四角须围成不交叉的凸四边形，映射到矩形输出；输出宽高按水平/垂直对边的平均长度乘缩放值、四舍五入且最少为 1。比如 800×600 区域输入 0.5 输出 400×300，输入 2 输出 1600×1200。GPU 进行线性光、预乘 Alpha 的双线性重采样，再保持像素宽高比适应窗口；缩放不改变窗口大小。设置按视频独立，仅保留在当前会话，「重置」恢复完整画面与 1 倍。非法坐标、非正倍率、超过 GPU 单边尺寸或 256 MiB 输出纹理限制时不能应用；不会修改文件或降低源视频解码分辨率。

```powershell
# 四角坐标、实际输出尺寸、透明边缘、纹理复用和重置（需要 Direct3D 12）
cargo test region_resampling_pixels_reuse_and_reset -- --ignored --nocapture
```

</details>
