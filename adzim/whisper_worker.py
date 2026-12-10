# /// script
# requires-python = ">=3.10"
# dependencies = ["mlx-whisper; sys_platform == 'darwin'", "faster-whisper; sys_platform != 'darwin'",
#                 "av<19; sys_platform != 'darwin'", "huggingface_hub"]
# ///
# av<19: faster-whisper 1.2.1 opens the media with av.open(..., metadata_errors=...), which PyAV 19 no longer takes
"""One clip's transcript with Whisper, offline once the model is here: mlx-whisper on a Mac (Apple silicon),
faster-whisper (CPU) on Windows.
  uv run -q --script adzim/whisper_worker.py <media file> [language]   (language: "ms", "en", ... or "auto")
Prints, one per line: "STAGE download" / "STAGE transcribe", "PCT 0.42" while it works (Whisper's own progress over
the audio), then "RESULT {json}" with {"language", "words": [{"w", "s", "e"}]} (seconds)."""
import json, os, sys

MAC = sys.platform == "darwin"
MODEL = os.environ.get("ADZIM_WHISPER_MODEL", "mlx-community/whisper-large-v3-turbo" if MAC else "large-v3-turbo")


def say(line): print(line, flush=True)


def main():
    path = sys.argv[1]
    lang = sys.argv[2] if len(sys.argv) > 2 and sys.argv[2] not in ("", "auto") else None
    if not MAC: return faster(path, lang)
    say("STAGE download")
    from huggingface_hub import snapshot_download
    model = snapshot_download(MODEL)   # once: the model stays in the Hugging Face cache
    say("STAGE transcribe")
    # Whisper reports its progress through tqdm over the audio's frames: pass it on as PCT lines
    import tqdm

    class Progress(tqdm.tqdm):
        def __init__(self, *a, **k):
            k["disable"] = False
            k["file"] = open(os.devnull, "w")
            super().__init__(*a, **k)
            self._last = -1.0

        def update(self, n=1):
            r = super().update(n)
            if self.total:
                f = round(self.n / self.total, 3)
                if f - self._last >= 0.01:
                    self._last = f; say(f"PCT {f}")
            return r

    tqdm.tqdm = Progress
    import mlx_whisper
    r = mlx_whisper.transcribe(path, path_or_hf_repo=model, language=lang, word_timestamps=True, verbose=False,
                               condition_on_previous_text=False)
    words = [{"w": w["word"].strip(), "s": round(float(w["start"]), 3), "e": round(float(w["end"]), 3)}
             for seg in r.get("segments", []) for w in seg.get("words", []) if w.get("word", "").strip()]
    say("RESULT " + json.dumps({"language": r.get("language"), "words": words}))


def faster(path, lang):
    """faster-whisper on the CPU (int8): its segments come one by one, so progress is how far into the audio they are"""
    say("STAGE download")
    from faster_whisper import WhisperModel
    model = WhisperModel(MODEL, device="cpu", compute_type="int8")   # downloaded once, into the Hugging Face cache
    say("STAGE transcribe")
    segs, info = model.transcribe(path, language=lang, word_timestamps=True, condition_on_previous_text=False)
    words, last = [], -1.0
    for seg in segs:
        for w in seg.words or []:
            if w.word.strip(): words.append({"w": w.word.strip(), "s": round(float(w.start), 3), "e": round(float(w.end), 3)})
        if info.duration:
            f = round(min(seg.end / info.duration, 1.0), 3)
            if f - last >= 0.01: last = f; say(f"PCT {f}")
    # ASCII JSON (\u escapes): any word survives a pipe in the PC's own code page (cp1252 on Windows)
    say("RESULT " + json.dumps({"language": info.language, "words": words}))


if __name__ == "__main__":
    main()
