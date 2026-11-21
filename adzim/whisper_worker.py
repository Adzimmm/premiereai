# /// script
# requires-python = ">=3.10"
# dependencies = ["mlx-whisper", "huggingface_hub"]
# ///
"""One clip's transcript with Whisper on this Mac (mlx-whisper: Apple silicon, offline once the model is here).
  uv run -q --script adzim/whisper_worker.py <media file> [language]   (language: "ms", "en", ... or "auto")
Prints, one per line: "STAGE download" / "STAGE transcribe", "PCT 0.42" while it works (Whisper's own progress over
the audio), then "RESULT {json}" with {"language", "words": [{"w", "s", "e"}]} (seconds)."""
import json, os, sys

MODEL = os.environ.get("ADZIM_WHISPER_MODEL", "mlx-community/whisper-large-v3-turbo")


def say(line): print(line, flush=True)


def main():
    path = sys.argv[1]
    lang = sys.argv[2] if len(sys.argv) > 2 and sys.argv[2] not in ("", "auto") else None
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
    say("RESULT " + json.dumps({"language": r.get("language"), "words": words}, ensure_ascii=False))


if __name__ == "__main__":
    main()
