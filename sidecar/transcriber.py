#!/usr/bin/env python3
"""
AdrianLM Transcription Sidecar
Uses mlx-whisper on Apple Silicon (M-series), falls back to faster-whisper elsewhere.

Progress protocol (NDJSON to stdout):
  {"type":"progress","stage":"loading_model","percent":0}   ← model is loading
  {"type":"progress","stage":"transcribing","percent":N}    ← N is real 0-99 completion %
  {"type":"done","output_path":"/abs/path/to/file.transcription.json"}
  {"type":"error","message":"..."}
"""

import argparse
import io
import json
import os
import platform
import re
import subprocess
import sys
import threading
import traceback


IS_APPLE_SILICON = sys.platform == "darwin" and platform.machine() == "arm64"

try:
    import mlx_whisper as _mlx
    HAS_MLX = IS_APPLE_SILICON
except ImportError:
    HAS_MLX = False

MLX_REPO = {
    "tiny":           "mlx-community/whisper-tiny",
    "base":           "mlx-community/whisper-base",
    "small":          "mlx-community/whisper-small",
    "medium":         "mlx-community/whisper-medium",
    "large-v3":       "mlx-community/whisper-large-v3",
    "large-v3-turbo": "mlx-community/whisper-large-v3-turbo",
}


def emit(obj: dict):
    print(json.dumps(obj), flush=True)


def transcript_path(file_path: str) -> str:
    base, _ = os.path.splitext(file_path)
    return base + ".transcription.json"


def get_duration_secs(path: str) -> float:
    try:
        r = subprocess.run(
            ["ffprobe", "-v", "quiet", "-print_format", "json", "-show_format", path],
            capture_output=True, text=True, timeout=15,
        )
        return float(json.loads(r.stdout)["format"]["duration"])
    except Exception:
        return 600.0


def merge_speakers(segments: list, diarization) -> list:
    turns = list(diarization.itertracks(yield_label=True))
    for seg in segments:
        best_speaker, best_overlap = None, 0.0
        for turn, _, speaker in turns:
            overlap = max(0.0, min(seg["end"], turn.end) - max(seg["start"], turn.start))
            if overlap > best_overlap:
                best_overlap = overlap
                best_speaker = speaker
        seg["speaker"] = best_speaker
    return segments



class _ProgressStream(io.TextIOBase):
    """
    Intercepts mlx-whisper's tqdm output (written to stderr) and converts the
    frame-count lines into real progress events on stdout.

    tqdm emits lines like:
      "  3%|▎ | 5264/185932 [00:01<00:40, 4455frames/s]"
    terminated by \\r (overwrite) or \\n (final).

    We match N/M where M > 1000 (ignores small "Fetching 4 files" bars).
    """
    def write(self, s: str) -> int:
        for part in re.split(r"[\r\n]+", s):
            m = re.search(r"(\d+)/(\d+)", part)
            if m:
                cur, tot = int(m.group(1)), int(m.group(2))
                if tot > 1000 and cur > 0:   # real frame-count bar, not file-fetch bar
                    emit({"type": "progress", "stage": "transcribing",
                          "percent": min(99, int(cur / tot * 100))})
        return len(s)

    def flush(self) -> None:
        pass


def transcribe_mlx(file_path: str, model_name: str, language: str | None) -> tuple[list, str, float]:
    import mlx_whisper

    duration = get_duration_secs(file_path)
    repo = MLX_REPO.get(model_name, f"mlx-community/whisper-{model_name}")

    # Model loading — shown as indeterminate in the UI (no percentage)
    emit({"type": "progress", "stage": "loading_model", "percent": 0})

    result_box: dict = {}
    error_box: dict = {}
    done_event = threading.Event()

    def run():
        try:
            kwargs = {"verbose": False, "word_timestamps": False}
            if language:
                kwargs["language"] = language
            result_box["r"] = mlx_whisper.transcribe(
                file_path, path_or_hf_repo=repo, **kwargs
            )
        except Exception as exc:
            error_box["e"] = exc
        finally:
            done_event.set()

    # Redirect stderr BEFORE starting the thread so mlx-whisper's tqdm writes
    # to _ProgressStream, which converts frame counts to NDJSON progress events.
    old_stderr = sys.stderr
    sys.stderr = _ProgressStream()
    try:
        thread = threading.Thread(target=run, daemon=True)
        thread.start()
        done_event.wait()
    finally:
        sys.stderr = old_stderr

    if "e" in error_box:
        raise error_box["e"]

    result = result_box["r"]
    segments = [
        {
            "id":      i,
            "start":   round(seg["start"], 3),
            "end":     round(seg["end"],   3),
            "text":    seg["text"].strip(),
            "speaker": None,
        }
        for i, seg in enumerate(result.get("segments", []))
    ]
    return segments, result.get("language", "en"), duration



def transcribe_faster(file_path: str, model_name: str, language: str | None) -> tuple[list, str, float]:
    from faster_whisper import WhisperModel

    # Model loading — indeterminate in UI
    emit({"type": "progress", "stage": "loading_model", "percent": 0})
    model = WhisperModel(model_name, device="auto", compute_type="auto")

    kwargs = {}
    if language:
        kwargs["language"] = language
    segments_iter, info = model.transcribe(file_path, **kwargs)

    duration = info.duration if info.duration and info.duration > 0 else 1.0
    segments = []
    for seg in segments_iter:
        segments.append({
            "id":      seg.id,
            "start":   round(seg.start, 3),
            "end":     round(seg.end,   3),
            "text":    seg.text.strip(),
            "speaker": None,
        })
        # True 0-100% based on audio position — no offset, no speed guessing
        pct = min(99, int(seg.end / duration * 100))
        emit({"type": "progress", "stage": "transcribing", "percent": pct})

    return segments, info.language, duration



def transcribe(file_path: str, model_name: str, language: str | None,
               diarize: bool, hf_token: str | None):

    if HAS_MLX:
        segments, detected_lang, duration = transcribe_mlx(file_path, model_name, language)
    else:
        segments, detected_lang, duration = transcribe_faster(file_path, model_name, language)

    has_speakers = False
    if diarize:
        if not hf_token:
            emit({"type": "error", "message": "Diarization requires a HuggingFace token (HF_TOKEN)"})
            sys.exit(1)
        emit({"type": "progress", "stage": "diarizing", "percent": 99})
        from pyannote.audio import Pipeline
        pipeline = Pipeline.from_pretrained(
            "pyannote/speaker-diarization-3.1",
            use_auth_token=hf_token,
        )
        diarization = pipeline(file_path)
        segments = merge_speakers(segments, diarization)
        has_speakers = True

    backend = "mlx-whisper" if HAS_MLX else model_name
    output = {
        "version":      "1.0",
        "file_path":    os.path.abspath(file_path),
        "language":     detected_lang,
        "duration":     round(duration, 3),
        "model":        backend,
        "has_speakers": has_speakers,
        "segments":     segments,
    }

    out_path = transcript_path(file_path)
    with open(out_path, "w", encoding="utf-8") as f:
        json.dump(output, f, ensure_ascii=False, indent=2)

    emit({"type": "done", "output_path": os.path.abspath(out_path)})



def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--file",     required=True)
    parser.add_argument("--model",    default="large-v3-turbo")
    parser.add_argument("--language", default=None)
    parser.add_argument("--diarize",  action="store_true")
    # The app passes the token in HF_TOKEN (argv is visible to other processes).
    parser.add_argument("--hf-token", default=os.environ.get("HF_TOKEN") or None)
    args = parser.parse_args()

    if not os.path.isfile(args.file):
        emit({"type": "error", "message": f"File not found: {args.file}"})
        sys.exit(1)

    try:
        transcribe(args.file, args.model, args.language, args.diarize, args.hf_token)
    except Exception as e:
        emit({"type": "error", "message": f"{type(e).__name__}: {e}\n{traceback.format_exc()}"})
        sys.exit(1)


if __name__ == "__main__":
    main()
