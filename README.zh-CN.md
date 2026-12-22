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
> 项目还处于早期阶段。测试过的九部作品都能从标题画面进入正文，Windows 上也有声音了，目前还在试听。YMV 动画已能播放，Windows 上也能播放影片。完整游戏存读档尚未实现，所以暂时没法完整通关。不过想解包、读脚本、关注进度或者参与开发，现在就可以开始。

## 目前进度

| 部分 | 状态 | 说明 |
|---|---|---|
| YPF 封包 | 可用 | 查看列表、解包 |
| YBN 脚本 | 可用 | 支持反汇编 YSTB 247、290、481、500 和 555 |
| 文字模式 | 可用 | 在终端里阅读剧情，输入编号做选择。481/555 的普通变量在调用和任务间保留更新 |
| 窗口 | 预览 | 仅 Windows，支持鼠标和键盘，60 Hz 刷新。字体按日文名列出，非日文的 Windows 上游戏也能找到 |
| 画面 | 部分完成 | 背景、立绘、转场、遮罩、滤镜、3D 图层，以及带描边和阴影的文字。少数冷门参数还没有实现 |
| 声音 | 预览 | 流式解码 WAV 和 Ogg Vorbis，五个 YSTB 版本的声音命令和查询都已支持。Windows 上可以实时播放，也可以用 `render --sound` 导出 WAV。音量、淡入淡出和重采样以 DirectSound 的实测结果为准，实时播放时还会限幅，并在声音被切断时做短暂淡出。目前还在试听 |
| YMV 动画 | 可用 | YSTB 481、500 和 555 的逐帧动画，只解码脚本要显示的帧 |
| 影片 | 预览 | Windows 上可以播放 MPEG-1 和 WMV/WMA，有画面有声音，和原版一样盖在游戏画面上。文字模式和 `render` 按影片的实际时长执行。不支持 MPEG-2。还没有在游戏里实际看过、听过 |
| 存读档、菜单、设置 | 部分完成 | `play` 在 247、290、500 和 481/555 的 mode 0 自动使用所选游戏目录下的 `save`。Windows 的 mode1..3 可用 `--save-engine` 从明确选定的原版 PE 读取存档目录身份，仍可用 `YURIS_SAVE_DIR` 显式覆盖。290 的保存路径使用自己的系统槽。变量 FILE/MEM、类型分组、kind2 LOAD 分组参数和图形宿主的 CPU 位图记录（含五个版本的存档缩略图）已有[限定范围的支持](docs/formats/save.md)。竜姫ぐーたらいふ 启动时会保留各剧本已存的已读标记，重写出的 `kidoku.sd` 和原版记录相同（见[剧本分词器](docs/formats/vm.md#scenario-tokenizer)）。FILEACT 会创建存档目录，并在其中复制和删除存档；各版本支持的操作以原版为准。Windows 桌面游玩时，FILEACT EXEC 会打开网页（包括交给 Internet Explorer 的网页）和游戏目录或存档目录内的文件夹；CPU 位图可导出 BMP、PNG、JPEG 和无损 WebP，JPEG 按原版 libjpeg 6b 的设置编码；有损 WebP 请求也使用无损编码。其他程序和 EXEC2 仍是桩（见[文件操作](docs/formats/vm.md#file-actions)）。支持重写未用索引含残值的 290 存档。555 的 VM 已处理[菜单定义、菜单栏、排队弹出的上下文菜单、命令事件、系统菜单的窗口大小初始化项、限定范围的关闭路由、关闭模式的低 32 位转换、默认关闭确认参数、配置中的应用标题及确认后的鼠标恢复](docs/formats/menus.md)。247 和 290 的 VM 也处理菜单定义、查询、菜单栏和命令事件。Four-leaf 和 えろげー！ 响应 F1 到 F10 之前会读这份菜单状态；两作和原版一样不打开菜单栏。运行时窗口标题和对话框文字在首个零字节处结束。完整游戏恢复、原版帧相位等价、完整确认框交互及设置尚未完成 |
| 其他平台 | 未实现 | 只有预览窗口依赖 Windows，封包、脚本、文字模式和无窗口渲染都不需要它 |

遇到尚未实现的图像操作时，程序会计数，并在退出时列出。详情见[画面文档](docs/formats/graphics.md#stubs-and-open-checks)。

## 测试过的作品

| 作品 | YSTB | 标题 | 正文 |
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

「正文」一栏表示：无窗口渲染时每次都选第一个选项，能够运行到第 500 句。九部作品也都用无窗口渲染各沿一条路线跑到过一个结局。目前还没有人手动完整通关过任何一部。我们拿六部作品的标题画面与原版引擎逐像素比对，五部完全一致，另一部有三个像素相差一级。

竜姫ぐーたらいふ 用同一个固定时钟和同一份输入，从启动开始和原版引擎一起跑：前 2600 个所选台词停顿处，剧本位置、时间、文字和所选变量都和原版一致。这些停顿跨过片头动画，越过第一个选择支（选第一项）。全部 2600 个停顿的画面都比对过：2587 幅逐像素一致，另外 13 幅最多 159 个像素相差一级。这些停点的设备声音尚未比对。任一引擎在第 352 个停顿处存的档，另一引擎都能读，读档后的 21 个停顿也一致。在第一个选择支之后存的档也是这样。列表中包含成人游戏。测试所用版本的文件和哈希见 [`docs/games/`](docs/games/)。

竜姫ぐーたらいふ 还用原版在第 352 个停顿处写出的自动存档，让两边接着跑到第 2700 个停顿。途中经过一个选择支，选了第一项。第 2585–2700 个停顿处，剧本位置、时间、文字和所选变量一致，全部 116 幅取样画面逐像素一致。其中第 2585–2600 个停顿的剧本位置和文字，也与从启动连续跑的那段一致。

后续用几份原版写出的存档接着跑：一份在第一个选择支处写出，一份读档后从第 2880 个停顿开始，还有从第 3421 个停顿起、每段末尾写出的普通存档。这几段续跑到达第 5355 个停顿，也就是这条线结局前的最后一个，连续覆盖第 2585–5355 个取样停顿，共 2771 个。每个停顿的剧本位置、时间、文字和所选变量都一致。画面中 2759 幅 RGB 严格一致，另外 12 幅为近似一致：每幅只有 1 个像素有差异，每个通道最多差一级。具体是哪些见 [`docs/games/drapri.md`](docs/games/drapri.md)。最后一次续跑还放完了片尾曲并回到标题。双方留下的存档文件相同，解开后内容也相同，只有一处存档时间不同。

近似一致要求取样状态全部一致，最多 159 个像素有差异，且每个通道最多差一级。几段续跑的重叠停顿，其剧本位置和文字一致。画面捕获阶段、完整图层状态和设备声音还没有核对。

第 3421–3484 段的 64 个停顿，RGB 和采样状态全部一致。这段原版与 VM 的连续对照也确认了第 3474、3475 处的褐色背景修复。

YSTB 号相同的 YU-RIS 也可能不是同一个版本。命令表大小和测过的同号作品不一样的游戏，会直接报错，不会勉强运行。同是 555 也有两种：声音还在淡出时再次播放，处理不一样。请把游戏的 `.exe` 留在游戏目录里，Yuris-rs 会读取它来判断是哪一种，不会运行它。

YSTB 500 的原版引擎启动默认的渲染器后，主线程的小数只剩 24 位精度。Yuris-rs 对这一版的脚本小数、坐标和旋转也按 24 位舍入，别的版本仍是 53 位。

x86 和 x86-64 平台的 `MATH` 使用硬件 x87 指令，转整数时保留原始宽结果。其他平台使用软件实现。CRT 异常路径仍未全部还原，范围见[数值行为说明](docs/formats/math.md)。

Windows 下 555 版本的存档会记录本地日期和时间。

## 快速开始

需要 Rust 1.90 或更高版本。

```sh
git clone https://github.com/Plastic-time/Yuris-rs
cd Yuris-rs
cargo build --release
```

下面的「游戏目录」指包含 `pac/bn.ypf` 或 `pac/ysbin.ypf` 的文件夹。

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

完整的命令说明见[命令行文档](docs/cli.md)。

Windows 的 `oracle` 回放也可用 `--save-engine` 指定存档目录身份。
用 `YURIS_SAVE_DIR` 指定回放写入的目录，范围见[存档记录](docs/formats/save.md)。

`oracle --complete-checkpoint-round` 保留 WAIT 截点，并另存同一输入轮结束时的画面。
详见[截点阶段](docs/cli.md#checkpoint-phases)。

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
- [x] M3 画面和窗口（已实现，窗口还需要实际上手测试）
- [ ] **M4 声音和影片**（Windows 上已能实时播放声音。试听发现的爆音已修复，并在其中一部作品上复听确认；YMV 动画已能播放；预览窗口已能播放影片；接下来在游戏里实际试看，并试听其他作品）
- [ ] M5 存读档、菜单、设置：555 软件主画布 COPY2 已支持存档缩略图，全屏画布已读取 yscfg 的四种缩放模式，完整恢复尚未完成
- [ ] M6 完整通关一部作品

只有封包资源的目录会保留封包索引顺序，供场景存档使用文件编号。

## 参与贡献

我们最需要的是其他作品的测试反馈。如果你手上有 YU-RIS 引擎的游戏，欢迎试着运行一下，然后[提交 issue](https://github.com/Plastic-time/Yuris-rs/issues/new/choose)，告诉我们能运行到哪一步。可以附上截图，但请不要包含露骨内容，也不要上传游戏文件或发布下载链接。想参与开发的话，请看 [CONTRIBUTING.md](CONTRIBUTING.md)。

如果这个项目对你有帮助，欢迎点个 Star，让更多人看到它。

## 声明

本项目为非官方项目，与 YU-RIS 的作者及任何游戏公司均无关联。YU-RIS 及各作品名称归各自的权利人所有。

## 许可证

本项目采用 [MIT](LICENSE-MIT) 或 [Apache-2.0](LICENSE-APACHE) 双许可证，可任选其一。
