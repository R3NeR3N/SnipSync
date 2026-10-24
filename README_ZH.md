<div align="center">

<h1>✂ SnipSync</h1>
<p><strong>自动完成静音剪切、AI 字幕和按说话人区分的文字稿的 Windows 应用，并导出可直接导入剪辑软件的时间线</strong></p>

[![Python](https://img.shields.io/badge/Python-3.10%2B-3776AB?style=for-the-badge&logo=python&logoColor=white)](https://www.python.org/)
[![CustomTkinter](https://img.shields.io/badge/GUI-CustomTkinter-6C63FF?style=for-the-badge)](https://github.com/TomSchimansky/CustomTkinter)
[![faster-whisper](https://img.shields.io/badge/AI-faster--whisper-00A67E?style=for-the-badge)](https://github.com/SYSTRAN/faster-whisper)
[![auto-editor](https://img.shields.io/badge/Engine-auto--editor-FF6B6B?style=for-the-badge)](https://github.com/WyattBlue/auto-editor)
[![License](https://img.shields.io/badge/License-MIT-yellow?style=for-the-badge)](LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows-0078D4?style=for-the-badge&logo=windows&logoColor=white)](https://www.microsoft.com/windows)
[![Version](https://img.shields.io/badge/Version-v0.3.0-success?style=for-the-badge)](https://github.com/R3NeR3N/SnipSync/releases/latest)

[English](README.md) | [日本語](README_JA.md) | [简体中文](README_ZH.md) | [한국어](README_KO.md)

</div>

---

**目录**

- [关于 SnipSync](#关于-snipsync)
- [✨ 主要特性](#-主要特性)
  - [支持的导出格式](#支持的导出格式)
  - [支持的输入格式](#支持的输入格式)
- [🚀 安装](#-安装)
  - [方式 A：直接运行已构建的 EXE（推荐）](#方式-a直接运行已构建的-exe推荐)
  - [方式 B：从源码运行](#方式-b从源码运行)
  - [方式 C：自行构建 EXE（PyInstaller）](#方式-c自行构建-exepyinstaller)
- [⚙️ 使用指南](#%EF%B8%8F-使用指南)
  - [快速开始](#快速开始)
  - [设置项](#设置项)
  - [常见用法](#常见用法)
  - [导入剪辑软件](#导入剪辑软件)
  - [说明](#说明)
- [🖥️ 系统要求](#%EF%B8%8F-系统要求)
  - [运行环境（EXE 用户）](#运行环境exe-用户)
  - [开发环境（源码用户）](#开发环境源码用户)
- [📜 开源协议 (License)](#-开源协议-license)

---

## 关于 SnipSync

**SnipSync** 是一款适用于 Windows 的独立桌面应用程序，旨在自动处理视频剪辑中最繁琐的部分。**不仅支持视频，也支持音频文件（录音）。** 只需将视频或音频素材拖入，SnipSync 将：

1. **自动检测并移除静音片段** — 使用可配置的音频阈值，由 `auto-editor` 驱动。
2. **导出可直接导入的实时时间线** — 以您选择的格式（.fcpxml 或 .xml）导出，无需渲染。
3. **生成完美同步的字幕文件 (.srt)** — 使用内置的 AI 转录引擎 `faster-whisper`。

由于字幕管道是在**已剪辑**的音频（而不是原始素材）上运行转录，因此 `.srt` 文件中的时间码始终与导出的时间线完美同步，这彻底解决了困扰大多数同类工具的音画不同步问题。

**自动处理之后，也能手动微调。** 在波形上拖动或输入时间来选择一段，然后删除或加速。在字幕确认窗口中删除字幕时，还可以同时裁掉这一段的视频和音频，并重写字幕和时间线。保存的编辑之后可以重新打开继续。

> 🔒 **您的录音和录像不会离开本机。** 静音剪辑、语音转文字和说话人分离全部在本机运行。AI 模型下载一次之后，**无需联网**即可编辑视频和音频。仅有的网络访问是首次下载模型和 GPU 组件，以及每天一次的更新检查（可以关闭）；视频和音频数据不会被上传。唯一的例外是：使用 Polish 的“Files to paste”后，由您自己把文字粘贴到聊天服务中时，这些文字会发送给该服务。

无需安装 Python 环境。SnipSync 作为单个 `.exe` 文件发布，开箱即用。

**也适合整理会议纪要。** 把 Zoom、Teams 或现场录下的会议音频交给它，它会把去掉静音后的音频按说话人分开转写，并导出为 `.txt` 或 `.md`。说话人可以改成「山田」「佐藤」这样的名字，导出的文字可直接作为会议纪要的初稿。只有音频文件（没有视频）也能处理。转写和说话人分离仍会有错误，请在字幕确认窗口中修改后再保存。

---

## ✨ 主要特性

| 特性 | 详情 |
|---|---|
| 🔇 **自动静音剪辑** | 自动检测并移除任何视频或音频中的无音部分 |
| 🎙 **语音检测剪切** | 可选音量阈值或语音检测（Silero VAD）；也可将静音加速而不是剪掉 |
| 🎬 **NLE 时间线导出** | 导出适用于 DaVinci Resolve, Final Cut Pro, 以及 Premiere Pro 的时间线 |
| 📝 **AI 字幕生成** | 使用 `faster-whisper` 生成 `.srt` 文件 — 时间码零偏移 |
| 📁 **拖放支持** | 只需将视频或音频文件（可多个，也可整个文件夹）拖到应用程序窗口中即可 |
| 🧩 **批量与音频文件** | 支持多个文件／文件夹；支持纯音频输入和导出剪切后的媒体 |
| 🔒 **离线·不外传** | 录音和录像绝不会发送到任何在线服务；下载模型之后无需联网 |
| 〰 **波形预览** | 处理前即可看到哪些部分会被剪掉；时间方向和波形高度可分别放大、缩小 |
| ✋ **手动剪切与加速** | 在波形上拖动，或输入开始和结束时间来选择区间，再删除或加速。区间会叠加在自动剪切之上，立即显示 |
| 🈶 **易读字幕** | 日语按词组换行（BudouX）、术语表、可选说话人分离 |
| ✂ **删除字幕的同时裁掉素材** | 在字幕确认窗口删除字幕时，可同时裁掉对应的视频和音频，并重写字幕和时间线 |
| 📄 **字幕全文导出** | 可预览并保存为 `.txt` / `.md` / `.srt` |
| 🧹 **文字稿润色（LLM）** | 用本机上的 LLM（文字不离开本机），或用可粘贴到聊天中的文件，补充标点并修正明显的听错 |
| 🔁 **继续编辑** | 重新打开已保存的编辑会话（`<名称>.snipsync.json`），说话人名称、修改标记、原视频和手动区间都会恢复 |
| 📍 **时间线标记** | 可选添加剪切点／说话人切换／字幕开头标记（已在 DaVinci Resolve 21 中确认；Premiere Pro、Final Cut Pro 尚未验证） |
| 🤖 **AI 模型选择** | 可按速度和精度，在 `tiny` / `base` / `small` / `medium` / `large-v3-turbo` / `large-v3` 中选择。另有日语专用的 `kotoba-whisper`（实验性）和仅限英语的 `distil-large-v3` |
| ⚙️ **精细控制** | 支持调节音量阈值 (%) 和静音边距 (秒) |
| 🌐 **多语言 UI** | 运行时支持英语、日语界面的自由切换 |
| 📦 **零配置** | 单个 `.exe` 文件发布 — 免安装 Python 及任何依赖包 |

### 支持的导出格式

| 格式 | 目标应用程序 | 文件扩展名 |
|---|---|---|
| `resolve` | DaVinci Resolve | `.fcpxml` |
| `final-cut-pro` | Final Cut Pro | `.fcpxml` |
| `premiere` | Adobe Premiere Pro | `.xml` |

### 支持的输入格式

| 视频文件 | 音频文件 |
|---|---|
| `.mp4` | `.wav` |
| `.mov` | `.mp3` |
| `.avi` | `.m4a` |
| `.mkv` | `.flac` |
| `.wmv` | `.aac` |
| `.flv` | `.ogg` |
| `.webm` | `.opus` |
| `.m4v` | `.wma` |

---

## 🚀 安装

### 方式 A：直接运行已构建的 EXE（推荐）

> 无需安装 Python、FFmpeg 或其他任何软件。

1. 从 [Releases](https://github.com/R3NeR3N/SnipSync/releases/latest) 页面下载 `SnipSync.exe`。
2. 放在电脑上的任意位置（例如桌面）。
3. 双击 `SnipSync.exe` 启动。

**首次下载**（需联网，仅一次）：

| 内容 | 时机 | 大小 |
|---|---|---|
| Whisper 模型 | 首次用该模型生成字幕时 | `tiny` 0.08GB · `base` 0.15GB · `small` 0.49GB · `medium` 1.5GB · `large-v3-turbo` 1.6GB · `large-v3` 3.1GB · `distil-large-v3` 1.5GB · `kotoba-whisper` 1.5GB |
| 说话人分离模型 | 首次开启 **分离说话人** 时 | 约 35MB |
| GPU 组件（cuBLAS、cuDNN） | 开启 **Use the GPU** 并开始处理，且允许下载时（仅限 NVIDIA GPU） | 约 1.4GB（解压后约 2.1GB） |

> **💡 保存位置与删除方法**
> - Whisper 模型：`C:\Users\<用户名>\.cache\huggingface\hub`
> - kotoba-whisper、说话人分离模型、预设：`%APPDATA%\SnipSync`
> - GPU 组件：`%APPDATA%\SnipSync\cuda`（可用 **Use the GPU** 旁边的 **Parts folder** 按钮打开）
>
> 删除 `SnipSync.exe` 不会删除这些文件。如需释放磁盘空间，请手动删除上述文件夹。
>
> GPU 组件是 SnipSync 专用的副本，没有装进 Windows 或其他应用，所以**删除也没有问题**，不会影响其他应用。下次使用 GPU 时，SnipSync 会再次询问是否下载（使用 CPU 则不需要这些组件）。

**更新检查：** 每天启动时检查一次：向 GitHub 询问是否有新版本，向 Hugging Face 询问已下载的 Whisper 模型是否有变化。发现更新时会打开 **Updates** 窗口，在你按下其中的按钮之前不会替换任何内容。可在右上角的 **Updates** 按钮里关闭检查，或用 **Check now** 手动检查。发出的只是 GitHub 和 Hugging Face 的普通请求，不会发送你的文件或设置。SnipSync 本体取自 GitHub 官方发布，仅在 SHA-256 一致时才会安装。更新模型后，旧版本仍保留在磁盘上。

---

### 方式 B：从源码运行

#### 前提

- Windows 10 / 11（64 位）
- [Python](https://www.python.org/downloads/) 3.10 或更高版本（安装时请勾选 **Add python.exe to PATH**）
- [Git](https://git-scm.com/downloads)（或从 GitHub 下载仓库 ZIP 并解压）
- **不需要** FFmpeg。

#### 步骤（PowerShell 或命令提示符）

```bash
git clone https://github.com/R3NeR3N/SnipSync.git
cd SnipSync
python -m venv .venv
.venv\Scripts\python.exe -m pip install -e .
.venv\Scripts\python.exe -m snipsync
```

`python -m venv .venv` 会在 `SnipSync` 文件夹内创建独立环境，不会向系统全局安装任何东西。要清除时，删除 `.venv` 文件夹即可。

首次处理文件时，SnipSync 会从官方 GitHub Release 下载 auto-editor 31.7.2（约 45MB），校验 SHA-256 后再使用。

---

### 方式 C：自行构建 EXE（PyInstaller）

完成上述步骤后，在同一个 `SnipSync` 文件夹中运行：

```bash
.venv\Scripts\python.exe -m pip install -e ".[build]"
.venv\Scripts\python.exe scripts\fetch_auto_editor.py
.venv\Scripts\python.exe -m PyInstaller build\app.spec
```

`fetch_auto_editor.py` 会下载要内置到 EXE 的 auto-editor（已校验 SHA-256）。输出文件为 `dist\SnipSync.exe`。

**EXE（或源码运行）是不是最新的？** 开发期间版本号（`0.3.0`）不会变化。因此在自己电脑上构建的 EXE，会在标题栏的版本号旁，显示由源码内容算出的 ID，形如 `v0.3.0 · dev 1a2b3c4`；鼠标悬停可看到提交、是否有未提交的修改以及生成时间。修改源码并重新构建后 ID 会变化；若没有变化，说明打开的是旧的 EXE。从源码运行时，每次启动都会计算 ID。该 ID 不会提交，GitHub Actions 构建的发布版 EXE 也没有（标题栏只显示 `v0.3.0`）。

---

## ⚙️ 使用指南

### 快速开始

```mermaid
flowchart LR
    A["① 拖入文件<br/>(视频 / 音频 / 文件夹)"] --> B["② 确认设置"] --> C["③ 点击 ▶ Start Processing"] --> D["④ 导入剪辑软件"]
```

> 截图使用的是由两个合成语音组成的简短示例录音。应用界面支持日语和英语（右上角 **Language** 菜单切换），截图为英语界面，下文括号内为界面上的英文名称。

#### 1. 主界面

<p align="center"><img src="docs/images/main_en.png" width="640" alt="带编号标注的 SnipSync 主界面"></p>

| # | 位置 | 说明 |
|:-:|---|---|
| ① | 选择文件（Choose files）/ 清除（Clear） | 也可以把视频/音频文件（多个或整个文件夹）拖到波形上。**Choose files…** 用来选择文件。选择多个文件时，可用名称栏中的列表切换显示在波形上的文件 |
| ② | 波形 | 处理*之前*就能看到哪些部分会被剪掉。**红色**为删除，**蓝色**为加速，灰色为保留。点击波形可把播放位置移到那里。拖动选择一段，可做手动剪切或加速；下方的按钮可放大、缩小 |
| ③ | 播放 | Previous cut / Play / Next cut，以及播放速度（0.5×〜4×）。处理前就能听到剪切后的效果 |
| ④ | 时长与缩短率 | 处理前 → 处理后的时长、缩短比例、剪切次数。修改设置后，请点击 **Preview again** |
| ⑤ | 设置标签页 | **Cut**（方式、阈值、余量、静音处理）、**Subtitles**（AI 模型、说话人等）、**Export**（格式、保存位置等） |
| ⑥ | 预设（Preset） | 保存整套设置，之后可以调用 |
| ⑦ | **Start processing** | 执行全部处理。**Stop** 可中断 |
| ⑧ | Open output folder / Review subtitles | 处理完成后可以点击 |
| ⑨ | 日志（Log） | 显示处理进度。**Save log…** 可把当前日志保存为文本文件（开头带有版本和时间，方便附在问题反馈中）。上下拖动日志区上方的细条，可以调整日志区的高度（向上拖动变高，向下拖动变矮；窗口大小不变，日志区变高时，上方波形和设置区的下半部分会被遮住；双击恢复原状；拖动期间移动的是屏幕的图像，因此保持流畅） |

**选择多个文件时：** 文件名栏会变成切换列表（`1 / 2   名称.mp4`）。在列表中选中的文件，会显示在波形、时长和播放中。手动剪切与加速按文件分别记住，切换后再切回来仍然保留。按下 **Start processing** 后，会从上到下处理列表中的全部文件，每个文件使用各自的手动区间和相同的设置。处理过程中不能切换。重新选择文件会清除手动区间。

<p align="center"><img src="docs/images/files_en.png" width="640" alt="选择多个文件时的文件名栏：用列表切换显示在波形上的文件"></p>

**忙碌时：** 处理中、计算波形和剪切、准备播放时，部分按钮无法按下（显示为暗色）。此时文件名旁会用橙色显示原因，光标变成沙漏。按下无法按的按钮，会在同一位置显示几秒原因。

Subtitles 和 Export 标签页如下。

<p align="center"><img src="docs/images/tab_subs_en.png" width="640" alt="Subtitles 标签页"></p>

<p align="center"><img src="docs/images/tab_export_en.png" width="640" alt="Export 标签页"></p>

#### 2. 点击开始并查看日志

<p align="center"><img src="docs/images/result_en.png" width="640" alt="处理完成后的主界面（显示日志）"></p>

底部的 **Log**（日志）会依次显示剪切、语音识别（含识别出的文字）、说话人分离以及写出的文件。处理完成后，可点击 **Open output folder** 打开输出位置。

输出文件保存在输入文件所在文件夹（或你指定的文件夹）。开启**每次处理都建一个日期文件夹**（默认开启）时，会在其中建一个 `日期_模型名` 文件夹（例如 `2026-10-04_190357_large-v3`），所有文件都放进去。文件在两个时间点生成。

**① 点击 **Start processing** 后，处理进行期间生成的文件**

| 文件 | 内容 |
|---|---|
| `<名称>_snipsynced.fcpxml` / `.xml` | 剪切后的时间线，剪切完成时生成。多音轨视频选择 `.fcpxml` 时，还会生成存放提取音频的 `<名称>_tracks` 文件夹（请保持在 `.fcpxml` 旁边） |
| `<名称>_snipsynced.mp4` / `.mov` / `.mkv` / `.wav` … | 导出格式为 *Video / audio* 时，剪切后的视频或音频 |
| `<名称>_temp_audio.wav` 等工作文件 | 仅在生成字幕期间存在，处理结束后自动删除 |

**② 在字幕确认窗口点击 **Save** 时生成的文件**

**Review before saving** 开启（默认）时，处理会停在字幕确认窗口。此时还没有字幕文件。点击 **Save** 后，会**按你修改后的内容**一次性写出下列文件。

| 文件 | 内容 |
|---|---|
| `<名称>.srt` | 字幕，已反映说话人名称（可关闭）和每行的换行 |
| `<名称>.txt` | 完整文字稿，仅在勾选 *.txt transcript* 时生成。是否带时间，取决于窗口中的 *Include timestamps* 开关 |
| `<名称>.md` | 带标题的完整文字稿，仅在勾选 *.md transcript* 时生成 |

- 窗口底部会显示 "Saves to: …"。*Save as…* 只把当前显示的格式写到你选的位置。
- 不保存就关闭，则不会生成字幕文件（时间线或媒体在 ① 时已经存在）。
- 关闭窗口后，处理会继续。处理完最后一个文件时，主窗口的日志会显示 "Processing finished"。
- 关闭 **Review before saving** 后，字幕文件在 ① 时生成。之后仍可用 **Review subtitles** 重新打开、修改并再次保存（覆盖同一文件）。
- 说话人切换标记（开启标记选项时）会在保存字幕后立即添加，使用**你修改后的说话人和说话人名称**。剪切点标记在 ① 时已经写入时间线。不保存就关闭，则不会添加说话人切换标记。关闭 **Review before saving** 时，则根据 ① 时的字幕生成。（对于 Resolve，则改为重写 `_markers.edl`，见下方说明）
- 说话人名称可以用窗口底部的 *Show speaker names* 开关打开或关闭。关闭后，保存、复制和预览的 `.srt` / `.txt` / `.md` 中不再带 `说话人1：`，只保留正文。默认开启。没有任何说话人时，开关不可用。不影响说话人切换标记。

#### 3.（可选）查看哪些部分会被剪掉 — 波形

<p align="center"><img src="docs/images/waveform_en.png" width="760" alt="用颜色标出将被剪掉部分的波形"></p>

| # | 显示内容 |
|:-:|---|
| ① | 处理前 → 处理后的时长、缩短比例、剪切次数 |
| ② | 颜色说明（保留 / 删除 / 加速） |
| ③ | **Preview again** — 修改剪切设置后点击，重新计算 |
| ④ | 播放、跳到上一个/下一个剪切点、播放速度 |
| ⑤ | 波形上方的色条：**红色** = 删除，**蓝色** = 加速，灰色 = 保留 |
| ⑥ | 放大、缩小：**Time** 和 **Wave size** 按钮、**All**、滚动条 |
| ⑦ | 手动剪切：拖动选择一段（或按 **Enter times**），再按 **Cut it** / **Speed up N x** |

**放大波形：** **Time** 按钮（或在波形上滚动鼠标滚轮）可沿时间轴放大、缩小，最小到 0.5 秒；光标下的位置保持不动。放大时，Shift + 滚轮或滚动条可左右移动，**All** 显示全部。**Wave size**（或 Ctrl + 滚轮）可加高波形，便于看到小声音。放大不会改变剪切结果。 播放时，放大状态下的播放位置到达显示范围的中央后，会固定在中央，波形在后面滚动。如果你自己缩放或滚动时间轴，则在下次开始播放之前不再跟随（调整波形大小不会中断跟随）。

**用数值指定区间：** 按 **Enter times**（从播放位置开始一段 5 秒的区间），或先拖选一段，再以 `90`、`1:30`、`1:30.25`、`0:01:30.250` 的形式输入 **From** 和 **To**，按 Enter 确认。无法识别的值，或不晚于开始的结束时间，会恢复为之前的区间。超出视频长度的部分会被限制在视频长度内。

**手动剪切与加速：** 在波形上拖动选择一段，然后按 **Cut it**（删除）或 **Speed up N x**（N 为 Cut 标签页的倍率）。该区间会叠加在自动剪切之上，并立即显示在波形上，可以播放确认。**Manual edits: N…** 可查看清单并逐条取消。删除一定会被剪掉；加速只作用于保留的部分。按文件分别记住（重新选择文件会清除），点击开始后，也会反映到该文件的时间线、字幕时间和编辑会话中。加速的部分，生成字幕用的音频也会加速，倍率过高时识别结果可能不稳定。

<p align="center"><img src="docs/images/manual_en.gif" width="760" alt="手动剪切与加速：选择区间，用数值修改开始和结束，删除（红色），另一段加速（蓝色），放大时间和波形高度，打开手动编辑清单"></p>

1. 在波形上拖动，或输入时间范围，即可删除或加速该部分
2. 选中区间后，开始和结束时间会以数字显示
3. 修改数字即可精确设定区间
4. 删除的区间会变成红色
5. 加速的区间会变成蓝色
6. 时间轴和波形高度可分别放大、缩小

**Manual edits: N…** 会列出你设定的区间，可逐条取消。

<p align="center"><img src="docs/images/manual_list_en.png" width="420" alt="手动编辑清单：每个区间的类型、开始、结束和长度，可逐条取消"></p>

#### 4.（可选）确认并修改字幕 — 字幕确认·编辑窗口

<p align="center"><img src="docs/images/editor_en.png" width="640" alt="带编号标注的字幕确认·编辑窗口"></p>

| # | 可以做什么 |
|:-:|---|
| ① | 字幕列表。选中一行即可在下方修改。按住 Shift 或 Ctrl 可选多行，一起修改。修改过的行会有标记 |
| ② | 撤销 / 重做。所有编辑都可以撤销 |
| ③ | 切换显示：编辑，或原样预览 `.txt` / `.md` / `.srt` 将写入的内容 |
| ④ | 修改所选字幕的文字 |
| ⑤ | 更改说话人（对所有选中行生效），并输入“山田”这样的说话人名称 |
| ⑥ | 在光标处拆分、与下一条字幕合并、恢复原样、删除 |
| ⑦ | **Include timestamps**（`.txt` / `.md`）和 **Show speaker names**。会改变保存和复制的内容 |
| ⑧ | **Save**。旁边有 **Save as…**、**Copy**、**Open…** |

- **Speakers 标签页：** 列出每位说话人的发言时长、字幕条数和占比。说话人分离有时会把一个人拆成几十个标签。选中属于同一个人的标签后点 **Merge**，即可合并为一位说话人；**Listen** 会在主窗口播放该说话人最长的一条字幕，方便确认是谁的声音；**Set name** 可以命名。另有两个自动整理功能：把总时长很短的标签（默认不足 30 秒），以及夹在同一说话人两段发言之间的短句，归并到时间上最近的说话人；应用前会先显示合并后还剩多少位说话人。**Renumber** 按发言时长重新编号。每一步都可以撤销。

<p align="center"><img src="docs/images/editor_speakers_en.png" width="640" alt="Speakers 标签页：每位说话人的发言时长、条数和占比"></p>

- **点击时间**（列表中的时间，或文本框上方的时间），主窗口的预览会从该字幕开头播放。需要在主窗口中选好视频并显示出剪切图。多个文件时，会用该字幕所属文件的波形播放；若主窗口显示的是其他文件的波形，则会切换到该文件的波形（计算完成后请再点一次）。
- **处理了多个文件时：** 字幕确认窗口上方会出现 **File** 列表（`2 / 3   名称.mp4`）。选择后会打开该文件的字幕，主窗口的波形和播放也切换到同一个文件。有未保存的修改时，会先确认。每个文件的编辑内容（说话人名称、修改标记）在切换后仍会保留。
- **字幕窗口打开期间，主窗口中手动的剪切·变速也会反映到字幕时间上。** 字幕时间是剪切之后的时间，所以添加、删除或修改手动剪切·变速，同一句台词的时间就会变化。在字幕窗口打开的状态下，在主窗口的波形上修改手动区间，字幕时间会重新计算（窗口显示“尚未保存”）。保存（处理过程中的确认窗口则是关闭）时，时间线也会按相同区间重写。包含在剪切内的字幕会被移除并显示数量。导出剪切后的视频·音频本身时（已导出）以及缺少区间信息的旧会话无法反映（重新处理即可）。
- **处理过程中打开的确认窗口**（“保存前确认”）上方不显示列表，而是显示 **处理中的文件 1 / 3  名称.mp4**，且不能切换文件。File 列表出现在处理结束后的“Review / edit subtitles”中。
- **删除字幕的同时，裁掉对应的视频和音频：**在字幕下方打开 **When deleting, also cut the video/audio**（删除时同时裁掉视频和音频），再删除字幕，该字幕的区间（前后各加上 **余量**，默认 0.1 秒）就会被标上裁剪标记；主窗口打开了同一个视频时，裁剪图上也会显示。撤销会一并取消标记。**保存** 会先确认，然后重新对齐字幕时间并保存，同时在原位置覆盖时间线。**另存为…** 会用新名称写出字幕和时间线（`<名称>_snipsynced.<扩展名>`），原文件保持不变。时间线重写失败时会记住这一点，下次保存时重试。字幕仍在等待保存前确认时、以及导出本身是视频或音频文件时，不能使用。

<p align="center"><img src="docs/images/cut_en.gif" width="640" alt="删除字幕的同时裁掉素材：选中字幕，打开开关并删除，在剪切图上看到标记，保存后重写时间线"></p>

1. 选中想删除的字幕
2. 打开 “When deleting, also cut the video/audio”
3. 删除后，该区间会被标上裁剪标记
4. 主窗口的剪切图上也会显示红色标记
5. 按 Save 后先确认，再重写字幕和时间线
6. 时间线已重写完毕

- **.srt 的放置位置：**每次保存时，主窗口的日志会显示第一条字幕出现在时间线上的时间（例如 `00:00:23:10`）。DaVinci Resolve 导入 SRT 时会去掉第一条字幕之前的空白，所以请把字幕轨道的左端（第一条字幕）放在该时间；导入后如果已经在该时间，就不用移动。开头被加速或裁掉时，第一条字幕会离 0 秒很远。开启时间线标记时，同一时间还会加入名为 **Subtitles start** 的绿色标记。
- **关闭应用后也能继续编辑：** 保存时会在输出旁边同时写入 `<名称>.snipsync.json`。重启应用后，用主窗口的 **Open saved…** 或编辑窗口的 **Open…** 读取，说话人名称、修改标记、原视频和剪切设置都会恢复。只有 `.srt` 也能打开：其中的 `Speaker N:` 会被读作说话人，但名称、修改标记和视频不会恢复。
- **Polish…（LLM）：** 让 LLM 为整理好的文字稿补充标点、修正明显的听错。有两种方式。**LLM on this PC** 连接本机上运行的 OpenAI 兼容服务器（Ollama、LM Studio、llama.cpp server），只接受 `127.0.0.1` / `localhost`，文字不会离开本机；模型需自行准备并填写名称。**Files to paste** 会生成 `<名称>_polish` 文件夹，内含 `00_howto.md` 和 `01.txt`、`02.txt`…（指令加正文，长度可选），用于粘贴到你常用的聊天中；这样文字会发送给该服务，请先确认。LLM 被要求不得概括或添加内容，返回的行只有长度与原文接近时才会采纳，否则保留原文。结果写入 `<名称>_polished.txt` / `.md`，不会改动 `.srt` 和正在编辑的字幕。

<p align="center"><img src="docs/images/polish_en.png" width="560" alt="Polish 窗口：选择本机 LLM 或可粘贴的文件，再设置地址、模型和长度"></p>

<p align="center"><img src="docs/images/polish_paste_en.png" width="560" alt="选择“Files to paste”时的 Polish 窗口：每个文件的字数"></p>


<p align="center"><img src="docs/images/editor_en.gif" width="640" alt="字幕确认·编辑窗口的操作：选择多行、一起更改说话人、命名说话人、查看 .srt 预览、关闭说话人名称"></p>

1. 字幕列表。选中一行即可在下方修改
2. 按住 Shift 或 Ctrl 可选择多行
3. 一次更改所有选中行的说话人
4. 给说话人命名
5. .srt 预览，会带上说话人名称
6. 关闭 “Show speaker names” 后，写出的字幕不带名称

#### 5. 导入剪辑软件

请参阅下方的[导入剪辑软件](#导入剪辑软件)。

### 设置项

| 设置 | 说明 |
|---|---|
| **静音余量** | 每个剪切点前后保留的时间（默认 `0.20 秒`） |
| **音量阈值** | 低于此值视为静音（默认 `4.0%`）。“语音检测”方式不使用 |
| **剪切方式** | “音量阈值”或“语音检测 (VAD)”。VAD 会剪掉所有非人声部分，通常更能应对环境噪音 |
| **静音处理** | “剪掉”会删除静音；“加速”会保留静音并按设定倍速播放（默认 ×8） |
| **导出格式** | DaVinci Resolve / Premiere Pro / Final Cut Pro / “剪切后的媒体”（已渲染的视频/音频） |
| **每次处理都建一个日期文件夹** | 默认开启。在保存位置内建一个 `日期_模型名` 文件夹（例如 `2026-10-04_190357_large-v3`），并写入其中。每次处理使用不同的文件夹，不会覆盖之前的结果。一次处理多个文件时，全部放在同一个文件夹里。未生成字幕时，只用日期命名。`.fcpxml` 以绝对路径记录音频（`_tracks`）的位置，导入后请不要移动文件夹。若已移动，请在 Resolve 的对话框中选择“是”，并指定 `_tracks` 文件夹 |
| **字幕生成** | 使用 Whisper 生成 `.srt` |
| **保存前先确认**（Review before saving） | 默认开启。生成字幕后，处理会停在字幕确认窗口；修改后再保存 |
| **AI 模型** | `tiny`/`base`/`small` 速度快；**追求精度推荐 `large-v3-turbo`**；`kotoba-whisper` 专为日语优化但属实验性（单词时间较粗）；`distil-large-v3` 仅限英语 |
| **使用 GPU (CUDA)** | 可选。需要 NVIDIA GPU。首次使用时会先询问是否下载组件（约 1.4GB） |
| **按剪切点拆分字幕** | 在每个剪切点开始新字幕，使字幕与片段对齐 |
| **每行字幕字数** | 日语按词组换行（BudouX），每条字幕不超过 2 行。`0` 为关闭（默认 `20`） |
| **分离说话人** | 标注说话人（`说话人1：…`），说话人变化时拆分字幕。若已知人数，请设置**说话人数**（2 到 20）——这样最准确。选择**自动**时，会把声音相近的小标签并入较大的标签，剩下的可在审阅窗口的 Speakers 标签页里修正 |
| **补充标点** | 为日语文字稿补充「、」「。」「？」：给 Whisper 一段带标点的示例句，并利用词与词之间的停顿。只进入 `.txt` / `.md` 和编辑窗口，不会写入字幕 `.srt` |
| **整理文字稿以便阅读** | 在 `.txt` / `.md` 中，夹在某人发言中间的他人短句（8 个字以内）会以括号放进句子中间，避免句子被打断。长发言会在句末分成段落。字幕 `.srt` 不变。可在编辑窗口用 **Tidy for reading** 切换 |
| **同时保存 .txt / .md** | 将完整文字稿（含说话人和时间）保存在字幕旁边 |
| **添加标记** | 在时间线上为每个剪切点和说话人切换添加标记。仅 Resolve 会改为写入单独的文件 `<名称>_markers.edl`（实验性，见下方说明） |
| **术语表** | 用逗号分隔，填写希望 Whisper 优先识别的词（人名、产品名等） |
| **预设** | 保存/载入整套设置。启动时会恢复上次的设置 |

### 常见用法

- **说话类视频 → 带字幕导入 DaVinci Resolve**：导出格式选“DaVinci Resolve”，开启字幕，模型选 `large-v3-turbo`。先导入 `.fcpxml`，再导入 `.srt`。
- **多人访谈/播客**：开启**分离说话人**（已知人数则设置**说话人数**），勾选**同时保存 .md**。可得到带说话人标注的字幕和易读的文字稿。
- **嘈杂环境/有背景音乐**：将**剪切方式**设为“语音检测 (VAD)”。
- **保留停顿但加快速度**：将**静音处理**设为“加速”。
- **大量录音**：直接拖入整个文件夹。AI 模型只加载一次并重复使用。
- **只想要干净的音频文件**：拖入 `.wav` / `.m4a` / `.mp3`，选择“剪切后的媒体”，将输出 `.wav`（见下方说明）。

### 导入剪辑软件

菜单名称可能因版本而略有不同。

| 剪辑软件 | 时间线 | 字幕 |
|---|---|---|
| DaVinci Resolve | 文件 → 导入 → 时间线… 选择 `.fcpxml` | 文件 → 导入 → 字幕…，或将 `.srt` 拖到时间线 |
| Premiere Pro | 文件 → 导入，选择 `.xml` | 导入 `.srt` 并拖到序列上 |
| Final Cut Pro | 文件 → 导入 → XML… 选择 `.fcpxml` | 文件 → 导入 → 字幕… |

### 说明

- **4K 媒体导出**：内置的 auto-editor（无许可证密钥）会把渲染结果缩小到 3200×1800 以内。开始前 SnipSync 会给出警告。**时间线导出不受影响**，需要原分辨率时请使用时间线导出。
- **仅音频的剪切媒体**以 `.wav` / `.flac` / `.ogg` / `.opus` 输出。`.mp3` / `.m4a` / `.aac` / `.wma` 因内置 auto-editor 没有对应编码器，会输出为 `.wav`。
- **标记**属于实验性功能，已确认可导入 DaVinci Resolve 21，但尚未在 Premiere Pro 和 Final Cut Pro 中验证。**DaVinci Resolve 不会读取 `.fcpxml` 中的标记**，因此面向 Resolve 的标记会写入单独的文件 `<名称>_markers.edl`（蓝色 = 剪切点，黄色 = 说话人切换，绿色 = 字幕开头）。请在媒体池中右键单击想要加标记的时间线的**图标**，选择 **Timelines > Import > Timeline Markers from EDL**，再选择该文件。不要使用在空白处右键单击后出现的“时间线 > 导入 > AAF / EDL / XML…”：它会把 EDL 当作由单帧片段组成的另一条时间线导入。EDL 中的时间已对齐时间线的起始时间码。Premiere Pro 和 Final Cut Pro 的标记则写在时间线文件内部。
- **字幕的遗漏会自动补上。** Whisper 有时会在长录音中整段跳过一部分（在一段朗读/表演录音中，曾有约 30 秒的台词没有变成字幕）。SnipSync 发现有人声却没有字幕的区间时，会在停顿处把它切成短段，重新转录并补上，日志中会显示“Re-transcribed stretches that Whisper had skipped: added N line(s)”。听不清的话、很小的声音和噪音仍不会变成字幕，请在字幕确认窗口中修改。
- **剪切结果与 SnipSync 0.1.0 不同**：新版 auto-editor 还会去除过短的剪切和片段（`--smooth`），因此剪切数量更少、单段更长。
- 字幕从第一个说出的词开始，所以每条字幕会比片段开头稍晚开始。这是正常的（余量部分保持静音）。

---

## 🖥️ 系统要求

### 运行环境（EXE 用户）
- **操作系统：** Windows 10 / 11（64 位）
- **内存：** 最低 4GB；使用 `medium` 及以上模型建议 8GB 以上
- **磁盘：** 视所选 Whisper 模型而定，约 0.1–3GB（仅首次）
- **网络：** 首次下载（Whisper 模型、说话人分离模型）和每天一次的更新检查时需要（检查可以关闭）
- **GPU：**（可选）NVIDIA GPU。所需组件（cuBLAS、cuDNN）不包含在 EXE 中，首次使用时经你允许后下载。

### 开发环境（源码用户）

| 软件包 | 用途 |
|---|---|
| auto-editor 31.x *（官方二进制，由 `src/snipsync/core/aebin.py` 获取并校验）* | 静音/语音剪切及 NLE 导出引擎 |
| `faster-whisper` | AI 语音转文字（CTranslate2）及 Silero VAD |
| `sherpa-onnx` | 说话人分离 |
| `budoux` | 日语词组换行 |
| `defusedxml` | 安全读取 XML |
| `av` · `numpy` | 音频解码与处理 |
| `customtkinter` · `tkinterdnd2` | 界面与拖放 |
| `pyinstaller` | *（仅构建时）* 打包为单个 `.exe` |

---

## 📜 开源协议 (License)

本项目基于 **MIT License** 许可协议开源。

> **免责声明：** SnipSync 按“原样”提供，没有任何保证。对于因使用本软件而导致的任何数据丢失、文件损坏或其他问题，作者概不负责。请务必保留原始素材的备份。

> SnipSync 内部使用 [auto-editor](https://github.com/WyattBlue/auto-editor)（Unlicense；官方二进制在无许可证密钥时会将*渲染*结果限制在 3200×1800，时间线导出不受影响）、[faster-whisper](https://github.com/SYSTRAN/faster-whisper)（MIT）、[BudouX](https://github.com/google/budoux)（Apache-2.0）和 [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx)（Apache-2.0）。模型：Whisper（MIT）、kotoba-whisper（MIT）、pyannote segmentation-3.0 ONNX（MIT）、3D-Speaker CAM++（Apache-2.0）。各自许可证请参阅对应项目。

---

<div align="center">

Made with ❤️ for video creators who hate silence.

</div>
