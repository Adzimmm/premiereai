"""PremiereAI's brain (adzim_otak.py, in the adzim-agent repo beside this one) with Claude Code and Codex played by a fake: Stop cuts a long job off with its
session and words kept for "continue", and PremiereAI closing (its control channel gone) cuts it off too.

  python -m unittest discover -s adzim/tests      (needs adzim-agent beside this repo: the shared harness and fakes)"""
import json, os, shutil, socketserver, sys, tempfile, threading, time, unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT.parent / "adzim-agent" / "brain" / "tests"))
import brain_harness as h  # noqa: E402

BRAIN = ROOT.parent / "adzim-agent" / "brain" / "adzim_otak.py"
WAIT = 60


class LongJobs(unittest.TestCase):
    def setUp(self):
        os.environ.pop("FAKE_FINISH", None)
        self.brain, self.dir = h.load(BRAIN)

    def cut_off(self, run, brain, stop_after=None):
        if stop_after is not None: h.press_stop(self.dir, stop_after)
        job = self.brain.Job(brain, brain, "cut the interview to two minutes")
        th, box = h.run_in_thread(lambda: run("cut it", None, (), "", "", job))
        th.join(WAIT)
        self.assertFalse(th.is_alive(), "the job was not cut off")
        self.assertIsInstance(box.get("error"), self.brain.Cut, box)
        return box["error"].job

    def test_stop_cuts_either_brain_off_with_its_session_kept(self):
        (self.dir / "port").write_text("1")   # an answering app is not needed for Stop: give it one that is "gone" late
        for run, brain, sid in ((self.brain.run_claude, "claude", "sess-1"), (self.brain.run_codex, "chatgpt", "thread-1")):
            self.brain.app_alive = lambda: True
            cut = self.cut_off(run, brain, stop_after=1.5)
            self.assertEqual(cut.cut, "stopped")
            self.assertEqual(cut.session, sid)
            self.assertIn("Scenes 1 to 4", cut.partial())

    def test_premiereai_closing_cuts_the_job_off_as_closed(self):
        self.brain.app_alive = lambda: False
        cut = self.cut_off(self.brain.run_claude, "claude")
        self.assertEqual(cut.cut, "closed")
        self.assertEqual(cut.record()["session"], "sess-1")


class Panel(socketserver.ThreadingTCPServer):
    """PremiereAI's control channel, as far as the brain needs it: hands out the messages, and keeps every call"""
    daemon_threads = True

    def __init__(self):
        panel = self
        self.messages, self.calls, self.project = [], [], {}

        class Request(socketserver.StreamRequestHandler):
            def handle(self):
                line = self.rfile.readline()
                if not line: return                        # only looking whether the app is there
                r = json.loads(line)
                panel.calls.append((r["method"], r["params"]))
                result = {"adzim.settings": {"brain": "claude"}, "adzim.inbox": {}}.get(r["method"])
                if r["method"] == "adzim.inbox": result = {"messages": panel.messages[:]}; panel.messages.clear()
                # the refusal goes back to the (fake) brain, which it tells to try the same again
                refused = r["method"] == "engine.execute" and r["params"]["command"] == "no.such"
                if r["method"] == "engine.execute": result = {}
                self.wfile.write((json.dumps({"id": 1, "ok": not refused, "error": "unknown command [[say:fc: no.such {}]]", "result": result}) + "\n").encode())
        super().__init__(("127.0.0.1", 0), Request)
        threading.Thread(target=self.serve_forever, daemon=True).start()

    def outcomes(self): return [p["outcome"] for m, p in list(self.calls) if p.get("outcome")]


class Outcomes(unittest.TestCase):
    """the whole brain: how each answer ended, with the call that says it is no longer busy"""
    def setUp(self):
        self.dir = Path(tempfile.mkdtemp(prefix="adzim-test-")); self.addCleanup(shutil.rmtree, self.dir, True)
        self.panel = Panel(); self.addCleanup(self.panel.server_close); self.addCleanup(self.panel.shutdown)
        (self.dir / "port").write_text(str(self.panel.server_address[1])); (self.dir / "token").write_text("t")
        self.start()

    def start(self):
        # its guides are in PremiereAI's folder, the brain itself is not
        p = self.p = h.start_main(BRAIN, self.dir, {"AGENT_APP_DIR": str(ROOT / "adzim"), "FAKE_FINISH": "", "FAKE_WORK_SECS": "120"})
        self.addCleanup(lambda: (self.kill(p), p.wait()))

    def kill(self, p):
        import agent_jobs
        if p.poll() is None: agent_jobs.kill_tree(p)

    def until(self, what):
        end = time.time() + WAIT
        while time.time() < end:
            if what(): return
            time.sleep(0.05)
        self.fail(f"it did not happen: {self.panel.calls[-5:]} " + (self.dir / "log.txt").read_text(errors="replace")[-800:])

    def works(self): return any(m == "adzim.status" and "done" in p.get("line", "") for m, p in list(self.panel.calls))

    def test_each_end_is_told_once_with_a_growing_id(self):
        cases = (("[[say:Siap.]]", "done"), ("[[say:Siap.\n\nNak tajuk juga?]]", "question"), ("[[fail:the network is down]]", "failed"),
                 ("[[fail:Please run /login]]", "failed"), ("[[say:fc: no.such {}]]", "failed"), ("[[say:fc: file.save {}]]", "done"), ("work for long", "stopped"))
        for n, (text, kind) in enumerate(cases, 1):
            self.panel.calls.clear() if n == 1 else None
            seen = len(self.panel.calls)
            self.panel.messages.append({"id": n, "text": text, "files": []})
            if kind == "stopped":
                self.until(lambda: any("done" in p.get("line", "") for m, p in self.panel.calls[seen:])); (self.dir / "stop").write_text("1")
            self.until(lambda: len(self.panel.outcomes()) == n)
            got = self.panel.outcomes()[-1]; self.assertEqual(got["kind"], kind, text); self.assertGreaterEqual(got["secs"], 0)
        ids = [o["id"] for o in self.panel.outcomes()]; self.assertEqual(ids, sorted(set(ids)))
        self.assertEqual({m for m, p in self.panel.calls if p.get("outcome")}, {"adzim.reply"})
        self.assertIn("Agent", (self.dir / "work" / "CLAUDE.md").read_text(encoding="utf-8")); self.assertTrue((self.dir / "work" / "STUDIO.md").is_file())

    def test_a_brain_that_crashes_in_the_middle_tells_it_failed_when_it_is_back(self):
        self.panel.messages.append({"id": 1, "text": "work for long", "files": []}); self.until(self.works)
        self.kill(self.p); self.p.wait(); self.start()
        self.until(self.panel.outcomes)
        self.assertEqual([(m, p["busy"], p["outcome"]["kind"]) for m, p in self.panel.calls if p.get("outcome")], [("adzim.status", False, "failed")])


if __name__ == "__main__":
    unittest.main()
