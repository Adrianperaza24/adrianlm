# 🧠 AdrianLM — Personal Learning Environment

<p align="center">
    <picture>
        <img src="./brand/AdrianLM.gif" alt="AdrianLM — Your personal learning environment." height="200">
    </picture>
</p>

<p align="center">
  <a href="https://github.com/Adrianperaza24/adrianlm/releases"><img src="https://img.shields.io/badge/release-v0.1.0--alpha-blue?style=for-the-badge" alt="GitHub release"></a>
  <a href="https://tauri.app/"><img src="https://img.shields.io/badge/Platform-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey?style=for-the-badge" alt="Platform"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-Non--Commercial-red.svg?style=for-the-badge" alt="Non-Commercial License"></a>
</p>

**AdrianLM** is a _personal learning environment_ that runs entirely on your own device.
It unifies a customizable workspace with video playback, on-demand AI transcriptions, and interactive course notebooks.

If you want a lightweight, local-first study assistant that feels native, fast, and stays out of your way, this is it.

## Install (recommended)

Runtime: **Node 18+**, **Rust** (stable), and **Python 3**.

```bash
git clone https://github.com/Adrianperaza24/adrianlm.git
cd adrianlm

npm install
npm run tauri build
```

AdrianLM uses `uv` to manage its Python virtual environment for machine learning tasks automatically.

## Quick start (TL;DR)

Once the application is running, you can immediately start building your workspace.

- **Manage files:** Use the native sidebar directory browser to open your study materials.
- **Watch and read:** Open a video lecture and a Markdown notebook side-by-side.
- **Transcribe:** Click to generate a highly accurate, local machine-learning transcription (with diarization) that highlights in sync as the video plays.
- **Draw:** Need to map out a concept? Create an interactive whiteboard directly inside your markdown notes.

Your custom panel layout is saved automatically. The next time you launch AdrianLM, everything will be right where you left it.

## Highlights

- **Local-first environment** — entirely private, hardware-accelerated, and blazing fast.
- **Modular Workspace** — freely drag, drop, split, and resize any panel to build your perfect layout.
- **Smart Transcriptions** — local Whisper AI transcription and diarization that syncs perfectly with your video timestamps.
- **Integrated Whiteboards** — fully functional Excalidraw canvases embedded directly into your Markdown course notes.
- **Multi-media Inbox** — natively handles `.md`, `.excalidraw`, `.mp4`, `.mp3`, `.wav`, and `.pdf` files via the sidebar.

## Development channels

AdrianLM is currently in its Alpha release (`v0.1.0`), focusing on core modules and stability.

- **Phase 1 (Completed):** The Shell — Modular layouts and workspace configurations.
- **Phase 2 (Completed):** The Sidebar — Native directory picking and file navigation.
- **Phase 3 (Completed):** The Modules — Video Player, Markdown Notebooks, Whiteboard integration, and ML Transcriptions.
- **Phase 4 (Upcoming):** The Intelligence — Integrating local AI to scan opened files, answer topic queries, and summarize courses.

## Architecture overview

AdrianLM is built on **Tauri 2.0**.

- **The Shell:** A lightweight React frontend utilizing FlexLayout. UI state is strictly managed by Zustand.
- **The Engine:** A performant Rust backend that acts as the authoritative source for file systems, persistence, and OS-level integrations.
- **The ML Sidecar:** Transcription operates entirely out-of-process in a Python sidecar, ensuring the main application never blocks or stutters during heavy machine learning tasks.
