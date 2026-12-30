# SPDX-License-Identifier: GPL-3.0-only
"""Tests for the Linux helper embedded in both SSH transports."""
from contextlib import redirect_stdout
from io import StringIO
import os
from pathlib import Path
import runpy
import tempfile
import unittest
from unittest.mock import patch


helper = runpy.run_path(str(Path(__file__).parents[1] / "src" / "remote_server.py"))


class RemoteProgressTests(unittest.TestCase):
    def test_partial_lines_throttling_heartbeat_and_final_count(self):
        with tempfile.TemporaryFile() as log, patch("time.monotonic") as clock, redirect_stdout(StringIO()) as output:
            clock.return_value = 0
            os.write(log.fileno(), b"PG_STEP 1/1 from a previous command\n")
            progress = helper["BuildProgress"](log)
            os.write(log.fileno(), b"PG_STEP 1/")
            progress.update()
            self.assertEqual(output.getvalue(), "")
            os.write(log.fileno(), b"5 Building foo\n")
            progress.update()
            self.assertIn("1/5 steps complete", output.getvalue())
            os.write(log.fileno(), b"PG_STEP 2/5 Building bar\n")
            progress.update()
            self.assertNotIn("2/5", output.getvalue())
            clock.return_value = 2
            progress.update()
            clock.return_value = 12
            progress.update()
            self.assertIn("2/5 steps complete · 12s elapsed · no new step in 12s", output.getvalue())
            os.write(log.fileno(), b"warning\n" * 10000 + b"PG_STEP 5/5 Linking game.so\n")
            progress.update(final=True)
            self.assertIn("5/5 steps complete", output.getvalue())
            self.assertNotIn("warning", output.getvalue())
            self.assertEqual(log.tell(), os.fstat(log.fileno()).st_size)

    def test_silence_never_fabricates_progress(self):
        with tempfile.TemporaryFile() as log, patch("time.monotonic") as clock, redirect_stdout(StringIO()) as output:
            clock.return_value = 0
            progress = helper["BuildProgress"](log)
            clock.return_value = 10
            progress.update()
            self.assertIn("waiting for first step", output.getvalue())
            self.assertNotIn("steps complete", output.getvalue())

    def test_resource_limits(self):
        memory = {"meminfo": "MemAvailable: 8192000 kB", "memory.max": str(2 * 1024**3),
                  "memory.current": "500000000", "cpu.max": "200000 100000"}
        with patch.object(Path, "read_text", lambda p: memory[p.name]), \
                patch.object(os, "sched_getaffinity", return_value=set(range(8)), create=True):
            self.assertEqual(helper["build_jobs"](), 1)
            memory["memory.max"] = "max"
            self.assertEqual(helper["build_jobs"](), 2)
            memory["cpu.max"] = "max 100000"
            self.assertEqual(helper["build_jobs"](), 4)
