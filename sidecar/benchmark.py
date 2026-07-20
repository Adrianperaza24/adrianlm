#!/usr/bin/env python3
"""
AdrianLM Transcription Benchmark
Measures where time is actually spent across each phase and configuration.

Usage:
  python3 benchmark.py --file ../test-media/sample-lecture.mp4
  python3 benchmark.py --file ../test-media/sample-lecture.mp4 --quick
"""

import argparse
import json
import os
import platform
import subprocess
import sys
import time
import tracemalloc

BAR = "─" * 62

def hr(): print(BAR)

def ts(): return time.perf_counter()

def sec(t): return f"{t:.3f}s"

def rtf(audio_dur, wall): return audio_dur / wall if wall > 0 else 0

def mb(bytes_): return bytes_ / 1024 / 1024


def print_system_info(audio_dur: float):
    print(f"\n{'AdrianLM Transcription Benchmark':^62}")
    hr()
    print(f"  Python   : {sys.version.split()[0]}")
    print(f"  Platform : {sys.platform} / {platform.machine()}")
    print(f"  CPU      : {platform.processor() or 'Apple Silicon'}")

    # Try to get chip name on macOS
    try:
        r = subprocess.run(["sysctl", "-n", "machdep.cpu.brand_string"],
                           capture_output=True, text=True, timeout=3)
        chip = r.stdout.strip()
        if chip:
            print(f"  Chip     : {chip}")
    except Exception:
        pass

    # RAM
    try:
        r = subprocess.run(["sysctl", "-n", "hw.memsize"],
                           capture_output=True, text=True, timeout=3)
        ram_gb = int(r.stdout.strip()) / 1024**3
        print(f"  RAM      : {ram_gb:.0f} GB")
    except Exception:
        pass

    print(f"  Audio    : {audio_dur:.1f}s ({audio_dur/60:.1f} min)")
    print()


def time_ffprobe(file_path: str) -> float:
    t0 = ts()
    r = subprocess.run(
        ["ffprobe", "-v", "quiet", "-print_format", "json", "-show_format", file_path],
        capture_output=True, text=True, timeout=15,
    )
    elapsed = ts() - t0
    dur = float(json.loads(r.stdout)["format"]["duration"])
    return elapsed, dur


def time_audio_decode(file_path: str) -> float:
    """Time ffmpeg audio decode to raw PCM (what whisper does internally)."""
    t0 = ts()
    subprocess.run(
        ["ffmpeg", "-y", "-i", file_path,
         "-ar", "16000", "-ac", "1", "-f", "s16le", "/dev/null"],
        capture_output=True, timeout=60,
    )
    return ts() - t0


def run_faster_whisper(file_path: str, audio_dur: float, model_name: str,
                       compute_type: str, beam_size: int, vad: bool,
                       language: str | None) -> dict:
    from faster_whisper import WhisperModel

    result = {}

    # Model load
    tracemalloc.start()
    t0 = ts()
    model = WhisperModel(model_name, device="auto", compute_type=compute_type)
    result["model_load_s"] = ts() - t0
    _, peak = tracemalloc.get_traced_memory()
    tracemalloc.stop()
    result["model_load_peak_mb"] = mb(peak)

    # Transcription
    kwargs = {"beam_size": beam_size}
    if language:
        kwargs["language"] = language
    if vad:
        kwargs["vad_filter"] = True
        kwargs["vad_parameters"] = {"min_silence_duration_ms": 500}

    tracemalloc.start()
    t0 = ts()
    segments_iter, info = model.transcribe(file_path, **kwargs)
    segs = list(segments_iter)   # exhaust the iterator — this is where inference runs
    result["inference_s"] = ts() - t0
    _, peak = tracemalloc.get_traced_memory()
    tracemalloc.stop()

    result["inference_peak_mb"] = mb(peak)
    result["rtf"] = rtf(audio_dur, result["inference_s"])
    result["segments"] = len(segs)
    result["language"] = info.language
    result["backend"] = "faster-whisper"
    result["config"] = f"compute={compute_type} beam={beam_size} vad={vad}"
    return result


def run_mlx_whisper(file_path: str, audio_dur: float, repo: str,
                    language: str | None) -> dict:
    import mlx_whisper

    result = {}

    kwargs = {"verbose": False, "word_timestamps": False}
    if language:
        kwargs["language"] = language

    # MLX fuses load + inference — time the whole call
    # but separately time model-warm phase vs first inference
    tracemalloc.start()
    t0 = ts()
    r = mlx_whisper.transcribe(file_path, path_or_hf_repo=repo, **kwargs)
    total = ts() - t0
    _, peak = tracemalloc.get_traced_memory()
    tracemalloc.stop()

    result["total_s"]    = total
    result["rtf"]        = rtf(audio_dur, total)
    result["peak_mb"]    = mb(peak)
    result["segments"]   = len(r.get("segments", []))
    result["language"]   = r.get("language", "?")
    result["backend"]    = "mlx-whisper"
    result["config"]     = repo.split("/")[-1]
    return result



def print_result(label: str, r: dict, audio_dur: float):
    total = r.get("total_s") or (r.get("model_load_s", 0) + r.get("inference_s", 0))
    extrapolated_18m = (total / audio_dur) * (18 * 60)
    print(f"\n  ● {label}")
    if "model_load_s" in r:
        print(f"      Model load   : {sec(r['model_load_s'])}  ({r.get('model_load_peak_mb', 0):.0f} MB peak)")
        print(f"      Inference    : {sec(r['inference_s'])}  ({r.get('inference_peak_mb', 0):.0f} MB peak)")
    else:
        print(f"      Total        : {sec(r['total_s'])}  ({r.get('peak_mb', 0):.0f} MB peak)")
    print(f"      RTF          : {r['rtf']:.1f}x real-time")
    print(f"      18-min est.  : {extrapolated_18m/60:.1f} min")
    print(f"      Segments     : {r['segments']}  lang={r['language']}")
    print(f"      Config       : {r['config']}")



def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--file", required=True)
    parser.add_argument("--language", default="en",
                        help="Pin language to skip auto-detect overhead (default: en)")
    parser.add_argument("--quick", action="store_true",
                        help="Run only the fastest config per backend")
    args = parser.parse_args()

    if not os.path.isfile(args.file):
        print(f"ERROR: file not found: {args.file}", file=sys.stderr)
        sys.exit(1)

    lang = args.language

    # Phase 0: probe
    ffprobe_t, audio_dur = time_ffprobe(args.file)
    decode_t = time_audio_decode(args.file)
    print_system_info(audio_dur)

    hr()
    print("  Phase 0 — I/O baseline")
    print(f"      ffprobe      : {sec(ffprobe_t)}")
    print(f"      audio decode : {sec(decode_t)}  (ffmpeg → raw PCM at 16 kHz)")
    print(f"      → These are the unavoidable floor for any backend.")

    try:
        from faster_whisper import WhisperModel as _
        HAS_FW = True
    except ImportError:
        HAS_FW = False

    if HAS_FW:
        hr()
        print("  Backend: faster-whisper")
        model_name = "large-v3-turbo"

        if args.quick:
            configs = [("int8", 1, True)]
        else:
            configs = [
                ("auto",  5, False),   # current default
                ("int8",  5, False),   # INT8 quantization
                ("int8",  1, False),   # INT8 + beam=1 (greedy, fastest)
                ("int8",  1, True),    # INT8 + beam=1 + VAD (skip silence)
            ]

        for compute_type, beam_size, vad in configs:
            label = f"faster-whisper {model_name} compute={compute_type} beam={beam_size} vad={vad}"
            try:
                r = run_faster_whisper(args.file, audio_dur, model_name,
                                       compute_type, beam_size, vad, lang)
                print_result(label, r, audio_dur)
            except Exception as e:
                print(f"\n  ✗ {label}: {e}")
    else:
        print("\n  faster-whisper: NOT INSTALLED — skipping")

    IS_ARM = platform.machine() == "arm64" and sys.platform == "darwin"
    try:
        import mlx_whisper as _
        HAS_MLX = IS_ARM
    except ImportError:
        HAS_MLX = False

    if HAS_MLX:
        hr()
        print("  Backend: mlx-whisper (Apple Silicon — Neural Engine)")

        if args.quick:
            repos = [("mlx-community/whisper-large-v3-turbo", "large-v3-turbo")]
        else:
            repos = [
                ("mlx-community/whisper-large-v3-turbo",        "large-v3-turbo (fp16)"),
                ("mlx-community/distil-whisper-large-v3",        "distil-large-v3 (fp16) — already cached"),
            ]

        for repo, label in repos:
            try:
                r = run_mlx_whisper(args.file, audio_dur, repo, lang)
                print_result(f"mlx-whisper {label}", r, audio_dur)
            except Exception as e:
                print(f"\n  ✗ mlx-whisper {label}: {e}")
    else:
        print("\n  mlx-whisper: NOT INSTALLED — skipping")
        if IS_ARM:
            print("  → Install with: pip install mlx-whisper")

    hr()
    print()


if __name__ == "__main__":
    main()
