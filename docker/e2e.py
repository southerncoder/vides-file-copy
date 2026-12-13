"""Drive the desktop app through tauri-driver. Run by docker/run.sh under xvfb."""

import os
import socket
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

from selenium import webdriver
from selenium.webdriver.common.by import By
from selenium.webdriver.common.options import ArgOptions
from selenium.webdriver.support.ui import WebDriverWait

APP = str(Path(os.environ["CARGO_TARGET_DIR"]) / "debug" / "videscopy-gui")
PORT = 4444
WAIT = 30


def wait_for_port():
    deadline = time.time() + WAIT
    while time.time() < deadline:
        with socket.socket() as probe:
            if probe.connect_ex(("127.0.0.1", PORT)) == 0:
                return
        time.sleep(0.1)
    raise RuntimeError("tauri-driver did not start listening")


class AppTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.src, self.dst = self.root / "src", self.root / "dst"
        self.profiles = self.root / "profiles"
        for folder in (self.src, self.dst, self.profiles):
            folder.mkdir()
        (self.src / "a.txt").write_text("a")
        (self.src / "b.txt").write_text("b")

        # The app inherits this environment, so profiles stay in the temp dir.
        env = dict(os.environ, VIDESCOPY_PROFILE_DIR=str(self.profiles))
        server = subprocess.Popen(["tauri-driver", "--port", str(PORT)], env=env)
        self.addCleanup(server.wait)
        self.addCleanup(server.terminate)
        wait_for_port()

        options = ArgOptions()
        options.set_capability("browserName", "wry")
        options.set_capability("tauri:options", {"application": APP})
        self.page = webdriver.Remote(f"http://127.0.0.1:{PORT}", options=options)
        self.addCleanup(self.page.quit)
        self.wait_until(lambda: self.find("#btn-start").is_displayed())

    def find(self, css):
        return self.page.find_element(By.CSS_SELECTOR, css)

    def wait_until(self, condition):
        WebDriverWait(self.page, WAIT).until(lambda _: condition())

    def type_into(self, css, text):
        field = self.find(css)
        field.clear()
        field.send_keys(str(text))

    def click(self, css):
        self.find(css).click()

    def status(self):
        return self.find("#status-bar").text

    def start_and_finish(self):
        self.click("#btn-start")
        self.wait_until(lambda: self.status() in ("Job complete.",) or "Error" in self.status())
        self.assertEqual(self.status(), "Job complete.")

    def new_profile(self, name):
        self.click('[data-click="openNewProfileModal"]')
        self.type_into("#pm-name", name)
        self.type_into("#sources-list input", self.src)
        self.type_into("#pm-dst", self.dst)

    def save_profile(self, name):
        self.click('[data-click="saveProfileFromModal"]')
        self.wait_until(lambda: self.status() == f'Profile "{name}" saved.')
        self.assertTrue((self.profiles / f"{name}.json").is_file())

    def test_copy_from_the_toolbar(self):
        self.type_into("#src-input", self.src)
        self.type_into("#dst-input", self.dst)

        self.start_and_finish()

        self.assertEqual(self.find("#sum-copied").text, "2 copied")
        self.assertEqual((self.dst / "a.txt").read_text(), "a")
        self.assertEqual((self.dst / "b.txt").read_text(), "b")

    def test_saved_purge_profile_quarantines(self):
        (self.dst / "orphan.txt").write_text("orphan")
        self.new_profile("mirror")
        self.click('#modal-tab-bar [data-arg="method"]')
        # The checkbox itself is hidden behind a styled switch.
        self.page.execute_script("document.getElementById('pm-purge').click()")
        self.save_profile("mirror")

        self.start_and_finish()

        self.assertFalse((self.dst / "orphan.txt").exists())
        kept = list((self.dst / ".videscopy-trash").glob("*/orphan.txt"))
        self.assertEqual([k.read_text() for k in kept], ["orphan"])

    def test_refusing_hook_consent_runs_nothing(self):
        marker = self.root / "ran"
        self.new_profile("hooked")
        self.click('#modal-tab-bar [data-arg="hooks"]')
        self.type_into("#pm-pre-exe", "touch")
        self.type_into("#pm-pre-args", marker)
        self.save_profile("hooked")
        self.page.execute_script(
            "window.confirm = (text) => { window.asked = text; return false; };"
        )

        self.click("#btn-start")
        self.wait_until(lambda: "consent" in self.find("#error-msg").text)

        self.assertIn(f"touch {marker}", self.page.execute_script("return window.asked"))
        self.assertFalse(marker.exists())
        self.assertEqual(list(self.dst.iterdir()), [])


if __name__ == "__main__":
    unittest.main(verbosity=2)
