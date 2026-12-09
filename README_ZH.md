<div align="center">

<h1>✂ SnipSync</h1>
<p><strong>自动完成静音剪切、AI 字幕和按说话人区分的文字稿的 Windows 应用，并导出可直接导入剪辑软件的时间线</strong></p>

[![Python](https://img.shields.io/badge/Python-3.10%2B-3776AB?style=for-the-badge&logo=python&logoColor=white)](https://www.python.org/)
[![Qt](https://img.shields.io/badge/GUI-Qt_(PySide6)-41CD52?style=for-the-badge&logo=qt&logoColor=white)](https://doc.qt.io/qtforpython-6/)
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

**自动处理之后，也能手动微调。** 在波形上拖动或输入时间来选择一段，然后删除或加速。删除字幕时，还可以同时裁掉这一段的视频和音频，并重写字幕和时间线。保存的编辑之后可以重新打开继续。

> 🔒 **您的录音和录像不会离开本机。** 静音剪辑、语音转文字和说话人分离全部在本机运行。AI 模型下载一次之后，**无需联网**即可编辑视频和音频。仅有的网络访问是首次下载模型和 GPU 组件，以及每天一次的更新检查（可以关闭）；视频和音频数据不会被上传。唯一的例外是：使用 Polish 的“Files to paste”后，由您自己把文字粘贴到聊天服务中时，这些文字会发送给该服务。

无需安装 Python 环境。SnipSync 作为单个 `.exe` 文件发布，开箱即用。

**也适合整理会议纪要。** 把 Zoom、Teams 或现场录下的会议音频交给它，它会把去掉静音后的音频按说话人分开转写，并导出为 `.txt` 或 `.md`。说话人可以改成「山田」「佐藤」这样的名字，导出的文字可直接作为会议纪要的初稿。只有音频文件（没有视频）也能处理。转写和说话人分离仍会有错误，请在字幕区域中修改后再保存。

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
| ✂ **删除字幕的同时裁掉素材** | 删除字幕时，可同时裁掉对应的视频和音频，并重写字幕和时间线 |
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
    A["① 拖入文件<br/>(视频 / 音频 / 文件夹)"] --> B["② 确认设置"] --> C["③ 点击 ▶ Start processing"] --> D["④ 检查并保存字幕"] --> E["⑤ 导入剪辑软件"]
```

> 截图使用的是由两个合成语音组成的简短示例录音。应用界面支持日语和英语（右上角 **日本語 / English** 按钮切换），截图为英语界面，下文括号内为界面上的英文名称。

#### 1. 只有一个窗口

选择视频、设置、查看哪些部分会被剪掉、修改字幕、保存，全部在同一个窗口中完成。没有单独用来编辑字幕的窗口。

<p align="center"><img src="docs/images/main_en.png" width="760" alt="带编号标注的 SnipSync 界面"></p>

| # | 位置 | 说明 |
|:-:|---|---|
| ① | **Open…** | 打开视频、音频、字幕（`.srt`）、编辑会话（`.snipsync.json`）和文件夹，并**添加**到当前列表（Ctrl+O / Ctrl+Shift+O）。拖放到窗口效果相同。详见下表 |
| ② | **Start processing** / **Stop** | 处理**选中的文件**（Ctrl+Enter；在字幕区域中，同一个键是“在光标处拆分”）。**Stop** 可中断。如果有未保存的字幕，会先询问。处理不会停下来等待字幕确认，会一直运行到最后 |
| ③ | 文件列表（Files） | 显示所选文件及其状态：**等待、处理中、字幕已生成、已保存、失败**。选中某个文件，波形和字幕就会切换到该文件。处理过程中不能添加或移除文件 |
| ④ | 波形 | 处理*之前*就能看到哪些部分会被剪掉。**红色**为删除，**蓝色**为加速，灰色为保留。点击可移动播放位置；拖动选择一段，可做手动剪切或加速。处理后，字幕会以色带形式叠在波形上 |
| ⑤ | 播放 | Previous cut / Play / Next cut，以及播放速度（0.5×〜16×）。处理前就能听到剪切后的效果（空格键播放/暂停） |
| ⑥ | 字幕（Subtitles） | 处理完成后显示字幕表。选中一行即可修改（见“4. 检查并修改字幕”） |
| ⑦ | **Save** | 写出所选文件的字幕（Ctrl+S）。旁边的 “More” 菜单里有 Save as…、Copy、Save all |
| ⑧ | 设置 | **Cut**（方式、阈值、余量、静音处理）、**Subtitles**（AI 模型、说话人等）、**Export**（格式、保存位置等）。预设（Preset）可保存并调用整套设置。可以一边看波形一边调整阈值 |
| ⑨ | 日志（Log） | 显示处理进度。**Hide log / Log** 可折叠；出现警告或错误时会显示数量。**Save log…** 可把当前日志保存为文本文件（开头带有版本和时间，方便附在问题反馈中）。最下方的状态栏显示处理阶段和进度（包括 AI 模型的下载） |

所有分隔条都可以拖动（文件｜中央｜设置、波形｜字幕、日志）。调整窗口大小时，内容会流畅地跟随。

**文件的打开方式与列表的用法：**

**Open…** 和拖放到窗口的作用相同：都只会**添加**到当前列表，列表中已有的文件不会消失（原来的 **Add…** 已并入 **Open…**）。

| 打开的内容 | 结果 |
|---|---|
| 视频/音频 | 添加到列表 |
| 文件夹（**Open…** ▾ →“Open folder”，或拖放） | 把其中的视频/音频添加到列表 |
| 字幕（`.srt`） | 添加到列表，并作为字幕打开（若有同名会话，会询问打开哪个） |
| 编辑会话（`.snipsync.json`） | 添加到列表。源视频、手动区间、说话人名称和修改标记都会恢复 |
| 列表中已有的同一文件 | 不重复添加 |

要从列表中去掉文件，先选中再点击 **Remove**（不会删除文件本身）。要清空列表，点击 **Select all**，再点击 **Remove**。处理中不能打开或去掉文件。

**Start processing 只处理选中的文件。** 在列表中用单击（1 个）、Ctrl+单击（逐个添加）、Shift+单击（范围）或 **Select all** 来选择。选中 2 个以上时，按钮上会显示数量（例如“Start processing (2)”）。一个都没选时，处理的是当前正在看的文件。没有选中的文件及其字幕不受影响。选中的文件按列表从上到下依次处理。

**选择多个文件时：** 在列表中选中的文件，会显示在波形、时长、播放和字幕中。手动剪切与加速按文件分别记住，切换后再切回来仍然保留。按下 **Start processing** 后，会从上到下处理选中的文件，每个文件使用各自的手动区间和相同的设置。

<p align="center"><img src="docs/images/files_en.png" width="240" alt="文件列表：已处理的文件和尚未处理的文件"></p>

**修改设置之后：** 修改决定字幕内容的设置（AI 模型、录音语言、说话人数等），已有的字幕不会改变。字幕区域上方会显示“Subtitle settings changed…”，请再点击一次 **Start processing**。**Preview again** 只会重新计算波形上的剪切。

**处理中：** 处理中、计算波形和剪切、或准备播放时，部分按钮无法点击（显示为变淡）。

Subtitles 和 Export 标签页如下。

<p align="center"><img src="docs/images/tab_subs_en.png" width="360" alt="Subtitles 标签页"> <img src="docs/images/tab_export_en.png" width="360" alt="Export 标签页"></p>

#### 2. 点击开始并查看日志

<p align="center"><img src="docs/images/result_en.png" width="760" alt="处理后的 SnipSync"></p>

**日志**依次显示剪切、语音识别（附识别出的文字）、说话人分离以及写出的文件。完成后，点击 **Open output folder** 打开输出位置。

输出文件会写到输入文件所在的文件夹（或你指定的文件夹）。**Make a dated folder for each run** 开启时（默认），文件都会放进其中的 `日期时间_模型名` 文件夹（例如 `2026-10-04_190357_large-v3`）。文件在两个时刻生成。

**① 点击 Start processing 之后、处理进行中生成的**

| 文件 | 说明 |
|---|---|
| `<名称>_snipsynced.fcpxml` / `.xml` | 剪切后的时间线。剪切完成时即生成。对含多条音轨的视频选择 `.fcpxml` 时，还会生成存放提取音频的 `<名称>_tracks` 文件夹（请留在 `.fcpxml` 旁边） |
| `<名称>_snipsynced.mp4` / `.mov` / `.mkv` / `.wav` … | 导出格式为“视频/音频”时，剪切后的视频/音频 |
| `<名称>_temp_audio.wav` 等临时文件 | 仅在制作字幕期间存在，处理结束后自动删除 |

**② 保存字幕时**

**Review before saving** 开启时（默认），处理结束后字幕也不会立刻成为文件，而是以**未保存**的状态留在窗口中。选中文件、修改，再点击 **Save**，下列文件就会**按修改后的内容**只写出一次。处理不会等你，所以可以让多个文件通宵处理，早上再一起检查。

| 文件 | 说明 |
|---|---|
| `<名称>.srt` | 字幕。反映说话人名称（可去掉）和每行的换行 |
| `<名称>.txt` | 字幕全文。仅在勾选 *.txt transcript* 时生成。是否带时间戳取决于 *Include timestamps* 开关 |
| `<名称>.md` | 带标题的字幕全文。仅在勾选 *.md transcript* 时生成 |
| `<名称>.snipsync.json` | 编辑会话。之后可重新打开并继续修改 |

- 保存后，字幕区会显示“Saves to: …”。*Save as…* 只把当前查看的格式写到你选的位置。
- 有未保存的字幕时，关闭窗口或重新选择文件前，会先询问是否保存。
- 关闭 **Review before saving** 后，字幕文件会在处理过程中直接写出。之后仍可用 **Open…** 重新打开、修改并再次保存（覆盖同一文件）。
- 说话人切换标记（开启标记选项时）会在保存字幕之后，按你**修改后的说话人和说话人名称**添加。剪切点标记在处理过程中就已写入时间线。不保存直接关闭时，不会添加说话人切换标记。关闭 **Review before saving** 时，则来自处理过程中的字幕。对 Resolve 来说，会改写 `_markers.edl`（见下方“说明”中的标记一项）。
- 字幕区下方的 **Show speaker names** 可开关说话人名称。关闭后，保存、复制、预览的 `.srt` / `.txt` / `.md` 中的 `Speaker 1: ` 会消失，只留下正文。初始为开启；没有任何字幕带说话人时无法点击；对说话人切换标记无效。

#### 3.（可选）查看哪些部分会被剪掉 — 波形

<p align="center"><img src="docs/images/waveform_en.png" width="760" alt="用颜色区分将被剪掉部分的波形，含手动剪切与加速"></p>

- 波形上方色带中，**红色**为删除，**蓝色**为加速，灰色为保留。最上面显示处理前 → 处理后的时长、缩短比例、剪切次数和颜色说明。修改剪切设置后，点击 **Preview again** 重新计算（修改后稍等片刻也会自动更新）。
- 下一行可以操作播放、跳到上一个/下一个剪切点、以及播放速度。

**缩放波形：** **Time** 按钮（或在波形上滚动鼠标滚轮）沿时间轴放大/缩小，最小可到半秒；光标下的位置保持不动。放大后，Shift + 滚轮或滚动条可左右移动，**All** 显示全部。**Wave size**（或 Ctrl + 滚轮）可加大波形纵向高度，让小声音也能看到。缩放不会改变剪切结果。放大状态下播放时，播放位置到达显示范围中央后会固定在那里，波形随之滚动。你自己缩放或移动时间轴后，在下次开始播放之前不再跟随（调整 Wave size 不会中止跟随）。

**用数值指定区间：** 点击 **Enter times**（会在播放位置生成一段 5 秒的区间），或先拖动选择一段，再用 `90`、`1:30`、`1:30.25`、`0:01:30.250` 的格式输入 **From** 和 **To**。按 Enter 确认；无法识别的值，或结束不晚于开始时，会恢复到之前的区间。超出视频长度的部分会被截到视频长度。

**手动剪切与加速：** 在波形上拖动选择一段，再点击 **Cut it** 或 **Speed up N x**（N 为 Cut 标签页中的倍速）。该区间会叠加在自动剪切之上并立即显示在波形上，可以播放确认。**Manual edits: N…** 可列出并逐条移除。删除一定是剪掉；加速只对保留的部分生效。按文件分别记住（重新选择文件会清除），点击开始后，会反映到该文件的时间线、字幕时间和编辑会话中。字幕是用应用手动剪切和加速之前的音频制作的，再把时间对应到剪辑后的时间线上。因此，被加速或被剪掉的部分的语音也会被转写（被剪掉部分的字幕，在去掉手动区间后会恢复）。

**处理之后也可以修改手动区间。** 字幕时间是剪切之后的时间，所以增加、移除或修改手动剪切/加速，同一句台词的时间就会变动。处理后在波形上修改手动区间，字幕时间会立即重新计算（字幕变为“未保存”）。保存时，时间线和标记会按同样的区间改写（排在其他任务之后，在后台进行）。位于剪切范围内的字幕会暂时去掉（并显示数量），去掉手动区间或撤销后会恢复。导出为剪切后的视频/音频本身时（剪切后的媒体已经写出），以及缺少区间信息的旧会话，都无法反映（重新处理一次即可）。

**Manual edits: N…** 会列出已设定的区间，可逐条移除。

<p align="center"><img src="docs/images/manual_list_en.png" width="420" alt="手动编辑列表：显示每段的类型、开始、结束和长度，可逐条移除"></p>

#### 4.（可选）检查并修改字幕

字幕显示在波形下方的区域。因为是同一个窗口，可以一边看波形、一边播放一边修改。

- **表格与编辑：** 选中一行，即可在下方修改文字和说话人。按住 Shift 或 Ctrl 可选多行，一起更改说话人。修改过的行会以黄色标记。文字修改在输入时立即生效。时间只读；只有在拆分、合并，或更改手动剪切/加速时才会变动。
- **与波形联动：** 字幕以色带形式叠在波形上。点击色带即选中该字幕。点击时间（表格中，或文本框上方），会在同一窗口从该字幕的开头播放。
- **操作：** 撤销 / 重做（Ctrl+Z / Ctrl+Shift+Z，也可用顶部按钮：字幕编辑和手动剪切/加速，按从新到旧的顺序撤销）。**Split at cursor**（在光标处拆分）、**Merge with next**（与下一条合并）、**Restore original**（恢复原样）、**Delete**（删除）。更改说话人，并输入“山田”这样的说话人名称。快捷键参照 DaVinci Resolve（Space 播放/暂停、L 播放（每按一次加快，停止后从 1 倍速开始）、J 减慢、K 停止、↑ ↓ 上一个/下一个剪切点、Ctrl+\ 在光标处拆分、Delete 删除字幕）。选中多条字幕时，合并（Ctrl+J）和删除（Ctrl+D）同样有效。**Shortcuts**（或 F1）显示快捷键列表。
- **视图：** Subtitles、**Speakers**、**Export preview**（原样预览 `.txt` / `.md` / `.srt` 将写入的内容）。
- **保存之前：** **Include timestamps**（`.txt` / `.md`）、**Show speaker names**、**Tidy for reading** 会改变保存和复制的内容。
- **Speakers：** 列出每位说话人的发言时长、条数和占比。说话人分离可能把同一个人拆成几十个标签。选中属于同一个人的标签并点击 **Merge**，就合成一位说话人；**Listen** 播放该说话人最长的一条字幕，以便确认是谁的声音；**Set name** 可命名。两个自动整理功能，会把很小的标签（默认总发言不足 30 秒）以及夹在同一说话人前后发言之间的短发言，并入时间上最近的说话人，并在应用前显示合并后还剩多少位说话人。**Renumber** 按发言多少重新编号。每一步都可撤销。

<p align="center"><img src="docs/images/editor_speakers_en.png" width="760" alt="Speakers 视图：每位说话人的发言时长、条数和占比"></p>

- **删除字幕的同时剪掉对应的视频和音频：** 开启字幕下方的 **When deleting, also cut the video/audio** 再删除字幕，该字幕的区间（前后各加 **margin**，默认 0.1 秒）会被标记为剪切，波形上也会显示。撤销会同时去掉标记。**Save** 会先确认，然后重新调整并保存字幕时间，原地覆盖时间线。**Save as…** 会用新名称写出字幕和时间线（`<名称>_snipsynced.<扩展名>`），不改动原文件。时间线改写失败时会被记录，下次保存时重试。导出为视频/音频文件本身时不可用。
- **.srt 的放置位置：** 每次保存，日志都会显示第一条字幕出现在时间线上的时间（例如 `00:00:23:10`）。DaVinci Resolve 导入 SRT 时会去掉第一条字幕之前的空白，所以请把字幕轨道的左端（第一条字幕）放在这个时间（导入后已经在该时间的话，无需移动）。开头做了加速或剪切时，第一条字幕会离 0 秒较远。开启时间线标记时，同一时间还会加入名为 **Subtitles start** 的绿色标记。
- **关闭应用后也能接着修改：** 保存时，输出旁边还会写入 `<名称>.snipsync.json`。重启应用后，用 **Open…** 读取，说话人名称、修改标记、源视频和剪切设置都会恢复。仅有 `.srt` 也可以打开；其中的 `Speaker N:` 前缀会被识别为说话人，但名称、修改标记和视频不会恢复。
- **Polish…（LLM）：** 让 LLM 为整理后的文字记录补充标点、修正明显的听错。有两种方式。**LLM on this PC** 连接本机上运行的兼容 OpenAI 的服务器（Ollama、LM Studio、llama.cpp server）。只接受 `127.0.0.1` / `localhost`，文字不会离开本机；模型需自行准备并填写名称。**Files to paste** 会生成 `<名称>_polish` 文件夹，内含 `00_howto.md` 以及 `01.txt`、`02.txt`……（指令加正文，按你选择的字数拆分），用来粘贴到你常用的聊天中；这样文字会发送到该服务，请先确认。LLM 被要求不得概括或添加内容，返回的行只有长度接近原文才会被采用，否则保留原句。结果写入 `<名称>_polished.txt` / `.md`，不会改动 `.srt` 和正在编辑的字幕。

<p align="center"><img src="docs/images/polish_en.png" width="520" alt="Polish 窗口：选择本机 LLM 或粘贴用文件，并设置地址、模型和字数"> <img src="docs/images/polish_paste_en.png" width="520" alt="选择 Files to paste 时的 Polish 窗口：每个文件的字数"></p>

#### 5. 导入剪辑软件

请参阅下方的“[导入剪辑软件](#导入剪辑软件)”。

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
| **保存前先确认**（Review before saving） | 默认开启。生成的字幕不会马上写成文件，而是以未保存的状态留在窗口中（处理不会暂停）；修改后再保存。关闭则在处理过程中直接写出 |
| **AI 模型** | `tiny`/`base`/`small` 速度快；**追求精度推荐 `large-v3-turbo`**；`kotoba-whisper` 专为日语优化但属实验性（单词时间较粗）；`distil-large-v3` 仅限英语 |
| **录音语言**（Recording language） | 默认“自动判定”：根据开头 30 秒决定一种语言，并一直用到最后。如果已知语言，建议指定，以免被认错（仅在选择日语时，才会使用补充标点的示例句）。`kotoba-whisper` 和 `distil-large-v3` 的语言是固定的，无法指定 |
| **录音中混有多种语言**（Recording mixes languages） | 适用于日语和英语交替出现等录音。按发言的片段（有声音的区间）逐段判定语言，并按该语言转写。**处理时间约为 3 到 4 倍**，短发言可能判定错误。不使用补充标点的示例句。若只固定一种语言，另一种语言的发言会被漏掉或被翻译 |
| **使用 GPU (CUDA)** | 可选。需要 NVIDIA GPU。首次使用时会先询问是否下载组件（约 1.4GB）。启动时会自动识别本机的 GPU，并在设置下方显示名称。AMD、Intel 的 GPU 目前不支持，会改用 CPU |
| **按剪切点拆分字幕** | 在每个剪切点开始新字幕，使字幕与片段对齐 |
| **每行字幕字数** | 日语按词组换行（BudouX），每条字幕不超过 2 行。`0` 为关闭（默认 `20`） |
| **分离说话人** | 标注说话人（`说话人1：…`），说话人变化时拆分字幕。若已知人数，请设置**说话人数**（2 到 20）——这样最准确。选择**自动**时，会把声音相近的小标签并入较大的标签，剩下的可在 Speakers 视图里修正 |
| **补充标点** | 为日语文字稿补充「、」「。」「？」：给 Whisper 一段带标点的示例句，并利用词与词之间的停顿。只进入 `.txt` / `.md` 和字幕区域，不会写入字幕 `.srt` |
| **整理文字稿以便阅读** | 在 `.txt` / `.md` 中，夹在某人发言中间的他人短句（8 个字以内）会以括号放进句子中间，避免句子被打断。长发言会在句末分成段落。字幕 `.srt` 不变。可在字幕区域用 **Tidy for reading** 切换 |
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
- **字幕的遗漏会自动补上。** Whisper 有时会在长录音中整段跳过一部分（在一段朗读/表演录音中，曾有约 30 秒的台词没有变成字幕）。SnipSync 发现有人声却没有字幕的区间时，会在停顿处把它切成短段，重新转录并补上，日志中会显示“Re-transcribed stretches that Whisper had skipped: added N line(s)”。听不清的话、很小的声音和噪音仍不会变成字幕，请在字幕区域中修改。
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
| `PySide6`（Qt） | 界面与拖放 |
| `pyinstaller` | *（仅构建时）* 打包为单个 `.exe` |

---

## 📜 开源协议 (License)

本项目基于 **MIT License** 许可协议开源。

> **免责声明：** SnipSync 按“原样”提供，没有任何保证。对于因使用本软件而导致的任何数据丢失、文件损坏或其他问题，作者概不负责。请务必保留原始素材的备份。

> SnipSync 内部使用 [auto-editor](https://github.com/WyattBlue/auto-editor)（Unlicense；官方二进制在无许可证密钥时会将*渲染*结果限制在 3200×1800，时间线导出不受影响）、[faster-whisper](https://github.com/SYSTRAN/faster-whisper)（MIT）、[BudouX](https://github.com/google/budoux)（Apache-2.0）和 [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx)（Apache-2.0）、[Qt for Python（PySide6）](https://doc.qt.io/qtforpython-6/)（LGPL-3.0。用于界面，以共享库形式随附）。模型：Whisper（MIT）、kotoba-whisper（MIT）、pyannote segmentation-3.0 ONNX（MIT）、3D-Speaker CAM++（Apache-2.0）。各自许可证请参阅对应项目。

---

<div align="center">

Made with ❤️ for video creators who hate silence.

</div>
