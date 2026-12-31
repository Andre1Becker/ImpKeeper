"""Offline checks for the B5 phone lab launch arguments."""

import contextlib
import importlib.util
import io
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch


SCRIPT = Path(__file__).resolve().parents[1] / "mvp" / "b5-phone-revocation.py"
SPEC = importlib.util.spec_from_file_location("b5_phone_revocation", SCRIPT)
LAB = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(LAB)


class PhoneLabOriginTests(unittest.TestCase):
    def assert_launch(self, port, origin):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            binary = root / "impkeeper"
            binary.touch()
            (root / "impkeeper-report-worker").touch()
            (root / "index.html").touch()
            argv = [str(SCRIPT), "--host", "127.0.0.1", "--port", str(port),
                    "--bin", str(binary), "--ui", str(root), "--run-root", str(root)]
            with (
                patch("sys.argv", argv),
                patch.object(LAB.signal, "signal"),
                patch.object(LAB.runpy, "run_path") as provider,
                patch.object(LAB.subprocess, "check_output", return_value=b'{"sha256_fingerprint":"fixture"}'),
                patch.object(LAB.subprocess, "run"),
                patch.object(LAB.subprocess, "Popen") as launch,
                patch.object(LAB.ssl, "create_default_context"),
                patch.object(LAB, "build_opener") as opener,
                contextlib.redirect_stdout(io.StringIO()),
            ):
                provider.return_value["FixtureProvider"].return_value.server_address = ("127.0.0.1", 49152)
                launch.return_value.poll.return_value = None
                launch.return_value.wait.return_value = 0
                opener.return_value.open.return_value.__enter__.return_value.status = 200
                self.assertEqual(LAB.main(), 0)

            command = launch.call_args.args[0]
            self.assertEqual(command[command.index("--api-addr") + 1], f"127.0.0.1:{port}")
            self.assertEqual(command[command.index("--api-allowed-origin") + 1], origin)
            opener.return_value.open.assert_called_once_with(f"{origin}/?live=1&project=project-a", timeout=1)

    def test_default_https_port_is_omitted_from_browser_origin(self):
        self.assert_launch(443, "https://127.0.0.1")

    def test_custom_https_port_is_retained_in_browser_origin(self):
        self.assert_launch(8443, "https://127.0.0.1:8443")


if __name__ == "__main__":
    unittest.main()
