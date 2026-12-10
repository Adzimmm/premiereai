"""PremiereAI's brain (adzim_otak.py) with Claude Code and Codex played by a fake: Stop cuts a long job off with its
session and words kept for "continue", and PremiereAI closing (its control channel gone) cuts it off too.

  python -m unittest discover -s adzim/tests      (needs adzim-agent beside this repo: the shared harness and fakes)"""
import os, sys, unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT.parent / "adzim-agent" / "brain" / "tests"))
import brain_harness as h  # noqa: E402

BRAIN = ROOT / "adzim" / "adzim_otak.py"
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


if __name__ == "__main__":
    unittest.main()
