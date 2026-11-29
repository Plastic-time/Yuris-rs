<h1 align="center">yuris-rs</h1>

<p align="center">
  <a href="https://github.com/Plastic-time/yuris-rs/actions/workflows/ci.yml"><img src="https://github.com/Plastic-time/yuris-rs/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="#许可证"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue" alt="许可证：MIT 或 Apache-2.0"></a>
  <img src="https://img.shields.io/badge/rust-1.90%2B-orange" alt="Rust 1.90+">
</p>

<p align="center"><a href="README.md">English</a> | 简体中文</p>

**yuris-rs** 用 Rust 重写 YU-RIS 视觉小说引擎。它读原版游戏的封包和编译好的脚本，用自己的虚拟机运行，画面也自己画。

<table>
  <tr>
    <td align="center" width="50%"><img src="docs/images/neko-nin.webp" alt="用 yuris-rs 运行的猫忍えくすはーと" width="100%"><br><sub>猫忍えくすはーと · YSTB 555</sub></td>
    <td align="center" width="50%"><img src="docs/images/drapri.webp" alt="用 yuris-rs 运行的竜姫ぐーたらいふ" width="100%"><br><sub>竜姫ぐーたらいふ · YSTB 555</sub></td>
  </tr>
  <tr>
    <td align="center" width="50%"><img src="docs/images/erewhon.webp" alt="用 yuris-rs 运行的Erewhon" width="100%"><br><sub>Erewhon · YSTB 481</sub></td>
    <td align="center" width="50%"><img src="docs/images/sacrifice-villains.webp" alt="用 yuris-rs 运行的SACRIFICE VILLAINS" width="100%"><br><sub>SACRIFICE VILLAINS · YSTB 555</sub></td>
  </tr>
  <tr>
    <td align="center" width="50%"><img src="docs/images/fraternite-hd.webp" alt="用 yuris-rs 运行的フラテルニテ HDリマスター" width="100%"><br><sub>フラテルニテ HDリマスター · YSTB 481</sub></td>
    <td align="center" width="50%"><img src="docs/images/four-leaf.webp" alt="用 yuris-rs 运行的Four-leaf" width="100%"><br><sub>Four-leaf · YSTB 247</sub></td>
  </tr>
</table>

<p align="center"><sub>以上画面由 yuris-rs 渲染，图像版权归各权利人所有。</sub></p>

仓库里只有引擎代码，不带任何游戏数据。请用你自己拥有的游戏。

> [!NOTE]
> 这是早期版本。测试过的九部作品都能从标题进到正文。现在还没有声音，也不能存读档，有些图像效果没画出来。想通关还要等，想看进度、拆封包、读脚本，或者一起做，现在就可以。

## 现在能做什么

| 部分 | 状态 | 说明 |
|---|---|---|
| YPF 封包 | 可用 | 列表和解包 |
| YBN 脚本 | 可用 | YSTB 247、290、481、500、555 的反汇编 |
| 文字模式 | 可用 | 在终端里跑剧情，输入编号做选择 |
| 窗口 | 预览 | Windows，鼠标、键盘、60 Hz 节奏 |
| 画面 | 部分 | 背景、立绘、转场、遮罩、文字。描边、模糊和部分滤镜在做 |
| 声音、影片 | 还没有 | |
| 存读档、菜单、设置 | 还没有 | |
| 其他平台 | 还没有 | 封包、脚本、文字模式和无窗口渲染不依赖窗口，预览窗口只有 Windows |

没做完的图像操作会计数，退出时列出来。细目见[画面文档](docs/formats/graphics.md#stubs-and-open-checks)。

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

「正文」指无窗口渲染能跑到第 500 句，每个选项都选第一个。没有哪一部从头到尾通关过，也没有和原版逐像素比过。其中有成人作品。各版本的文件和哈希在 [`docs/games/`](docs/games/)。

## 快速开始

需要 Rust 1.90 或更新。

```sh
git clone https://github.com/Plastic-time/yuris-rs
cd yuris-rs
cargo build --release
```

游戏目录是里面有 `pac/bn.ypf` 或 `pac/ysbin.ypf` 的那一层。

```sh
# 打开窗口（Windows）
cargo run --release --bin yuris -- play "游戏目录"

# 在终端里读剧情
cargo run --release --bin yuris -- run "游戏目录"

# 拆封包、看脚本
cargo run --release --bin yuris -- ypf list "游戏目录/pac/bn.ypf"
cargo run --release --bin yuris -- ybn disasm "游戏目录/pac/bn.ypf"

# 不开窗口，渲染一帧
cargo run --release --bin yuris -- render "游戏目录" --at title --out title.png
```

全部命令见[命令行文档](docs/cli.md)。

## 结构

| crate | 做什么 |
|---|---|
| `yuris-core` | 封包、脚本、命令表、虚拟机。只用标准库，没有 `unsafe` |
| `yuris-host` | 解码图片、合成图层、绘制文字 |
| `yuris-desktop` | Windows 窗口、显示和输入 |
| `yuris-cli` | `yuris` 命令 |

格式和行为都写成文档：[YPF](docs/formats/ypf.md)、[YBN](docs/formats/ybn.md)、[虚拟机](docs/formats/vm.md)、[画面](docs/formats/graphics.md)、[MATH3D](docs/formats/math3d.md)。每条结论标明是观察到的、推出来的，还是猜测，并写明核对过哪些版本。

## 路线

- [x] M0 封包
- [x] M1 脚本
- [x] M2 文字虚拟机
- [ ] **M3 画面和窗口**（正在做）
- [ ] M4 声音和影片
- [ ] M5 存读档、菜单、设置
- [ ] M6 完整通关一部作品

## 参与

最缺的是别的作品的反馈：你手上有 YU-RIS 游戏的话，跑一下，[开个 issue](https://github.com/Plastic-time/yuris-rs/issues/new/choose) 说说走到哪一步。可以附截图，别放露骨的。请不要上传游戏文件或下载链接。改代码见 [CONTRIBUTING.md](CONTRIBUTING.md)。

觉得有用就点个 Star，方便别人找到它。

## 同类项目

别的引擎也有人在用 Rust 重写：[rfvp](https://github.com/xmoezzz/rfvp)（FVP）、[siglus_rs](https://github.com/xmoezzz/siglus_rs)（Siglus、RealLive）、[ethornell-rs](https://github.com/xmoezzz/ethornell-rs)（BGI）、[cmvs-rs](https://github.com/Shizuku-in/cmvs-rs)（CMVS）、[shiinario_rs](https://github.com/asukaminato0721/shiinario_rs)（Shiina Rio）。本项目的分层参考了 cmvs-rs。

测试时拿 [MeguLit](https://github.com/ilynthn/MeguLit) 的 YU-RIS 读取器对照过封包和台词。

## 声明

非官方项目，和 YU-RIS 的作者及任何游戏公司无关。YU-RIS 和各作品名归其权利人所有。

## 许可证

[MIT](LICENSE-MIT) 或 [Apache-2.0](LICENSE-APACHE)，任选其一。
