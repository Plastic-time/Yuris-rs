<h1 align="center">Yuris-rs</h1>

<p align="center">
  <a href="https://github.com/Plastic-time/Yuris-rs/actions/workflows/ci.yml"><img src="https://github.com/Plastic-time/Yuris-rs/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="#许可证"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue" alt="许可证：MIT 或 Apache-2.0"></a>
  <img src="https://img.shields.io/badge/rust-1.90%2B-orange" alt="Rust 1.90+">
</p>

<p align="center"><a href="README.md">English</a> | 简体中文</p>

**Yuris-rs** 是用 Rust 重写的 YU-RIS 视觉小说引擎。它直接读取原版游戏的封包和编译后的脚本，在自己的虚拟机里运行，画面和声音也全部由自己处理。

<table>
  <tr>
    <td align="center" width="50%"><img src="docs/images/neko-nin.webp" alt="用 Yuris-rs 运行的猫忍えくすはーと" width="100%"><br><sub>猫忍えくすはーと · YSTB 555</sub></td>
    <td align="center" width="50%"><img src="docs/images/drapri.webp" alt="用 Yuris-rs 运行的竜姫ぐーたらいふ" width="100%"><br><sub>竜姫ぐーたらいふ · YSTB 555</sub></td>
  </tr>
  <tr>
    <td align="center" width="50%"><img src="docs/images/erewhon.webp" alt="用 Yuris-rs 运行的 Erewhon" width="100%"><br><sub>Erewhon · YSTB 481</sub></td>
    <td align="center" width="50%"><img src="docs/images/sacrifice-villains.webp" alt="用 Yuris-rs 运行的 SACRIFICE VILLAINS" width="100%"><br><sub>SACRIFICE VILLAINS · YSTB 555</sub></td>
  </tr>
  <tr>
    <td align="center" width="50%"><img src="docs/images/fraternite-hd.webp" alt="用 Yuris-rs 运行的フラテルニテ HDリマスター" width="100%"><br><sub>フラテルニテ HDリマスター · YSTB 481</sub></td>
    <td align="center" width="50%"><img src="docs/images/four-leaf.webp" alt="用 Yuris-rs 运行的 Four-leaf" width="100%"><br><sub>Four-leaf · YSTB 247</sub></td>
  </tr>
</table>

<p align="center"><sub>以上画面均由 Yuris-rs 渲染，图像版权归原权利人所有。</sub></p>

本仓库只有引擎代码，不含任何游戏数据，请自备正版游戏。

> [!NOTE]
> 测试过的九部作品在 Windows 上都能开窗口玩。每一部都用测试脚本走过存档、读档、改设置，到达一个结局并回到标题。目前还没有人手动完整通关过，所以声音、影片和操作手感还需要真人来试。现在没有编译好的下载，需要自己编译。

## 目前进度

| 部分 | 状态 | 说明 |
|---|---|---|
| 窗口游玩 | Windows 可用 | 支持鼠标、键盘、全屏、历史记录、自动播放和跳过 |
| 存读档和设置 | 可用 | 使用游戏自己的存读档和设置界面，包括快速存档和自动存档，带缩略图。见[存档记录](docs/formats/save.md) |
| 画面 | 可用，有少量缺口 | 背景、立绘、转场、遮罩、滤镜、3D 图层，以及带描边和阴影的文字。少数冷门参数还没有实现 |
| 声音 | Windows 可用 | 支持 WAV 和 Ogg Vorbis，音量、淡入淡出和重采样以 DirectSound 的实测结果为准。目前还在试听 |
| 影片 | Windows 可用 | 支持 MPEG-1 和 WMV/WMA，有画面有声音。不支持 MPEG-2 |
| YMV 动画 | 可用 | YSTB 481、500 和 555 的逐帧动画 |
| 菜单和链接 | 部分完成 | 能打开网页和游戏自己的文件夹。游戏想启动的其他程序一律不运行。见[菜单](docs/formats/menus.md)和[文件操作](docs/formats/vm.md#file-actions) |
| 文字模式 | 可用 | 在终端里阅读剧情，输入编号做选择 |
| 封包和脚本 | 可用 | 列出和解开 YPF 封包，反汇编 YSTB 247、290、481、500 和 555 的 YBN 脚本 |
| 其他平台 | 还没有窗口 | 封包、脚本、文字模式和无窗口渲染都不依赖 Windows |

遇到尚未实现的图像操作时，程序会计数，并在退出时列出。详情见[画面文档](docs/formats/graphics.md#stubs-and-open-checks)。

## 测试过的作品

| 作品 | YSTB | 存读档 | 结局 |
|---|---:|:---:|:---:|
| Four-leaf（2007） | 247 | 能 | 能 |
| えろげー！～Hもゲームも開発三昧～（2010） | 290 | 能 | 能 |
| euphoria（2011） | 500 | 能 | 能 |
| Erewhon | 481 | 能 | 能 |
| Maggot baits（2015） | 481 | 能 | 能 |
| フラテルニテ HDリマスター（2019） | 481 | 能 | 能 |
| 猫忍えくすはーと（2017） | 555 | 能 | 能 |
| 竜姫ぐーたらいふ（2020） | 555 | 能 | 能 |
| SACRIFICE VILLAINS（2023） | 555 | 能 | 能 |

「结局」一栏表示：测试脚本在窗口里到达过一个结局，并回到了标题，途中大多用了跳过。另外，九部作品每个选择支的每个选项，都在无窗口模式下至少走过一次。列表中包含成人游戏。测试所用版本的文件和哈希见 [`docs/games/`](docs/games/)。

### 和原版引擎的对照

竜姫ぐーたらいふ 沿一条路线和原版对照过，从启动一直到结局前的最后一个台词停顿。两边用同一个时钟、同一份输入。前 2600 个停顿之后，用原版写出的存档分段接着对。

- 全部 5355 个停顿处，剧本位置、时间、文字和取样变量都一致。
- 画面逐像素一致，只有 25 幅有肉眼很难看出的差别：最多 159 个像素，每个通道差一级。
- 结局之后，双方留下的存档文件相同，解开后内容也相同，只有一处存档时间不同。
- 在试过的几处，任一引擎存的档，另一引擎都能读。

细节和还没核对的部分见 [`docs/games/drapri.md`](docs/games/drapri.md)，比如设备实际发出的声音。其余八部没有逐句对照过。六部作品的标题画面比对过：五部完全一致，另一部有三个像素相差一级。

### 试其他作品

YSTB 号相同的 YU-RIS 也可能不是同一个版本。命令表大小和测过的同号作品不一样的游戏，会直接报错，不会勉强运行。请把游戏的 `.exe` 留在游戏目录里，Yuris-rs 会读取它来判断是哪个版本，不会运行它。

## 快速开始

需要 Rust 1.90 或更高版本。

```sh
git clone https://github.com/Plastic-time/Yuris-rs
cd Yuris-rs
cargo build --release
```

下面的「游戏目录」指包含 `pac/bn.ypf` 或 `pac/ysbin.ypf` 的文件夹。存档一般写在游戏目录下的 `save` 里，原版也用这个文件夹。想和原版分开的话，把环境变量 `YURIS_SAVE_DIR` 设成别的文件夹。

```sh
# 在窗口中游玩（Windows）
cargo run --release --bin yuris -- play "游戏目录"

# 在窗口中游玩，静音
cargo run --release --bin yuris -- play "游戏目录" --mute

# 在终端里阅读剧情
cargo run --release --bin yuris -- run "游戏目录"

# 查看封包和脚本
cargo run --release --bin yuris -- ypf list "游戏目录/pac/bn.ypf"
cargo run --release --bin yuris -- ybn disasm "游戏目录/pac/bn.ypf"

# 不打开窗口，只渲染一帧
cargo run --release --bin yuris -- render "游戏目录" --at title --out title.png

# 渲染一帧，并把到这一帧为止的声音存成 WAV
cargo run --release --bin yuris -- render "游戏目录" --at line:30 --out scene.png --sound scene.wav
```

完整的命令说明见[命令行文档](docs/cli.md)。有些游戏把存档放在游戏目录之外，要用的 `--save-engine` 也写在那里。

## 项目结构

| crate | 用途 |
|---|---|
| `yuris-core` | 封包、脚本、命令表和虚拟机。只依赖标准库，不使用 `unsafe` |
| `yuris-host` | 图片和音频解码、图层合成、文字绘制 |
| `yuris-desktop` | Windows 上的窗口、显示和输入 |
| `yuris-cli` | `yuris` 命令行程序 |

文件格式和引擎行为都有详细文档：[YPF](docs/formats/ypf.md)、[YBN](docs/formats/ybn.md)、[虚拟机](docs/formats/vm.md)、[画面](docs/formats/graphics.md)、[声音](docs/formats/sound.md)、[YMV](docs/formats/ymv.md)、[MATH3D](docs/formats/math3d.md)。每条结论都注明是直接观察、推导得出还是推测，以及在哪些版本上核对过。

[覆盖表](docs/coverage.md)列出每条命令和每个参数的处理方式，以及和原版引擎对照到了哪一步。

## 路线图

- [x] M0 封包
- [x] M1 脚本
- [x] M2 文字虚拟机
- [x] M3 画面和窗口
- [x] M4 声音和影片（还在试听）
- [x] M5 存读档、菜单、设置
- [ ] **M6 手动完整通关一部作品**

## 参与贡献

我们最需要的是其他作品的测试反馈。如果你手上有 YU-RIS 引擎的游戏，欢迎试着运行一下，然后[提交 issue](https://github.com/Plastic-time/Yuris-rs/issues/new/choose)，告诉我们能运行到哪一步。可以附上截图，但请不要包含露骨内容，也不要上传游戏文件或发布下载链接。想参与开发的话，请看 [CONTRIBUTING.md](CONTRIBUTING.md)。

如果这个项目对你有帮助，欢迎点个 Star，让更多人看到它。

## 声明

本项目为非官方项目，与 YU-RIS 的作者及任何游戏公司均无关联。YU-RIS 及各作品名称归各自的权利人所有。

## 许可证

本项目采用 [MIT](LICENSE-MIT) 或 [Apache-2.0](LICENSE-APACHE) 双许可证，可任选其一。
